//! Builders only borrow the projection until a node is emitted.
use meneau_kernel::{
    Color, Decoration, NodeDesc, Rect, SliderPaint, Typography, WidgetKind,
    core::{BoxShadow, LinearGradient, TextStyleSpan},
    taffy::{self, Dimension, LengthPercentage as Space},
};
use meneau_view::{Node, ViewBuilder};

/// Built-in vectors and custom glyphs follow the foreground color.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum Icon {
    /// Start playback.
    Play,
    /// Add an item.
    Add,
    /// A glyph from a bundled or installed font.
    Glyph(&'static str, &'static str),
}
impl Icon {
    fn vector(self) -> Option<meneau_kernel::core::kurbo::BezPath> {
        let mut path = meneau_kernel::core::kurbo::BezPath::new();
        let points: &[(f64, f64)] = match self {
            Self::Play => &[(0.14, 0.02), (0.94, 0.5), (0.14, 0.98)],
            Self::Add => &[
                (0.43, 0.05),
                (0.57, 0.05),
                (0.57, 0.43),
                (0.95, 0.43),
                (0.95, 0.57),
                (0.57, 0.57),
                (0.57, 0.95),
                (0.43, 0.95),
                (0.43, 0.57),
                (0.05, 0.57),
                (0.05, 0.43),
                (0.43, 0.43),
            ],
            Self::Glyph(..) => return None,
        };
        path.move_to(points[0]);
        for &p in &points[1..] {
            path.line_to(p);
        }
        path.close_path();
        Some(path)
    }
}

