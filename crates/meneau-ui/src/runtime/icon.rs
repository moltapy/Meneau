//! Built-in 24×24 logical-coordinate vector [`Icon`] recipes and the [`IconElement`] leaf.
//!
//! All 32 built-in icons are defined purely in terms of [`Path`] and [`Painter`] primitives
//! without external icon fonts, SVG parsers, or bundled asset files.

use std::f32::consts::{FRAC_PI_4, PI};

use meneau_core::{Color, Element, LayoutNode, Pixels, Point, Rect, Scene, Size, px};

use super::canvas::fixed_leaf;
use super::painter::{Painter, Recording};
use super::path::{LineCap, LineJoin, Path, StrokeStyle};
use super::store::{AppContext, Reactive, SharedString};
use super::{UiElement, WindowContext};

const DEFAULT_ICON_SIZE: f32 = 16.0;
const DESIGN_GRID: f32 = 24.0;
const DEFAULT_DESIGN_STROKE: f32 = 2.0;

/// Built-in 24×24 logical-coordinate vector icon identifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Icon {
    /// Checkmark confirmation glyph.
    Check,
    /// Cross (`×`) dismiss or close glyph.
    Close,
    /// Plus (`+`) add or create glyph.
    Plus,
    /// Minus (`−`) subtract or collapse glyph.
    Minus,
    /// Left-pointing chevron disclosure glyph.
    ChevronLeft,
    /// Right-pointing chevron disclosure glyph.
    ChevronRight,
    /// Upward-pointing chevron disclosure glyph.
    ChevronUp,
    /// Downward-pointing chevron disclosure glyph.
    ChevronDown,
    /// Left-pointing directional arrow glyph.
    ArrowLeft,
    /// Right-pointing directional arrow glyph.
    ArrowRight,
    /// Upward-pointing directional arrow glyph.
    ArrowUp,
    /// Downward-pointing directional arrow glyph.
    ArrowDown,
    /// Magnifying glass search glyph.
    Search,
    /// Directory folder glyph.
    Folder,
    /// Document page glyph.
    File,
    /// Diskette save glyph.
    Save,
    /// Overlapping sheets copy glyph.
    Copy,
    /// Trash can delete glyph.
    Trash,
    /// Pencil edit glyph.
    Edit,
    /// Gear settings glyph.
    Settings,
    /// Three horizontal bars menu glyph.
    Menu,
    /// Three horizontal dots overflow glyph.
    MoreHorizontal,
    /// Three vertical dots overflow glyph.
    MoreVertical,
    /// Circular arrow refresh or reload glyph.
    Refresh,
    /// Circle with `i` information glyph.
    Info,
    /// Triangle with `!` warning glyph.
    Warning,
    /// Circle with `×` error glyph.
    Error,
    /// Circle with checkmark success glyph.
    Success,
    /// Open eye visibility glyph.
    Eye,
    /// Crossed-out eye hidden-visibility glyph.
    EyeOff,
    /// Right-pointing media play triangle glyph.
    Play,
    /// Two vertical bars media pause glyph.
    Pause,
}

struct GridTransform {
    ox: f32,
    oy: f32,
    scale: f32,
}

impl GridTransform {
    fn from_bounds(bounds: Rect) -> Option<Self> {
        if bounds.is_empty() {
            return None;
        }
        let side = bounds.width.min(bounds.height);
        if !side.is_finite() || side <= 0.0 {
            return None;
        }
        let scale = side / DESIGN_GRID;
        if !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        let ox = bounds.x + (bounds.width - side) * 0.5;
        let oy = bounds.y + (bounds.height - side) * 0.5;
        Some(Self { ox, oy, scale })
    }

    #[inline]
    fn pt(&self, x: f32, y: f32) -> Point {
        Point::new(self.ox + x * self.scale, self.oy + y * self.scale)
    }

    #[inline]
    fn len(&self, d: f32) -> f32 {
        d * self.scale
    }

    #[inline]
    fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::new(
            self.ox + x * self.scale,
            self.oy + y * self.scale,
            w * self.scale,
            h * self.scale,
        )
    }
}

