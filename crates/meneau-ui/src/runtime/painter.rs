//! Logical-coordinate drawing, recorded separately from the destination scene.

use meneau_core::{
    BoxShadow, Color, Corners, Edges, Gradient, ImageData, ImageFit, Point, Rect, Scene,
    SceneCommand, SceneTextRun, Size,
};

use super::icon::Icon;
use super::path::{
    FillRule, Path, PathRasterCache, RasterRequest, SanitizedStroke, StrokeStyle, VectorOp,
    expand_bounds_for_op,
};

struct VectorDraw {
    path: Path,
    op: VectorOp,
    color: Color,
    clip: Rect,
}

// Image, gradient, text, and rasterized vector identifiers are local to a Scene.
// Keep their payloads until paint so publication can allocate identifiers in the
// destination namespace.
enum Draw {
    Shape(SceneCommand),
    Gradient(Rect, [f32; 2], Gradient),
    Image(Rect, [f32; 2], ImageData, ImageFit),
    Text(Box<SceneTextRun>),
    Vector(VectorDraw),
}

pub(crate) struct Recording {
    commands: Vec<Draw>,
    scale_factor: f32,
}

impl Default for Recording {
    fn default() -> Self {
        Self {
            commands: Vec::new(),
            scale_factor: 1.0,
        }
    }
}

#[inline]
fn sanitize_scale(scale_factor: f32) -> f32 {
    if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    }
}

impl Recording {
    #[cfg(test)]
    pub(crate) fn painter(&mut self, clip: Rect) -> Painter<'_> {
        self.painter_with_scale(clip, 1.0)
    }

    pub(crate) fn painter_with_scale(&mut self, clip: Rect, scale_factor: f32) -> Painter<'_> {
        let scale = sanitize_scale(scale_factor);
        self.scale_factor = scale;
        Painter {
            commands: self,
            clip,
            scale_factor: scale,
        }
    }

    #[cfg(test)]
    pub(crate) fn play(&mut self, scene: &mut Scene) {
        let scale = sanitize_scale(self.scale_factor);
        let mut temp_cache: Option<PathRasterCache> = None;
        for command in self.commands.drain(..) {
            match command {
                Draw::Shape(shape) => scene.push(shape),
                Draw::Gradient(rect, radius, gradient) => {
                    scene.push_gradient(rect, radius, gradient);
                }
                Draw::Image(rect, radius, image, fit) => {
                    scene.push_image(rect, radius, image, fit);
                }
                Draw::Text(run) => {
                    scene.push_text(*run);
                }
                Draw::Vector(vector) => {
                    let cache = temp_cache.get_or_insert_with(PathRasterCache::new);
                    if let Some(out) = cache.resolve_or_rasterize(&RasterRequest {
                        path: &vector.path,
                        op: vector.op,
                        color: vector.color,
                        clip: vector.clip,
                        scale_factor: scale,
                    }) {
                        scene.push_image(out.dest_rect, [0.0; 2], out.image, ImageFit::Fill);
                    }
                }
            }
        }
    }

    pub(crate) fn play_with_cache(
        &mut self,
        scene: &mut Scene,
        cache: &mut PathRasterCache,
        scale_factor: f32,
    ) {
        let scale = sanitize_scale(scale_factor);
        for command in self.commands.drain(..) {
            match command {
                Draw::Shape(shape) => scene.push(shape),
                Draw::Gradient(rect, radius, gradient) => {
                    scene.push_gradient(rect, radius, gradient);
                }
                Draw::Image(rect, radius, image, fit) => {
                    scene.push_image(rect, radius, image, fit);
                }
                Draw::Text(run) => {
                    scene.push_text(*run);
                }
                Draw::Vector(vector) => {
                    if let Some(out) = cache.resolve_or_rasterize(&RasterRequest {
                        path: &vector.path,
                        op: vector.op,
                        color: vector.color,
                        clip: vector.clip,
                        scale_factor: scale,
                    }) {
                        scene.push_image(out.dest_rect, [0.0; 2], out.image, ImageFit::Fill);
                    }
                }
            }
        }
    }
}