/// Common controls implemented as ordinary retained primitives.
pub trait WidgetExt<'v, A> {
    /// Start a button with an accessible label.
    fn button(&mut self, label: &str) -> Button<'_, 'v, A>;
    /// Start a styled single-line label.
    fn text(&mut self, label: &str) -> Text<'_, 'v, A>;
    /// Start one shaped line with multiple foreground colors.
    fn rich_text(&mut self) -> Text<'_, 'v, A> {
        self.text("")
    }
    /// Horizontal flex container.
    fn row(&mut self, children: impl IntoIterator<Item = Node>) -> Stack<'_, 'v, A>;
    /// Vertical flex container.
    fn column(&mut self, children: impl IntoIterator<Item = Node>) -> Stack<'_, 'v, A>;
    /// A controlled normalized range. Resolve drags with Kernel::slider_fraction.
    fn slider(&mut self, fraction: f32) -> Slider<'_, 'v, A>;
}
impl<'v, A> WidgetExt<'v, A> for ViewBuilder<'v, A> {
    fn button(&mut self, label: &str) -> Button<'_, 'v, A> {
        let mut d = NodeDesc::new(WidgetKind::Button);
        d.style.align_items = taffy::AlignItems::CENTER;
        d.style.justify_content = taffy::JustifyContent::CENTER;
        d.props.radius = 8.;
        Button {
            ui: self,
            d,
            label: label.into(),
            icon: None,
            variant: Variant::Normal,
            fill: None,
            hover: None,
            pressed: None,
            ink: None,
            ty: Typography::default(),
            fx: Decoration::default(),
        }
        .height(36)
        .padding_x(14)
        .gap(8)
    }
    fn text(&mut self, label: &str) -> Text<'_, 'v, A> {
        let mut d = NodeDesc::new(WidgetKind::Text);
        d.props.ink = self.theme().text;
        Text {
            ui: self,
            d,
            value: label.into(),
            ty: Typography::default(),
            spans: vec![],
        }
    }
    fn row(&mut self, children: impl IntoIterator<Item = Node>) -> Stack<'_, 'v, A> {
        Stack {
            ui: self,
            d: NodeDesc::new(WidgetKind::Container),
            children: children.into_iter().collect(),
        }
    }
    fn column(&mut self, children: impl IntoIterator<Item = Node>) -> Stack<'_, 'v, A> {
        let mut s = self.row(children);
        s.d.style.flex_direction = taffy::FlexDirection::Column;
        s
    }
    fn slider(&mut self, fraction: f32) -> Slider<'_, 'v, A> {
        let mut d = NodeDesc::new(WidgetKind::Slider);
        let t = self.theme();
        d.props.ink = t.focus;
        let paint = SliderPaint {
            fraction: if fraction.is_finite() {
                fraction.clamp(0., 1.)
            } else {
                0.
            },
            track: t.border,
            accent: t.accent,
            inset: 6.,
        };
        Slider { ui: self, d, paint }.width(160).height(24)
    }
}
macro_rules! layout {
    () => {
        /// Stable sibling identity.
        pub fn key(mut self, k: u64) -> Self {
            self.d.key = Some(k);
            self
        }
        /// Explicit canvas placement in logical pixels.
        pub fn at(mut self, b: Rect) -> Self {
            self.d = self.d.at(b);
            self
        }
        /// Preferred width in logical pixels.
        pub fn width(mut self, w: impl Into<f64>) -> Self {
            self.d.style.size.width = Dimension::length(w.into().max(0.) as f32);
            self
        }
        /// Preferred height in logical pixels.
        pub fn height(mut self, h: impl Into<f64>) -> Self {
            self.d.style.size.height = Dimension::length(h.into().max(0.) as f32);
            self
        }
    };
}
macro_rules! spacing {
    () => {
        /// Symmetric horizontal content inset.
        pub fn padding_x(mut self, v: impl Into<f64>) -> Self {
            let p = Space::length(v.into().max(0.) as f32);
            self.d.style.padding.left = p;
            self.d.style.padding.right = p;
            self
        }
        /// Symmetric vertical content inset.
        pub fn padding_y(mut self, v: impl Into<f64>) -> Self {
            let p = Space::length(v.into().max(0.) as f32);
            self.d.style.padding.top = p;
            self.d.style.padding.bottom = p;
            self
        }
        /// Space between adjacent children.
        pub fn gap(mut self, v: impl Into<f64>) -> Self {
            let p = Space::length(v.into().max(0.) as f32);
            self.d.style.gap = taffy::Size {
                width: p,
                height: p,
            };
            self
        }
    };
}
macro_rules! typography {
    () => {
        /// Named family or CSS generic family.
        pub fn font(mut self, f: impl Into<String>) -> Self {
            self.ty.family = Some(f.into());
            self
        }
        /// Body size in logical pixels.
        pub fn font_size(mut self, v: impl Into<f64>) -> Self {
            self.ty.size = Some(v.into() as f32);
            self
        }
        /// OpenType weight.
        pub fn weight(mut self, v: u16) -> Self {
            self.ty.weight = Some(v);
            self
        }
        /// Request weight 600.
        pub fn semibold(self) -> Self {
            self.weight(600)
        }
        /// Line height in logical pixels.
        pub fn line_height(mut self, v: impl Into<f64>) -> Self {
            self.ty.line_height = Some(v.into() as f32);
            self
        }
    };
}