impl Icon {
    /// Draws this icon scaled uniformly and centered from its `24×24` design grid into `bounds`.
    ///
    /// When `stroke_width` is `None`, stroke thickness scales proportionally (`2.0` design units).
    /// When `stroke_width` is `Some(width)`, `width` is used directly in logical pixels
    /// (non-positive or non-finite values draw nothing).
    pub fn render(
        &self,
        painter: &mut Painter<'_>,
        bounds: Rect,
        color: Color,
        stroke_width: Option<f32>,
    ) {
        if color.a == 0 {
            return;
        }
        let Some(g) = GridTransform::from_bounds(bounds) else {
            return;
        };
        let sw = match stroke_width {
            Some(w) if w.is_finite() && w > 0.0 => w,
            Some(_) => return,
            None => g.len(DEFAULT_DESIGN_STROKE),
        };
        if !sw.is_finite() || sw <= 0.0 {
            return;
        }
        let style = StrokeStyle::new(sw)
            .cap(LineCap::Round)
            .join(LineJoin::Round);

        match self {
            Self::Check => {
                painter.stroke_polyline(
                    &[g.pt(4.5, 12.5), g.pt(9.5, 17.5), g.pt(19.5, 6.5)],
                    style,
                    color,
                );
            }
            Self::Close => {
                painter.draw_line(g.pt(6.0, 6.0), g.pt(18.0, 18.0), style, color);
                painter.draw_line(g.pt(18.0, 6.0), g.pt(6.0, 18.0), style, color);
            }
            Self::Plus => {
                painter.draw_line(g.pt(12.0, 5.0), g.pt(12.0, 19.0), style, color);
                painter.draw_line(g.pt(5.0, 12.0), g.pt(19.0, 12.0), style, color);
            }
            Self::Minus => {
                painter.draw_line(g.pt(5.0, 12.0), g.pt(19.0, 12.0), style, color);
            }
            Self::ChevronLeft => {
                painter.stroke_polyline(
                    &[g.pt(15.0, 6.0), g.pt(9.0, 12.0), g.pt(15.0, 18.0)],
                    style,
                    color,
                );
            }
            Self::ChevronRight => {
                painter.stroke_polyline(
                    &[g.pt(9.0, 6.0), g.pt(15.0, 12.0), g.pt(9.0, 18.0)],
                    style,
                    color,
                );
            }
            Self::ChevronUp => {
                painter.stroke_polyline(
                    &[g.pt(6.0, 15.0), g.pt(12.0, 9.0), g.pt(18.0, 15.0)],
                    style,
                    color,
                );
            }
            Self::ChevronDown => {
                painter.stroke_polyline(
                    &[g.pt(6.0, 9.0), g.pt(12.0, 15.0), g.pt(18.0, 9.0)],
                    style,
                    color,
                );
            }
            Self::ArrowLeft => {
                painter.draw_line(g.pt(19.0, 12.0), g.pt(5.0, 12.0), style, color);
                painter.stroke_polyline(
                    &[g.pt(11.5, 5.5), g.pt(5.0, 12.0), g.pt(11.5, 18.5)],
                    style,
                    color,
                );
            }
            Self::ArrowRight => {
                painter.draw_line(g.pt(5.0, 12.0), g.pt(19.0, 12.0), style, color);
                painter.stroke_polyline(
                    &[g.pt(12.5, 5.5), g.pt(19.0, 12.0), g.pt(12.5, 18.5)],
                    style,
                    color,
                );
            }
            Self::ArrowUp => {
                painter.draw_line(g.pt(12.0, 19.0), g.pt(12.0, 5.0), style, color);
                painter.stroke_polyline(
                    &[g.pt(5.5, 11.5), g.pt(12.0, 5.0), g.pt(18.5, 11.5)],
                    style,
                    color,
                );
            }
            Self::ArrowDown => {
                painter.draw_line(g.pt(12.0, 5.0), g.pt(12.0, 19.0), style, color);
                painter.stroke_polyline(
                    &[g.pt(5.5, 12.5), g.pt(12.0, 19.0), g.pt(18.5, 12.5)],
                    style,
                    color,
                );
            }
            Self::Search => {
                painter.stroke_circle(g.pt(11.0, 11.0), g.len(6.5), style, color);
                painter.draw_line(g.pt(15.8, 15.8), g.pt(20.5, 20.5), style, color);
            }
            Self::Folder => {
                let mut b = Path::builder();
                b.move_to(g.pt(3.0, 6.0))
                    .line_to(g.pt(9.5, 6.0))
                    .line_to(g.pt(11.5, 8.5))
                    .line_to(g.pt(21.0, 8.5))
                    .line_to(g.pt(21.0, 19.0))
                    .line_to(g.pt(3.0, 19.0))
                    .close();
                painter.stroke_path(&b.build(), style, color);
            }
            Self::File => {
                let mut b = Path::builder();
                b.move_to(g.pt(6.0, 3.0))
                    .line_to(g.pt(14.5, 3.0))
                    .line_to(g.pt(19.0, 7.5))
                    .line_to(g.pt(19.0, 21.0))
                    .line_to(g.pt(6.0, 21.0))
                    .close();
                b.move_to(g.pt(14.0, 3.0))
                    .line_to(g.pt(14.0, 8.0))
                    .line_to(g.pt(19.0, 8.0));
                painter.stroke_path(&b.build(), style, color);
            }
            Self::Save => {
                let mut b = Path::builder();
                b.move_to(g.pt(4.0, 4.0))
                    .line_to(g.pt(16.5, 4.0))
                    .line_to(g.pt(20.0, 7.5))
                    .line_to(g.pt(20.0, 20.0))
                    .line_to(g.pt(4.0, 20.0))
                    .close();
                b.move_to(g.pt(8.0, 4.0))
                    .line_to(g.pt(8.0, 9.0))
                    .line_to(g.pt(15.0, 9.0))
                    .line_to(g.pt(15.0, 4.0));
                b.rect(g.rect(7.0, 13.5, 10.0, 6.5));
                painter.stroke_path(&b.build(), style, color);
            }
            Self::Copy => {
                let mut b = Path::builder();
                b.rect(g.rect(9.0, 9.0, 11.0, 11.0));
                b.move_to(g.pt(15.0, 9.0))
                    .line_to(g.pt(15.0, 4.0))
                    .line_to(g.pt(4.0, 4.0))
                    .line_to(g.pt(4.0, 15.0))
                    .line_to(g.pt(9.0, 15.0));
                painter.stroke_path(&b.build(), style, color);
            }
            Self::Trash => {
                let mut b = Path::builder();
                b.move_to(g.pt(4.0, 7.0)).line_to(g.pt(20.0, 7.0));
                b.move_to(g.pt(9.0, 7.0))
                    .line_to(g.pt(9.0, 4.0))
                    .line_to(g.pt(15.0, 4.0))
                    .line_to(g.pt(15.0, 7.0));
                b.move_to(g.pt(6.0, 7.0))
                    .line_to(g.pt(7.0, 20.0))
                    .line_to(g.pt(17.0, 20.0))
                    .line_to(g.pt(18.0, 7.0));
                b.move_to(g.pt(10.0, 11.0)).line_to(g.pt(10.0, 16.5));
                b.move_to(g.pt(14.0, 11.0)).line_to(g.pt(14.0, 16.5));
                painter.stroke_path(&b.build(), style, color);
            }
            Self::Edit => {
                let mut b = Path::builder();
                b.move_to(g.pt(16.5, 3.5))
                    .line_to(g.pt(20.5, 7.5))
                    .line_to(g.pt(8.0, 20.0))
                    .line_to(g.pt(4.0, 20.0))
                    .line_to(g.pt(4.0, 16.0))
                    .close();
                b.move_to(g.pt(13.5, 6.5)).line_to(g.pt(17.5, 10.5));
                painter.stroke_path(&b.build(), style, color);
            }
            Self::Settings => {
                let mut b = Path::builder();
                let inner_r = 6.8f32;
                let outer_r = 9.2f32;
                let half_tooth = 0.14f32;
                let half_valley = 0.24f32;
                for i in 0..8 {
                    let base = (i as f32) * FRAC_PI_4;
                    let a0 = base - half_valley;
                    let a1 = base - half_tooth;
                    let a2 = base + half_tooth;
                    let a3 = base + half_valley;
                    let p0 = g.pt(12.0 + inner_r * a0.cos(), 12.0 + inner_r * a0.sin());
                    let p1 = g.pt(12.0 + outer_r * a1.cos(), 12.0 + outer_r * a1.sin());
                    let p2 = g.pt(12.0 + outer_r * a2.cos(), 12.0 + outer_r * a2.sin());
                    let p3 = g.pt(12.0 + inner_r * a3.cos(), 12.0 + inner_r * a3.sin());
                    if i == 0 {
                        b.move_to(p0);
                    } else {
                        b.line_to(p0);
                    }
                    b.line_to(p1).line_to(p2).line_to(p3);
                }
                b.close();
                b.circle(g.pt(12.0, 12.0), g.len(3.0));
                painter.stroke_path(&b.build(), style, color);
            }
            Self::Menu => {
                painter.draw_line(g.pt(4.0, 6.5), g.pt(20.0, 6.5), style, color);
                painter.draw_line(g.pt(4.0, 12.0), g.pt(20.0, 12.0), style, color);
                painter.draw_line(g.pt(4.0, 17.5), g.pt(20.0, 17.5), style, color);
            }
            Self::MoreHorizontal => {
                let dot_r = (sw * 0.85).max(g.len(1.4));
                painter.fill_circle(g.pt(6.0, 12.0), dot_r, color);
                painter.fill_circle(g.pt(12.0, 12.0), dot_r, color);
                painter.fill_circle(g.pt(18.0, 12.0), dot_r, color);
            }
            Self::MoreVertical => {
                let dot_r = (sw * 0.85).max(g.len(1.4));
                painter.fill_circle(g.pt(12.0, 6.0), dot_r, color);
                painter.fill_circle(g.pt(12.0, 12.0), dot_r, color);
                painter.fill_circle(g.pt(12.0, 18.0), dot_r, color);
            }
            Self::Refresh => {
                // 270-degree clockwise sweep ending at (12 + 8*cos(-PI/4), 12 + 8*sin(-PI/4))
                let mut b = Path::builder();
                b.arc(g.pt(12.0, 12.0), g.len(8.0), FRAC_PI_4, 1.5 * PI);
                let tip_x = 12.0 + 8.0 * FRAC_PI_4.cos();
                let tip_y = 12.0 - 8.0 * FRAC_PI_4.sin();
                b.move_to(g.pt(tip_x, tip_y - 4.2))
                    .line_to(g.pt(tip_x, tip_y))
                    .line_to(g.pt(tip_x - 4.2, tip_y));
                painter.stroke_path(&b.build(), style, color);
            }
            Self::Info => {
                painter.stroke_circle(g.pt(12.0, 12.0), g.len(9.0), style, color);
                painter.draw_line(g.pt(12.0, 11.5), g.pt(12.0, 16.5), style, color);
                painter.fill_circle(g.pt(12.0, 8.0), (sw * 0.65).max(g.len(1.0)), color);
            }
            Self::Warning => {
                let mut b = Path::builder();
                b.move_to(g.pt(12.0, 4.0))
                    .line_to(g.pt(21.0, 19.5))
                    .line_to(g.pt(3.0, 19.5))
                    .close();
                b.move_to(g.pt(12.0, 9.5)).line_to(g.pt(12.0, 14.0));
                painter.stroke_path(&b.build(), style, color);
                painter.fill_circle(g.pt(12.0, 16.8), (sw * 0.65).max(g.len(1.0)), color);
            }
            Self::Error => {
                painter.stroke_circle(g.pt(12.0, 12.0), g.len(9.0), style, color);
                painter.draw_line(g.pt(9.2, 9.2), g.pt(14.8, 14.8), style, color);
                painter.draw_line(g.pt(14.8, 9.2), g.pt(9.2, 14.8), style, color);
            }
            Self::Success => {
                painter.stroke_circle(g.pt(12.0, 12.0), g.len(9.0), style, color);
                painter.stroke_polyline(
                    &[g.pt(8.2, 12.2), g.pt(10.8, 14.8), g.pt(15.8, 9.5)],
                    style,
                    color,
                );
            }
            Self::Eye => {
                let mut b = Path::builder();
                b.move_to(g.pt(2.5, 12.0))
                    .quad_to(g.pt(12.0, 4.2), g.pt(21.5, 12.0))
                    .quad_to(g.pt(12.0, 19.8), g.pt(2.5, 12.0))
                    .close();
                b.circle(g.pt(12.0, 12.0), g.len(3.0));
                painter.stroke_path(&b.build(), style, color);
            }
            Self::EyeOff => {
                let mut b = Path::builder();
                b.move_to(g.pt(2.5, 12.0))
                    .quad_to(g.pt(12.0, 4.2), g.pt(21.5, 12.0))
                    .quad_to(g.pt(12.0, 19.8), g.pt(2.5, 12.0))
                    .close();
                b.circle(g.pt(12.0, 12.0), g.len(2.8));
                b.move_to(g.pt(4.0, 4.0)).line_to(g.pt(20.0, 20.0));
                painter.stroke_path(&b.build(), style, color);
            }
            Self::Play => {
                let mut b = Path::builder();
                b.move_to(g.pt(7.0, 5.0))
                    .line_to(g.pt(19.0, 12.0))
                    .line_to(g.pt(7.0, 19.0))
                    .close();
                painter.stroke_path(&b.build(), style, color);
            }
            Self::Pause => {
                let mut b = Path::builder();
                b.rect(g.rect(6.5, 5.0, 3.5, 14.0));
                b.rect(g.rect(14.0, 5.0, 3.5, 14.0));
                painter.stroke_path(&b.build(), style, color);
            }
        }
    }
}