fn sanitize_radius(radius: [f32; 2]) -> [f32; 2] {
    [
        if radius[0].is_finite() {
            radius[0].max(0.)
        } else {
            0.
        },
        if radius[1].is_finite() {
            radius[1].max(0.)
        } else {
            0.
        },
    ]
}

/// A constrained recorder for one drawing pass. Coordinates are logical
/// window pixels and the caller cannot pop a clip or opacity installed by its parent.
pub struct Painter<'a> {
    commands: &'a mut Recording,
    clip: Rect,
    scale_factor: f32,
}

impl Painter<'_> {
    /// Physical device pixels per logical window pixel for the target surface.
    pub const fn scale_factor(&self) -> f32 {
        self.scale_factor
    }

    /// Fills a rectangle in the current clip.
    pub fn fill_rect(&mut self, rect: Rect, color: Color) {
        self.fill_rounded_rect(rect, [0.; 2], color);
    }

    /// Fills a rounded rectangle in the current clip.
    pub fn fill_rounded_rect(&mut self, rect: Rect, radius: [f32; 2], color: Color) {
        if !self.clip.intersect(rect).is_empty() {
            self.commands
                .commands
                .push(Draw::Shape(SceneCommand::FillRect {
                    rect,
                    color,
                    radius: sanitize_radius(radius),
                }));
        }
    }

    /// Strokes the inside edge. Non-positive or non-finite widths draw nothing.
    pub fn stroke_rect(&mut self, rect: Rect, width: f32, color: Color) {
        self.stroke_rounded_rect(rect, [0.; 2], width, color);
    }

    /// Strokes the inside edge of a rounded rectangle. Non-positive or non-finite widths draw nothing.
    pub fn stroke_rounded_rect(&mut self, rect: Rect, radius: [f32; 2], width: f32, color: Color) {
        if width.is_finite() && width > 0. && !self.clip.intersect(rect).is_empty() {
            self.commands
                .commands
                .push(Draw::Shape(SceneCommand::StrokeRect {
                    rect,
                    color,
                    radius: sanitize_radius(radius),
                    width,
                }));
        }
    }

    /// Strokes individual rectangle edges with per-side widths and corner radii.
    pub fn stroke_edges_rect(&mut self, rect: Rect, widths: Edges, radii: Corners, color: Color) {
        if (widths.top > 0. || widths.right > 0. || widths.bottom > 0. || widths.left > 0.)
            && widths.top.is_finite()
            && widths.right.is_finite()
            && widths.bottom.is_finite()
            && widths.left.is_finite()
            && !self.clip.intersect(rect).is_empty()
        {
            self.commands
                .commands
                .push(Draw::Shape(SceneCommand::StrokeEdgesRect {
                    rect,
                    color,
                    widths,
                    radii: radii.clamped(Size::new(rect.width, rect.height)),
                }));
        }
    }

    /// Draws an outer drop shadow behind a rounded rectangle.
    pub fn shadow_rect(&mut self, rect: Rect, radius: [f32; 2], shadow: BoxShadow) {
        if !rect.is_empty()
            && shadow.blur.is_finite()
            && shadow.spread.is_finite()
            && shadow.offset.x.is_finite()
            && shadow.offset.y.is_finite()
        {
            self.commands
                .commands
                .push(Draw::Shape(SceneCommand::ShadowRect {
                    rect,
                    color: shadow.color,
                    radius: sanitize_radius(radius),
                    offset: shadow.offset,
                    blur: shadow.blur.max(0.),
                    spread: shadow.spread,
                }));
        }
    }

    /// Fills a rounded rectangle with a linear, radial, or conic gradient.
    pub fn gradient(&mut self, rect: Rect, radius: [f32; 2], gradient: impl Into<Gradient>) {
        if !self.clip.intersect(rect).is_empty() {
            self.commands.commands.push(Draw::Gradient(
                rect,
                sanitize_radius(radius),
                gradient.into(),
            ));
        }
    }

    /// Draws decoded RGBA pixels with the specified aspect-ratio policy.
    pub fn image(&mut self, rect: Rect, image: ImageData, fit: ImageFit) {
        self.image_rounded(rect, [0.; 2], image, fit);
    }

    /// Draws decoded RGBA pixels clipped to a rounded rectangle.
    pub fn image_rounded(&mut self, rect: Rect, radius: [f32; 2], image: ImageData, fit: ImageFit) {
        if !self.clip.intersect(rect).is_empty() {
            self.commands
                .commands
                .push(Draw::Image(rect, sanitize_radius(radius), image, fit));
        }
    }

    /// Records a logical text run for the host's regular shaping pass.
    pub fn text(&mut self, run: SceneTextRun) {
        if !run.bounds.is_empty() && run.font_size.is_finite() && run.font_size > 0. {
            self.commands.commands.push(Draw::Text(Box::new(run)));
        }
    }

    /// Fills `path` using the given winding `rule`. Open subpaths are implicitly closed.
    pub fn fill_path(&mut self, path: &Path, color: Color, rule: FillRule) {
        if color.a == 0 || path.is_empty() || self.clip.is_empty() {
            return;
        }
        let Some(raw_bounds) = path.bounds() else {
            return;
        };
        let op = VectorOp::Fill(rule);
        let Some((expanded, _)) =
            expand_bounds_for_op(raw_bounds, path.commands(), op, self.scale_factor)
        else {
            return;
        };
        if self.clip.intersect(expanded).is_empty() {
            return;
        }
        self.commands.commands.push(Draw::Vector(VectorDraw {
            path: path.clone(),
            op,
            color,
            clip: self.clip,
        }));
    }

    /// Strokes `path` with `style` and `color`. Open subpaths remain open unless explicitly closed.
    /// Non-positive or non-finite stroke widths draw nothing.
    pub fn stroke_path(&mut self, path: &Path, style: impl Into<StrokeStyle>, color: Color) {
        if color.a == 0 || path.is_empty() || self.clip.is_empty() {
            return;
        }
        let Some(sanitized) = SanitizedStroke::from_style(style.into()) else {
            return;
        };
        let Some(raw_bounds) = path.bounds() else {
            return;
        };
        let op = VectorOp::Stroke(sanitized);
        let Some((expanded, _)) =
            expand_bounds_for_op(raw_bounds, path.commands(), op, self.scale_factor)
        else {
            return;
        };
        if self.clip.intersect(expanded).is_empty() {
            return;
        }
        self.commands.commands.push(Draw::Vector(VectorDraw {
            path: path.clone(),
            op,
            color,
            clip: self.clip,
        }));
    }

    /// Fills a closed polygon connecting `points` with [`FillRule::NonZero`].
    /// Polygons with fewer than three vertices or non-finite coordinates draw nothing.
    pub fn fill_polygon(&mut self, points: &[Point], color: Color) {
        if points.len() < 3 || color.a == 0 || self.clip.is_empty() {
            return;
        }
        if !points.iter().all(|p| p.x.is_finite() && p.y.is_finite()) {
            return;
        }
        let Some((&first, rest)) = points.split_first() else {
            return;
        };
        let mut builder = Path::builder();
        builder.move_to(first);
        for &pt in rest {
            builder.line_to(pt);
        }
        builder.close();
        let path = builder.build();
        self.fill_path(&path, color, FillRule::NonZero);
    }

    /// Strokes an open polyline connecting `points`.
    /// Polylines with fewer than two vertices, non-finite coordinates, or non-positive stroke width draw nothing.
    pub fn stroke_polyline(
        &mut self,
        points: &[Point],
        style: impl Into<StrokeStyle>,
        color: Color,
    ) {
        let style = style.into();
        if points.len() < 2 || color.a == 0 || self.clip.is_empty() {
            return;
        }
        if !style.width.is_finite() || style.width <= 0.0 {
            return;
        }
        if !points.iter().all(|p| p.x.is_finite() && p.y.is_finite()) {
            return;
        }
        let Some((&first, rest)) = points.split_first() else {
            return;
        };
        let mut builder = Path::builder();
        builder.move_to(first);
        for &pt in rest {
            builder.line_to(pt);
        }
        let path = builder.build();
        self.stroke_path(&path, style, color);
    }

    /// Fills a circle centered at `center` with logical `radius`.
    /// Non-positive or non-finite radii draw nothing.
    pub fn fill_circle(&mut self, center: Point, radius: f32, color: Color) {
        if color.a == 0
            || self.clip.is_empty()
            || !center.x.is_finite()
            || !center.y.is_finite()
            || !radius.is_finite()
            || radius <= 0.0
        {
            return;
        }
        let mut builder = Path::builder();
        builder.circle(center, radius);
        let path = builder.build();
        self.fill_path(&path, color, FillRule::NonZero);
    }

    /// Strokes a circle centered at `center` with logical `radius` and `style`.
    /// Non-positive or non-finite radii or stroke widths draw nothing.
    pub fn stroke_circle(
        &mut self,
        center: Point,
        radius: f32,
        style: impl Into<StrokeStyle>,
        color: Color,
    ) {
        let style = style.into();
        if color.a == 0
            || self.clip.is_empty()
            || !center.x.is_finite()
            || !center.y.is_finite()
            || !radius.is_finite()
            || radius <= 0.0
            || !style.width.is_finite()
            || style.width <= 0.0
        {
            return;
        }
        let mut builder = Path::builder();
        builder.circle(center, radius);
        let path = builder.build();
        self.stroke_path(&path, style, color);
    }

    /// Strokes a single line segment from `from` to `to` with `style` and `color`.
    pub fn draw_line(
        &mut self,
        from: Point,
        to: Point,
        style: impl Into<StrokeStyle>,
        color: Color,
    ) {
        let style = style.into();
        if color.a == 0
            || self.clip.is_empty()
            || !from.x.is_finite()
            || !from.y.is_finite()
            || !to.x.is_finite()
            || !to.y.is_finite()
            || !style.width.is_finite()
            || style.width <= 0.0
        {
            return;
        }
        let mut builder = Path::builder();
        builder.move_to(from).line_to(to);
        let path = builder.build();
        self.stroke_path(&path, style, color);
    }

    /// Draws a built-in vector `icon` scaled uniformly into `bounds` with `color`.
    pub fn draw_icon(&mut self, icon: Icon, bounds: Rect, color: Color) {
        icon.render(self, bounds, color, None);
    }

    /// Executes drawing inside the intersection with the current clip.
    /// Empty clips skip the closure. Restores the outer clip even on unwind.
    pub fn with_clip(&mut self, rect: Rect, draw: impl FnOnce(&mut Painter<'_>)) {
        let clip = self.clip.intersect(rect);
        if clip.is_empty() {
            return;
        }
        struct Scope<'a> {
            recording: &'a mut Recording,
            start: usize,
        }
        impl Drop for Scope<'_> {
            fn drop(&mut self) {
                if self.recording.commands.len() == self.start + 1 {
                    self.recording.commands.pop();
                } else {
                    self.recording
                        .commands
                        .push(Draw::Shape(SceneCommand::PopClip));
                }
            }
        }
        let start = self.commands.commands.len();
        self.commands
            .commands
            .push(Draw::Shape(SceneCommand::PushClip { rect: clip }));
        let scope = Scope {
            recording: self.commands,
            start,
        };
        draw(&mut Painter {
            commands: scope.recording,
            clip,
            scale_factor: self.scale_factor,
        });
    }

    /// Executes drawing inside a rounded clip intersected with the current clip.
    /// Restores the outer clip even on unwind.
    pub fn with_rounded_clip(
        &mut self,
        rect: Rect,
        radii: Corners,
        draw: impl FnOnce(&mut Painter<'_>),
    ) {
        let clip = self.clip.intersect(rect);
        if clip.is_empty() {
            return;
        }
        let clamped = radii.clamped(Size::new(rect.width, rect.height));
        if clamped.is_zero() {
            self.with_clip(rect, draw);
            return;
        }
        struct Scope<'a> {
            recording: &'a mut Recording,
            start: usize,
        }
        impl Drop for Scope<'_> {
            fn drop(&mut self) {
                if self.recording.commands.len() == self.start + 1 {
                    self.recording.commands.pop();
                } else {
                    self.recording
                        .commands
                        .push(Draw::Shape(SceneCommand::PopClip));
                }
            }
        }
        let start = self.commands.commands.len();
        self.commands
            .commands
            .push(Draw::Shape(SceneCommand::PushRoundedClip {
                rect,
                radii: clamped,
            }));
        let scope = Scope {
            recording: self.commands,
            start,
        };
        draw(&mut Painter {
            commands: scope.recording,
            clip,
            scale_factor: self.scale_factor,
        });
    }

    /// Executes drawing inside a group opacity scope (`0.0..=1.0`).
    /// Restores the outer opacity even on unwind.
    pub fn with_opacity(&mut self, alpha: f32, draw: impl FnOnce(&mut Painter<'_>)) {
        if !alpha.is_finite() || alpha <= 0. {
            return;
        }
        let alpha = alpha.clamp(0., 1.);
        if alpha >= 1. {
            draw(self);
            return;
        }
        struct Scope<'a> {
            recording: &'a mut Recording,
            start: usize,
        }
        impl Drop for Scope<'_> {
            fn drop(&mut self) {
                if self.recording.commands.len() == self.start + 1 {
                    self.recording.commands.pop();
                } else {
                    self.recording
                        .commands
                        .push(Draw::Shape(SceneCommand::PopOpacity));
                }
            }
        }
        let start = self.commands.commands.len();
        self.commands
            .commands
            .push(Draw::Shape(SceneCommand::PushOpacity { alpha }));
        let scope = Scope {
            recording: self.commands,
            start,
        };
        draw(&mut Painter {
            commands: scope.recording,
            clip: self.clip,
            scale_factor: self.scale_factor,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meneau_core::{LinearGradient, Point};

    #[test]
    fn painter_records_rounded_gradient_shadow_and_scoped_states() {
        let mut rec = Recording::default();
        let bounds = Rect::new(0., 0., 100., 80.);
        {
            let mut p = rec.painter(bounds);
            p.shadow_rect(
                Rect::new(4., 4., 40., 20.),
                [6., 6.],
                BoxShadow::new(Color::BLACK, Point::new(0., 2.), 8., 0.),
            );
            p.fill_rounded_rect(Rect::new(4., 4., 40., 20.), [6., 6.], Color::WHITE);
            p.stroke_rounded_rect(Rect::new(4., 4., 40., 20.), [6., 6.], 1., Color::BLACK);
            p.stroke_edges_rect(
                Rect::new(4., 4., 40., 20.),
                Edges::new(0., 0., 2., 0.),
                Corners::all(0.),
                Color::WHITE,
            );
            p.gradient(
                bounds,
                [4., 4.],
                LinearGradient::new(Point::new(0., 0.), Point::new(1., 0.))
                    .with_stop(0., Color::BLACK)
                    .with_stop(1., Color::WHITE),
            );
            p.with_opacity(0.5, |p| {
                p.with_rounded_clip(bounds, Corners::all(8.), |p| {
                    p.fill_rect(Rect::new(10., 10., 20., 20.), Color::WHITE);
                });
            });
            // Empty scopes elide Push/Pop pairs cleanly.
            p.with_opacity(0.5, |_| {});
            p.with_rounded_clip(bounds, Corners::all(8.), |_| {});
        }
        let mut scene = Scene::new();
        rec.play(&mut scene);
        let cmds = scene.commands();
        assert!(
            cmds.iter()
                .any(|c| matches!(c, SceneCommand::ShadowRect { .. }))
        );
        assert!(
            cmds.iter()
                .any(|c| matches!(c, SceneCommand::GradientRect { .. }))
        );
        assert!(
            cmds.iter()
                .any(|c| matches!(c, SceneCommand::StrokeEdgesRect { .. }))
        );
        assert_eq!(
            cmds.iter()
                .filter(|c| matches!(c, SceneCommand::PushOpacity { .. }))
                .count(),
            1
        );
        assert_eq!(
            cmds.iter()
                .filter(|c| matches!(c, SceneCommand::PopOpacity))
                .count(),
            1
        );
        assert_eq!(
            cmds.iter()
                .filter(|c| matches!(c, SceneCommand::PushRoundedClip { .. }))
                .count(),
            1
        );
        assert_eq!(
            cmds.iter()
                .filter(|c| matches!(c, SceneCommand::PopClip))
                .count(),
            1
        );
    }
}