/// Configurable flex layout.
#[must_use]
pub struct Stack<'u, 'v, A> {
    ui: &'u mut ViewBuilder<'v, A>,
    d: NodeDesc,
    children: Vec<Node>,
}
impl<A> Stack<'_, '_, A> {
    layout!();
    spacing!();
    /// Center items across the direction of flow.
    pub fn center(mut self) -> Self {
        self.d.style.align_items = taffy::AlignItems::CENTER;
        self
    }
    /// Append the configured parent.
    pub fn build(self) -> Node {
        self.ui.node(self.d, self.children)
    }
}
/// One semantic label with optional syntax or search highlighting.
#[must_use]
pub struct Text<'u, 'v, A> {
    ui: &'u mut ViewBuilder<'v, A>,
    d: NodeDesc,
    ty: Typography,
    value: String,
    spans: Vec<TextStyleSpan>,
}
impl<A> Text<'_, '_, A> {
    layout!();
    typography!();
    /// Default foreground.
    pub fn color(mut self, c: Color) -> Self {
        self.d.props.ink = c;
        self
    }
    /// Truncate at grapheme boundaries after layout.
    pub fn ellipsis(mut self) -> Self {
        self.d.props.ellipsis = true;
        self.d.style.min_size.width = taffy::LengthPercentageAuto::length(0.);
        self
    }
    /// Append one UTF-8 range with a foreground override.
    pub fn span(mut self, t: &str, c: Color) -> Self {
        let start = self.value.len();
        self.value.push_str(t);
        if !t.is_empty() {
            self.spans.push(TextStyleSpan {
                range: start..self.value.len(),
                color: Some(c),
                weight: None,
                italic: None,
                underline: None,
                strikethrough: None,
                background: None,
            })
        }
        self
    }
    /// Append exactly one text node.
    pub fn build(mut self) -> Node {
        self.d.props.text = self.value.into();
        self.d.props.typography = Some(self.ty.into());
        if !self.spans.is_empty() {
            self.d.props.spans = Some(self.spans.into())
        }
        self.ui.node(self.d, [])
    }
}
enum Variant {
    Normal,
    Primary,
    Ghost,
}
/// Theme-aware button with a single activation and optional decorative icon.
#[must_use]
pub struct Button<'u, 'v, A> {
    ui: &'u mut ViewBuilder<'v, A>,
    d: NodeDesc,
    label: String,
    icon: Option<Icon>,
    variant: Variant,
    ty: Typography,
    fx: Decoration,
    fill: Option<Color>,
    hover: Option<Color>,
    pressed: Option<Color>,
    ink: Option<Color>,
}
fn shade(c: Color, f: f32) -> Color {
    Color::rgba(
        (c.r as f32 * f) as u8,
        (c.g as f32 * f) as u8,
        (c.b as f32 * f) as u8,
        c.a,
    )
}
impl<A> Button<'_, '_, A> {
    layout!();
    spacing!();
    typography!();
    /// Leading decorative symbol.
    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = Some(i);
        self
    }
    /// Use the theme accent and its contrast color.
    pub fn primary(mut self) -> Self {
        self.variant = Variant::Primary;
        self
    }
    /// Transparent until interaction.
    pub fn ghost(mut self) -> Self {
        self.variant = Variant::Ghost;
        self
    }
    /// Override idle background.
    pub fn fill(mut self, c: Color) -> Self {
        self.fill = Some(c);
        self
    }
    /// Override foreground.
    pub fn color(mut self, c: Color) -> Self {
        self.ink = Some(c);
        self
    }
    /// Override pointer hover fill.
    pub fn hover_bg(mut self, c: Color) -> Self {
        self.hover = Some(c);
        self
    }
    /// Override captured pointer fill.
    pub fn pressed_bg(mut self, c: Color) -> Self {
        self.pressed = Some(c);
        self
    }
    /// Application-controlled toggle state.
    pub fn selected(mut self, v: bool) -> Self {
        self.d.props.selected = Some(v);
        self
    }
    /// Block keyboard, pointer and accessibility activation.
    pub fn disabled(mut self, v: bool) -> Self {
        self.d.props.disabled = v;
        self
    }
    /// Fixed corner radius.
    pub fn rounded(mut self, v: impl Into<f64>) -> Self {
        self.fx.pill = false;
        self.d.props.radius = v.into().max(0.) as f32;
        self
    }
    /// Radius derived from the final layout.
    pub fn rounded_full(mut self) -> Self {
        self.fx.pill = true;
        self
    }
    /// Paint a border-box gradient when idle.
    pub fn gradient(mut self, g: LinearGradient) -> Self {
        self.fx.gradient = Some(g);
        self
    }
    /// Paint a shadow behind the button.
    pub fn shadow(mut self, s: BoxShadow) -> Self {
        self.fx.shadow = Some(s);
        self
    }
    /// Bind one activation and emit the button.
    pub fn on_click(mut self, a: A) -> Node {
        self.d.props.action = Some(self.ui.bind(a));
        self.build()
    }
    /// Emit without adding another action.
    pub fn build(mut self) -> Node {
        let t = self.ui.theme();
        let (base, fg) = if self.d.props.selected == Some(true) {
            (t.selected, t.on_selected)
        } else {
            match self.variant {
                Variant::Primary => (t.accent, t.on_accent),
                Variant::Ghost => (Color::TRANSPARENT, t.text),
                Variant::Normal => (t.panel, t.text),
            }
        };
        let base = self.fill.unwrap_or(base);
        let hover = self
            .hover
            .unwrap_or(if matches!(self.variant, Variant::Primary) {
                shade(base, 0.9)
            } else {
                t.hover
            });
        let p = &mut self.d.props;
        p.fill = if p.disabled { t.panel_active } else { base };
        p.ink = t.focus;
        p.hover = Some(hover);
        p.pressed = Some(self.pressed.unwrap_or(shade(hover, 0.85)));
        p.name = Some(self.label.clone().into());
        if self.fx != Decoration::default() {
            p.decoration = Some(self.fx.into());
        }
        let mut children = Vec::with_capacity(2);
        let color = if p.disabled {
            t.muted
        } else {
            self.ink.unwrap_or(fg)
        };
        if let Some(icon) = self.icon {
            let mut d = NodeDesc::new(WidgetKind::Container);
            d.props.ink = color;
            d.props.decorative = true;
            d.style.flex_shrink = 0.;
            if let Icon::Glyph(symbol, font) = icon {
                d.kind = WidgetKind::Text;
                let mut ty = self.ty.clone();
                ty.family = Some(font.to_owned());
                d.props.text = symbol.into();
                d.props.typography = Some(ty.into());
            } else {
                let size = Dimension::length(self.ty.size.unwrap_or(14.));
                d.style.size = taffy::Size {
                    width: size,
                    height: size,
                };
                let mut decoration = Decoration::default();
                decoration.path = icon.vector();
                d.props.decoration = Some(decoration.into());
            }
            children.push(self.ui.node(d, []));
        }
        let mut d = NodeDesc::new(WidgetKind::Text);
        d.props.ink = color;
        d.props.text = self.label.into();
        d.props.typography = Some(self.ty.into());
        d.props.decorative = true;
        d.style.min_size.width = taffy::LengthPercentageAuto::length(0.);
        d.props.ellipsis = true;
        children.push(self.ui.node(d, []));
        self.ui.node(self.d, children)
    }
}
/// Horizontal range with an application-owned value.
#[must_use]
pub struct Slider<'u, 'v, A> {
    ui: &'u mut ViewBuilder<'v, A>,
    d: NodeDesc,
    paint: SliderPaint,
}
impl<A> Slider<'_, '_, A> {
    layout!();
    /// Accessible name.
    pub fn name(mut self, s: &str) -> Self {
        self.d.props.name = Some(s.into());
        self
    }
    /// Active color.
    pub fn accent(mut self, c: Color) -> Self {
        self.paint.accent = c;
        self
    }
    /// Horizontal distance between the widget edge and each track endpoint.
    pub fn inset(mut self, v: impl Into<f64>) -> Self {
        self.paint.inset = (v.into() as f32).max(0.);
        self
    }
    /// Track background.
    pub fn track(mut self, c: Color) -> Self {
        self.paint.track = c;
        self
    }
    /// Bind the owning action. Read the drag fraction through the kernel.
    pub fn on_change(mut self, a: A) -> Node {
        self.d.props.action = Some(self.ui.bind(a));
        self.build()
    }
    /// Emit the range.
    pub fn build(mut self) -> Node {
        self.d.props.slider = Some(self.paint);
        self.ui.node(self.d, [])
    }
}