/// Creates a fixed-size vector [`IconElement`] leaf (default `16.0 × 16.0` logical pixels).
///
/// Decorative by default: omits focusable and semantic nodes unless
/// [`IconElement::accessibility_label`] is explicitly provided.
pub fn icon(kind: Icon) -> IconElement {
    IconElement::new(kind)
}

/// Fixed-size vector icon element participating in layout, clipping, and reactive color updates.
#[must_use]
pub struct IconElement {
    kind: Icon,
    size: Pixels,
    color: Option<Reactive<Color>>,
    stroke_width: Option<f32>,
    accessibility_label: Option<SharedString>,
}

impl IconElement {
    /// Creates a new [`IconElement`] for `kind` with default `16.0` logical pixel size.
    pub fn new(kind: Icon) -> Self {
        Self {
            kind,
            size: px(DEFAULT_ICON_SIZE),
            color: None,
            stroke_width: None,
            accessibility_label: None,
        }
    }

    /// Sets the logical square width and height of the icon (defaults to `16.0` px).
    pub fn size(mut self, size: impl Into<Pixels>) -> Self {
        let raw = size.into().get();
        let safe = if raw.is_finite() && raw >= 0.0 {
            raw
        } else {
            0.0
        };
        self.size = px(safe);
        self
    }

