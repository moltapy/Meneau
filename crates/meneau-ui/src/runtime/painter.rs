//! Logical-coordinate drawing, recorded separately from the destination scene.

use meneau_core::{
    BoxShadow, Color, Corners, Edges, Gradient, ImageData, ImageFit, Rect, Scene, SceneCommand,
    SceneTextRun, Size,
};

// Image, gradient, and text identifiers are local to a Scene. Keep their
// payloads until paint so publication can allocate identifiers in the
// destination namespace.
enum Draw {
    Shape(SceneCommand),
    Gradient(Rect, [f32; 2], Gradient),
    Image(Rect, [f32; 2], ImageData, ImageFit),
    Text(Box<SceneTextRun>),
}

#[derive(Default)]
pub(super) struct Recording(Vec<Draw>);

impl Recording {
    pub(super) fn painter(&mut self, clip: Rect) -> Painter<'_> {
        Painter {
            commands: self,
            clip,
        }
    }

    pub(super) fn play(&mut self, scene: &mut Scene) {
        for command in self.0.drain(..) {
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
}

impl Painter<'_> {
    /// Fills a rectangle in the current clip.
    pub fn fill_rect(&mut self, rect: Rect, color: Color) {
        self.fill_rounded_rect(rect, [0.; 2], color);
    }

    /// Fills a rounded rectangle in the current clip.
    pub fn fill_rounded_rect(&mut self, rect: Rect, radius: [f32; 2], color: Color) {
        if !self.clip.intersect(rect).is_empty() {
            self.commands.0.push(Draw::Shape(SceneCommand::FillRect {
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
            self.commands.0.push(Draw::Shape(SceneCommand::StrokeRect {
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
                .0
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
            self.commands.0.push(Draw::Shape(SceneCommand::ShadowRect {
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
            self.commands.0.push(Draw::Gradient(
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
                .0
                .push(Draw::Image(rect, sanitize_radius(radius), image, fit));
        }
    }

    /// Records a logical text run for the host's regular shaping pass.
    pub fn text(&mut self, run: SceneTextRun) {
        if !run.bounds.is_empty() && run.font_size.is_finite() && run.font_size > 0. {
            self.commands.0.push(Draw::Text(Box::new(run)));
        }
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
                if self.recording.0.len() == self.start + 1 {
                    self.recording.0.pop();
                } else {
                    self.recording.0.push(Draw::Shape(SceneCommand::PopClip));
                }
            }
        }
        let start = self.commands.0.len();
        self.commands
            .0
            .push(Draw::Shape(SceneCommand::PushClip { rect: clip }));
        let scope = Scope {
            recording: self.commands,
            start,
        };
        draw(&mut Painter {
            commands: scope.recording,
            clip,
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
                if self.recording.0.len() == self.start + 1 {
                    self.recording.0.pop();
                } else {
                    self.recording.0.push(Draw::Shape(SceneCommand::PopClip));
                }
            }
        }
        let start = self.commands.0.len();
        self.commands
            .0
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
                if self.recording.0.len() == self.start + 1 {
                    self.recording.0.pop();
                } else {
                    self.recording.0.push(Draw::Shape(SceneCommand::PopOpacity));
                }
            }
        }
        let start = self.commands.0.len();
        self.commands
            .0
            .push(Draw::Shape(SceneCommand::PushOpacity { alpha }));
        let scope = Scope {
            recording: self.commands,
            start,
        };
        draw(&mut Painter {
            commands: scope.recording,
            clip: self.clip,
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