    /// Sets a static or reactive [`Signal`](super::Signal)/[`Memo`](super::Memo) icon color
    /// (defaults to global [`Theme::text`](meneau_theme::Theme::text)).
    pub fn color(mut self, color: impl Into<Reactive<Color>>) -> Self {
        self.color = Some(color.into());
        self
    }

    /// Overrides the logical stroke width in pixels (otherwise scaled proportionally to [`Self::size`]).
    pub fn stroke_width(mut self, width: f32) -> Self {
        self.stroke_width = Some(width);
        self
    }

    /// Attaches an accessible label to the icon; when omitted, the icon is treated as decorative.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.accessibility_label = Some(label.into());
        self
    }
}

impl UiElement for IconElement {
    type RequestLayoutState = ();
    type PrepaintState = Rect;

    fn request_layout(&mut self, _: &mut WindowContext, _: &mut AppContext) -> (Element, ()) {
        let side = self.size.get();
        let safe = if side.is_finite() && side >= 0.0 {
            side
        } else {
            0.0
        };
        (fixed_leaf(Size::new(safe, safe)), ())
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        _: &LayoutNode,
        _: &mut (),
        window: &mut WindowContext,
        _: &mut AppContext,
    ) -> Rect {
        if let Some(label) = self.accessibility_label.as_ref()
            && !label.is_empty()
        {
            window.semantic_label(bounds, label.as_str());
        }
        bounds.intersect(window.current_clip())
    }

    fn paint(
        &mut self,
        bounds: Rect,
        _: &LayoutNode,
        _: &mut (),
        clip: &mut Rect,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut Scene,
    ) {
        let default_color = cx.theme().text;
        let color = match &self.color {
            None => default_color,
            Some(reactive) => match reactive.binding() {
                Some(sig) => sig.get(cx).unwrap_or(default_color),
                None => reactive.resolve(cx, default_color),
            },
        };
        if bounds.is_empty() || clip.is_empty() || color.a == 0 {
            return;
        }
        let scale = window.scale_factor();
        let mut commands = Recording::default();
        commands
            .painter_with_scale(*clip, scale)
            .with_clip(*clip, |p| {
                self.kind.render(p, bounds, color, self.stroke_width);
            });
        commands.play_with_cache(scene, window.path_cache(), scale);
    }
}
