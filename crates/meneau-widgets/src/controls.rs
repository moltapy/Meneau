//! Builders only borrow the projection until a node is emitted.
use crate::{RichText, SpanStyle};
use meneau_kernel::accesskit::Role;
use meneau_kernel::{
    Color, Decoration, NodeDesc, Rect, SliderPaint, Typography, WidgetKind,
    core::{BoxShadow, LinearGradient},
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
    /// Pause playback.
    Pause,
    /// Move backwards.
    Previous,
    /// Move forward.
    Next,
    /// Expand an item.
    ChevronRight,
    /// Collapse an item.
    ChevronDown,
    /// Close or dismiss.
    Close,
    /// Selection indicator.
    Check,
    /// Remove an item.
    Minus,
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
            Self::Pause | Self::Previous | Self::Next => {
                let (left, right) = match self {
                    Self::Previous => (0.04, 0.17),
                    Self::Next => (0.83, 0.96),
                    _ => (0.13, 0.4),
                };
                path.move_to((left, 0.));
                path.line_to((right, 0.));
                path.line_to((right, 1.));
                path.line_to((left, 1.));
                path.close_path();
                match self {
                    Self::Pause => &[(0.6, 0.), (0.87, 0.), (0.87, 1.), (0.6, 1.)],
                    Self::Previous => &[(0.96, 0.), (0.17, 0.5), (0.96, 1.)],
                    _ => &[(0.04, 0.), (0.83, 0.5), (0.04, 1.)],
                }
            }
            Self::Check => &[
                (0.02, 0.52),
                (0.14, 0.4),
                (0.39, 0.65),
                (0.86, 0.14),
                (0.98, 0.26),
                (0.39, 0.89),
            ],
            Self::Minus => &[(0.08, 0.42), (0.92, 0.42), (0.92, 0.58), (0.08, 0.58)],
            Self::Close => &[
                (0.05, 0.16),
                (0.16, 0.05),
                (0.5, 0.39),
                (0.84, 0.05),
                (0.95, 0.16),
                (0.61, 0.5),
                (0.95, 0.84),
                (0.84, 0.95),
                (0.5, 0.61),
                (0.16, 0.95),
                (0.05, 0.84),
                (0.39, 0.5),
            ],
            Self::ChevronRight => &[
                (0.24, 0.13),
                (0.36, 0.01),
                (0.85, 0.5),
                (0.36, 0.99),
                (0.24, 0.87),
                (0.61, 0.5),
            ],
            Self::ChevronDown => &[
                (0.13, 0.24),
                (0.01, 0.36),
                (0.5, 0.85),
                (0.99, 0.36),
                (0.87, 0.24),
                (0.5, 0.61),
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

mod grid;
pub use grid::{DataGrid, GridAction, GridSort};

/// Common controls implemented as ordinary retained primitives.
pub trait WidgetExt<'v, A: 'v> {
    /// Project a borrowed slice without retaining its data or creating offscreen rows.
    fn list<T>(
        &self,
        items: &[T],
        visible: std::ops::Range<usize>,
        mut item: impl FnMut(usize, &T) -> Node,
    ) -> Stack<'_, 'v, A> {
        let ui = self.panel().ui;
        let mut list = self
            .column(
                visible
                    .take_while(|i| *i < items.len())
                    .map(|i| ui.list_item_at(item(i, &items[i]), None, i)),
            )
            .role(Role::List);
        list.d.props.collection = Some(meneau_kernel::CollectionInfo::SetSize(items.len()));
        list
    }
    /// Build a bounded list with source-owned stable keys and global item positions.
    fn virtual_list(
        &mut self,
        source: &impl crate::VirtualListSource<A>,
        first: usize,
        visible: usize,
        prefetch: usize,
    ) -> Node;
    /// A named, activatable row. The owner supplies the selected state.
    fn list_item(&self, label: impl Into<RichText>, selected: bool) -> Button<'_, 'v, A> {
        self.menu_item(label)
            .role(Role::ListItem)
            .selected(selected)
    }
    /// Flat, already expanded rows. The application owns order, expansion and selection.
    fn tree_view(
        &self,
        visible: std::ops::Range<usize>,
        row: impl FnMut(usize) -> Node,
    ) -> Stack<'_, 'v, A> {
        self.column(visible.map(row)).role(Role::Tree)
    }
    /// Indented tree row. Use None for a leaf.
    fn tree_item(
        &self,
        label: impl Into<RichText>,
        depth: u16,
        open: Option<bool>,
        selected: bool,
    ) -> Stack<'_, 'v, A> {
        let t = self.panel().ui.theme();
        let label = label.into();
        let name = label.as_str().into();
        let fg = if selected { t.on_selected } else { t.text };
        let icon = match open {
            Some(expanded) => self.icon(
                if expanded {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                },
                14,
                fg,
            ),
            None => self.panel().width(14).decorative(),
        };
        let mut row = self
            .row([
                icon.build(),
                self.text(label).color(fg).ellipsis().decorative().build(),
            ])
            .role(Role::TreeItem)
            .height(t.metrics.height)
            .align_center()
            .gap(6)
            .padding_x(6)
            .selected(selected)
            .ink(t.focus)
            .hover_bg(t.hover);
        row.d.style.padding.left = Space::length(6. + depth as f32 * 16.);
        row.d.props.name = Some(name);
        row.d.props.expanded = open;
        row.d.props.collection = Some(meneau_kernel::CollectionInfo::Depth(depth));
        if selected {
            row = row.background(t.selected);
        }
        row
    }
    /// Start a controlled, paged grid with sortable column headers.
    fn table<'a>(&self, headers: &'a [&'a str], count: usize) -> DataGrid<'_, 'v, 'a, A> {
        DataGrid::new(self.panel().ui, headers, count)
    }
    /// Read and project only the requested data rows. Keys follow stable application identity.
    fn data_grid(
        &self,
        columns: u16,
        visible: std::ops::Range<usize>,
        mut key: impl FnMut(usize) -> u64,
        mut cell: impl FnMut(usize, u16) -> Node,
    ) -> Stack<'_, 'v, A> {
        let columns = columns.max(1);
        self.column(visible.map(|r| {
            self.grid(
                columns,
                (0..columns).map(|c| self.row([cell(r, c)]).role(Role::Cell).build()),
            )
            .role(Role::Row)
            .key(key(r))
            .build()
        }))
        .role(Role::Grid)
    }
    /// Controlled square check mark.
    fn checkbox(&self, label: impl Into<RichText>, checked: bool) -> Stack<'_, 'v, A> {
        self.choice(label, Role::CheckBox, checked)
    }
    /// Controlled radio option. Group siblings with radio_group.
    fn radio(&self, label: impl Into<RichText>, checked: bool) -> Stack<'_, 'v, A> {
        self.choice(label, Role::RadioButton, checked)
    }
    /// Controlled switch with a moving thumb.
    fn switch(&self, label: impl Into<RichText>, checked: bool) -> Stack<'_, 'v, A> {
        self.choice(label, Role::Switch, checked)
    }
    #[doc(hidden)]
    fn choice(&self, label: impl Into<RichText>, role: Role, checked: bool) -> Stack<'_, 'v, A> {
        let t = self.panel().ui.theme();
        let m = t.metrics;
        let (bg, ink) = if checked {
            (t.accent, t.on_accent)
        } else {
            (t.border, t.muted)
        };
        let dot = |size: i32| {
            self.panel()
                .width(size)
                .height(size)
                .rounded(size)
                .background(ink)
                .decorative()
                .build()
        };
        let mark = match role {
            Role::Switch => {
                let knob = dot(14);
                let space = self.panel().grow().decorative().build();
                self.row(if checked {
                    [space, knob]
                } else {
                    [knob, space]
                })
                .padding(3)
                .width(36)
                .rounded(10)
            }
            Role::RadioButton => self
                .row(checked.then(|| dot(10)))
                .centered()
                .width(20)
                .rounded(10),
            _ => self
                .row(checked.then(|| self.icon(Icon::Check, 14, ink).build()))
                .centered()
                .width(20)
                .rounded(5),
        }
        .height(20)
        .background(bg)
        .decorative()
        .build();
        let label = label.into();
        let name = label.as_str().into();
        let mut row = self
            .row([mark, self.text(label).decorative().build()])
            .align_center()
            .gap(m.gap)
            .height(m.height)
            .padding_x(m.gap)
            .rounded(m.radius)
            .ink(t.focus)
            .hover_bg(t.hover)
            .pressed_bg(t.panel_active)
            .role(role)
            .selected(checked);
        row.d.props.name = Some(name);
        row
    }
    /// Mutually exclusive radio options.
    fn radio_group(&self, children: impl IntoIterator<Item = Node>) -> Stack<'_, 'v, A> {
        self.row(children).role(Role::RadioGroup)
    }
    /// A single tab. Bind its activation to a page change.
    fn tab(&self, label: impl Into<RichText>, current: bool) -> Button<'_, 'v, A> {
        self.button(label).ghost().role(Role::Tab).selected(current)
    }
    /// Horizontal page navigation.
    fn tabs(&self, children: impl IntoIterator<Item = Node>) -> Stack<'_, 'v, A> {
        self.row(children).role(Role::TabList).gap(4)
    }
    /// Trigger a controlled menu. Append the menu after its opener at the window root.
    fn menu_button(&self, label: impl Into<RichText>, open: bool) -> Button<'_, 'v, A> {
        let mut b = self.button(label).expanded(open).icon(Icon::ChevronDown);
        b.d.props.opens = Some(meneau_kernel::accesskit::HasPopup::Menu);
        b
    }
    /// Trigger a select-only combo box. Display the current application value.
    fn select(&self, value: impl Into<RichText>, open: bool) -> Button<'_, 'v, A> {
        let mut b = self.menu_button(value, open).role(Role::ComboBox);
        b.d.props.opens = Some(meneau_kernel::accesskit::HasPopup::Listbox);
        b
    }
    /// One choice in a controlled list box.
    fn option(&self, label: impl Into<RichText>, current: bool) -> Button<'_, 'v, A> {
        self.menu_item(label)
            .role(Role::ListBoxOption)
            .selected(current)
    }
    /// A list box with focus navigation independent of selection.
    fn list_box(&self, children: impl IntoIterator<Item = Node>) -> Stack<'_, 'v, A> {
        self.popover(children).role(Role::ListBox)
    }
    /// Menu command.
    fn menu_item(&self, label: impl Into<RichText>) -> Button<'_, 'v, A> {
        let mut b = self.button(label).ghost().role(Role::MenuItem).full_width();
        b.d.style.justify_content = taffy::JustifyContent::START;
        b
    }
    /// Center a popup in a full-size overlay without affecting sibling layout.
    /// Supply a dialog child to constrain interaction while this layer is visible.
    fn backdrop(&self, popup: Node) -> Stack<'_, 'v, A> {
        let mut layer = self
            .row([popup])
            .fill_parent()
            .centered()
            .background(Color::rgba(7, 21, 38, 120));
        layer.d.style.position = taffy::Position::Absolute;
        layer.d.style.inset.left = taffy::LengthPercentageAuto::length(0.);
        layer.d.style.inset.top = taffy::LengthPercentageAuto::length(0.);
        layer
    }
    /// A surface for a controlled popup, positioned by its parent.
    fn popover(&self, children: impl IntoIterator<Item = Node>) -> Stack<'_, 'v, A> {
        let s = self.column(children);
        let t = s.ui.theme();
        s.background(t.panel)
            .rounded(t.metrics.radius)
            .padding(t.metrics.inset)
            .gap(t.metrics.gap)
    }
    /// Menu popup with arrow-key navigation.
    fn menu(&self, children: impl IntoIterator<Item = Node>) -> Stack<'_, 'v, A> {
        self.popover(children).role(Role::Menu)
    }
    /// Modal surface. Unmount it to return focus to the opener.
    fn dialog(&self, name: &str, children: impl IntoIterator<Item = Node>) -> Stack<'_, 'v, A> {
        let mut s = self.popover(children).role(Role::Dialog).name(name);
        s.d.props.modal = true;
        s
    }
    /// Compact status label.
    fn badge(&self, label: impl Into<RichText>) -> Stack<'_, 'v, A> {
        let t = self.panel().ui.theme();
        self.row([self.text(label).color(t.on_selected).font_size(12).build()])
            .height(24)
            .padding_x(10)
            .align_center()
            .rounded(12)
            .background(t.selected)
    }
    /// Transient explanatory text.
    fn tooltip(&self, label: impl Into<RichText>) -> Stack<'_, 'v, A> {
        self.popover([self.text(label).build()]).role(Role::Tooltip)
    }
    /// Status message for an application-controlled lifetime.
    fn toast(&self, label: impl Into<RichText>) -> Stack<'_, 'v, A> {
        self.popover([self.text(label).build()]).role(Role::Status)
    }
    /// Non-interactive progress bar. Fractions outside the unit interval saturate.
    fn progress(&self, fraction: f32) -> Stack<'_, 'v, A> {
        let t = self.panel().ui.theme();
        let f = if fraction.is_nan() {
            0.
        } else {
            fraction.clamp(0., 1.)
        };
        let mut bar = self
            .panel()
            .full_height()
            .background(t.accent)
            .rounded(4)
            .decorative();
        bar.d.style.size.width = Dimension::percent(f);
        let mut s = self
            .row([bar.build()])
            .full_width()
            .height(8)
            .background(t.border)
            .rounded(4)
            .role(Role::ProgressIndicator);
        s.d.props.progress = Some(f);
        s
    }
    /// Start a button with an accessible label. Accepts the same values as [`Self::text`].
    fn button(&self, label: impl Into<RichText>) -> Button<'_, 'v, A>;
    /// A compact button whose accessible name is independent of its graphic.
    fn icon_button(&self, icon: Icon, name: &str) -> Button<'_, 'v, A> {
        let side = self.panel().ui.theme().metrics.height;
        self.button("")
            .name(name)
            .icon(icon)
            .width(side)
            .padding_x(0)
    }
    /// A single keyboard stop for a group of direct command buttons.
    fn toolbar(&self, name: &str, buttons: impl IntoIterator<Item = Node>) -> Stack<'_, 'v, A> {
        self.row(buttons)
            .name(name)
            .role(Role::Toolbar)
            .gap(4)
            .align_center()
    }
    /// A named link. Navigation is an explicit application action.
    fn link(&self, label: impl Into<RichText>) -> Button<'_, 'v, A> {
        self.button(label)
            .role(Role::Link)
            .ghost()
            .color(self.panel().ui.theme().accent)
    }
    /// Render Markdown paragraphs, lists, headings, quotes and code with inline styles.
    /// Links and image descriptions are displayed without navigation or network access.
    fn markdown(&self, source: &str) -> Stack<'_, 'v, A> {
        crate::markdown::project(self.panel().ui, source)
    }
    /// Start a label from borrowed or owned text, a number, format arguments or a `rich!` value.
    /// For a `String` use `ui.text(&title)` or `ui.text(title.as_str())`. An untyped
    /// `title.as_ref()` has several possible target types in a generic argument.
    /// When reusing a mutable reference, pass `title.as_str()` to reborrow it.
    fn text(&self, label: impl Into<RichText>) -> Text<'_, 'v, A>;
    /// Start an empty label and append styled ranges. For a plain prefix use text instead.
    fn rich_text(&self) -> Text<'_, 'v, A> {
        self.text("")
    }
    /// Use a shared decoded image at its natural size. Overridable with layout methods.
    fn image(
        &self,
        image: &meneau_kernel::core::ImageData,
        fit: meneau_kernel::core::ImageFit,
    ) -> Stack<'_, 'v, A> {
        let mut b = self.panel().width(image.width()).height(image.height());
        let mut fx = Decoration::default();
        fx.image = Some((image.clone(), fit));
        b.d.props.decoration = Some(fx.into());
        b
    }
    /// An empty styled container.
    fn panel(&self) -> Stack<'_, 'v, A> {
        self.row([])
    }
    /// Flexible gap that consumes leftover space.
    fn spacer(&self) -> Node {
        self.panel().grow().build()
    }
    /// A one-pixel horizontal rule in the current theme.
    fn divider(&self) -> Node;
    /// Grid of equally sized tracks.
    fn grid(&self, columns: u16, children: impl IntoIterator<Item = Node>) -> Stack<'_, 'v, A> {
        let mut grid = self.row(children);
        grid.d.style.display = taffy::Display::Grid;
        grid.d.style.grid_template_columns =
            taffy::style_helpers::evenly_sized_tracks(columns.max(1));
        grid
    }
    /// Place all children in the same grid cell.
    fn layers(&self, children: impl IntoIterator<Item = Node>) -> Stack<'_, 'v, A>;
    /// Decorative symbol drawn in the foreground.
    fn icon(&self, icon: Icon, size: impl Into<f64>, color: Color) -> Stack<'_, 'v, A>;
    /// Horizontal flex container.
    fn row(&self, children: impl IntoIterator<Item = Node>) -> Stack<'_, 'v, A>;
    /// Vertical flex container.
    fn column(&self, children: impl IntoIterator<Item = Node>) -> Stack<'_, 'v, A>;
    /// A controlled normalized range. Resolve drags with Kernel::slider_fraction.
    fn slider(&self, fraction: f32) -> Slider<'_, 'v, A>;
}
impl<'v, A> WidgetExt<'v, A> for ViewBuilder<'v, A> {
    fn divider(&self) -> Node {
        self.panel()
            .height(1)
            .background(self.theme().border)
            .build()
    }
    fn layers(&self, children: impl IntoIterator<Item = Node>) -> Stack<'_, 'v, A> {
        let cells = children.into_iter().map(|n| {
            let mut d = NodeDesc::new(WidgetKind::Container);
            d.style.grid_row.start = taffy::style_helpers::line(1);
            d.style.grid_column.start = taffy::style_helpers::line(1);
            self.node(d, [n])
        });
        self.grid(1, cells)
    }
    fn icon(&self, icon: Icon, size: impl Into<f64>, color: Color) -> Stack<'_, 'v, A> {
        let size = size.into().max(0.);
        let mut b = self.panel().width(size).height(size).decorative();
        b.d.props.ink = color;
        b.d.style.flex_shrink = 0.;
        if let Icon::Glyph(symbol, font) = icon {
            b.d.kind = WidgetKind::Text;
            let mut ty = Typography::default();
            ty.family = Some(font.into());
            ty.size = Some(size as f32);
            ty.line_height = ty.size;
            b.d.props.text = symbol.into();
            b.d.props.typography = Some(ty.into());
        } else {
            let mut fx = Decoration::default();
            fx.path = icon.vector();
            b.d.props.decoration = Some(fx.into());
        }
        b
    }
    fn virtual_list(
        &mut self,
        source: &impl crate::VirtualListSource<A>,
        first: usize,
        visible: usize,
        prefetch: usize,
    ) -> Node {
        let rows = crate::project_rows(source, self, first, visible, prefetch);
        let mut list = self.column(rows).role(Role::List);
        list.d.props.collection = Some(meneau_kernel::CollectionInfo::SetSize(source.row_count()));
        list.build()
    }
    fn button(&self, label: impl Into<RichText>) -> Button<'_, 'v, A> {
        let mut d = NodeDesc::new(WidgetKind::Button);
        d.style.align_items = taffy::AlignItems::CENTER;
        d.style.justify_content = taffy::JustifyContent::CENTER;
        let m = self.theme().metrics;
        d.props.radius = m.radius.into();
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
        .height(m.height)
        .padding_x(m.inset)
        .gap(m.gap)
        .font_size(m.body)
        .line_height(m.line)
    }
    fn text(&self, label: impl Into<RichText>) -> Text<'_, 'v, A> {
        let mut d = NodeDesc::new(WidgetKind::Text);
        d.props.ink = self.theme().text;
        Text {
            ui: self,
            d,
            value: label.into(),
            ty: Typography::default(),
        }
        .font_size(self.theme().metrics.body)
        .line_height(self.theme().metrics.line)
    }
    fn row(&self, children: impl IntoIterator<Item = Node>) -> Stack<'_, 'v, A> {
        Stack {
            ui: self,
            d: NodeDesc::new(WidgetKind::Container),
            children: children.into_iter().collect(),
        }
    }
    fn column(&self, children: impl IntoIterator<Item = Node>) -> Stack<'_, 'v, A> {
        let mut s = self.row(children);
        s.d.style.flex_direction = taffy::FlexDirection::Column;
        s
    }
    fn slider(&self, fraction: f32) -> Slider<'_, 'v, A> {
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
        Slider {
            ui: self,
            d,
            paint,
            step: 0.05,
        }
        .width(160)
        .height(24)
    }
}
macro_rules! layout {
    () => {
        /// Consume available main-axis space.
        pub fn grow(mut self) -> Self {
            self.d.style.flex_grow = 1.;
            self.d.style.min_size.width = taffy::LengthPercentageAuto::length(0.);
            self
        }
        /// Stretch to the available width.
        pub fn full_width(mut self) -> Self {
            self.d.style.size.width = Dimension::percent(1.);
            self
        }
        /// Stretch to the available height.
        pub fn full_height(mut self) -> Self {
            self.d.style.size.height = Dimension::percent(1.);
            self
        }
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
        /// Uniform content padding.
        pub fn padding(self, v: impl Into<f64>) -> Self {
            let v = v.into();
            self.padding_x(v).padding_y(v)
        }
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
        /// Request weight 700.
        pub fn bold(self) -> Self {
            self.weight(700)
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
    ui: &'u ViewBuilder<'v, A>,
    d: NodeDesc,
    children: Vec<Node>,
}
impl<A> Stack<'_, '_, A> {
    /// Override the default accessible role.
    pub fn role(mut self, role: Role) -> Self {
        self.d.props.role = Some(role);
        self
    }
    /// Bind a secondary action without replacing primary activation.
    pub fn on_context_menu(mut self, a: A) -> Self {
        self.d.props.context_action = Some(self.ui.bind(a));
        self
    }
    /// Report the expanded state of a disclosure.
    pub fn expanded(mut self, value: bool) -> Self {
        self.d.props.expanded = Some(value);
        self
    }

    layout!();
    spacing!();
    /// Center children along both axes.
    pub fn centered(self) -> Self {
        self.align_center().justify_center()
    }
    /// Fill both dimensions of a parent with a definite size.
    pub fn fill_parent(self) -> Self {
        self.full_width().full_height()
    }
    /// Use the theme's panel fill, corner radius, padding and gap.
    pub fn card(self) -> Self {
        let t = self.ui.theme();
        self.background(t.panel)
            .rounded(t.metrics.radius)
            .padding(t.metrics.inset)
            .gap(t.metrics.gap)
    }
    /// Center items across the direction of flow.
    pub fn center(mut self) -> Self {
        self.d.style.align_items = taffy::AlignItems::CENTER;
        self
    }
    /// Align children to the cross-axis center.
    pub fn align_center(self) -> Self {
        self.center()
    }
    /// Center children along the main axis.
    pub fn justify_center(mut self) -> Self {
        self.d.style.justify_content = taffy::JustifyContent::CENTER;
        self
    }
    /// Distribute unused space between children.
    pub fn space_between(mut self) -> Self {
        self.d.style.justify_content = taffy::JustifyContent::SPACE_BETWEEN;
        self
    }
    /// Wrap children when space runs out.
    pub fn wrap(mut self) -> Self {
        self.d.style.flex_wrap = taffy::FlexWrap::Wrap;
        self
    }
    /// Smooth changes to solid backgrounds with the theme motion duration.
    pub fn transition(mut self) -> Self {
        let fx = self.d.props.decoration.get_or_insert_with(Default::default);
        std::sync::Arc::make_mut(fx).transition_ms = self.ui.theme().metrics.motion_ms;
        self
    }
    /// Surface fill.
    pub fn background(mut self, c: Color) -> Self {
        self.d.props.fill = c;
        self
    }
    /// Fixed radius.
    pub fn rounded(mut self, r: impl Into<f64>) -> Self {
        self.d.props.radius = r.into().max(0.) as f32;
        self
    }
    /// Foreground and focus indicator.
    pub fn ink(mut self, c: Color) -> Self {
        self.d.props.ink = c;
        self
    }
    /// Accessible label.
    pub fn name(mut self, t: &str) -> Self {
        self.d.props.name = Some(t.into());
        self
    }
    /// Exclude a visual child from input and accessibility.
    pub fn decorative(mut self) -> Self {
        self.d.props.decorative = true;
        self
    }
    /// Clip overflowing children.
    pub fn clip(mut self) -> Self {
        self.d.kind = WidgetKind::Scroll;
        self
    }
    /// Editable viewport managed by application input state.
    pub fn editor(mut self) -> Self {
        self.d.kind = WidgetKind::Editor;
        self
    }
    /// Background on hover.
    pub fn hover_bg(mut self, c: Color) -> Self {
        self.d.props.hover = Some(c);
        self
    }
    /// Background during capture.
    pub fn pressed_bg(mut self, c: Color) -> Self {
        self.d.props.pressed = Some(c);
        self
    }
    /// Controlled state communicated to assistive technology.
    pub fn selected(mut self, v: bool) -> Self {
        self.d.props.selected = Some(v);
        self
    }
    /// Prevent activation of the entire subtree.
    pub fn disabled(mut self, value: bool) -> Self {
        self.d.props.disabled = value;
        self
    }
    /// Float a controlled surface within the current clip, flipping above if necessary.
    /// Append as the last child of the root and bind dismissal with `on_dismiss`.
    pub fn popup(mut self, anchor: meneau_kernel::PopupAnchor) -> Self {
        self.d.style.position = taffy::Position::Absolute;
        self.d.style.inset.top = taffy::LengthPercentageAuto::length(0.);
        self.d.style.inset.left = taffy::LengthPercentageAuto::length(0.);
        self.d.style.max_size.width = taffy::LengthPercentageAuto::percent(1.);
        self.d.props.modal = true;
        self.d.props.popup = Some(anchor);
        let mut fx = Decoration::default();
        fx.shadow = Some(BoxShadow::new(
            Color::rgba(8, 22, 46, 60),
            meneau_kernel::Point::new(0., 6.),
            18.,
            0.,
        ));
        self.d.props.decoration = Some(fx.into());
        self
    }
    /// Bind Escape on a modal after composition cancellation. The body remains inert.
    pub fn on_dismiss(mut self, action: A) -> Node {
        if self.d.props.modal {
            self.d.props.action = Some(self.ui.bind(action));
        }
        self.build()
    }
    /// Bind this composite as a single activation target.
    pub fn on_click(mut self, a: A) -> Node {
        if self.d.kind == WidgetKind::Container {
            self.d.kind = WidgetKind::Button;
        }
        self.d.props.action = Some(self.ui.bind(a));
        self.build()
    }
    /// Append the configured parent.
    pub fn build(self) -> Node {
        self.ui.node(self.d, self.children)
    }
}
/// One semantic label with optional syntax or search highlighting.
#[must_use]
pub struct Text<'u, 'v, A> {
    ui: &'u ViewBuilder<'v, A>,
    d: NodeDesc,
    ty: Typography,
    value: RichText,
}
impl<A> Text<'_, '_, A> {
    /// Hide duplicate text when the parent already supplies a label.
    pub fn decorative(mut self) -> Self {
        self.d.props.decorative = true;
        self
    }

    layout!();
    typography!();
    /// Highlight a local selection rectangle.
    pub fn highlight(mut self, r: Option<Rect>, c: Color) -> Self {
        self.d.props.highlight = r.map(|b| (b, c));
        self
    }
    /// Default foreground.
    pub fn color(mut self, c: Color) -> Self {
        self.d.props.ink = c;
        self
    }
    /// Truncate at grapheme boundaries after layout.
    pub fn ellipsis(mut self) -> Self {
        self.d.props.ellipsis = true;
        self.ty.wrap = false;
        self.d.style.min_size.width = taffy::LengthPercentageAuto::length(0.);
        self
    }
    /// Allow wrapping within the available width. The last of wrap and ellipsis wins.
    pub fn wrap(mut self) -> Self {
        self.d.props.ellipsis = false;
        self.ty.wrap = true;
        self.d.style.min_size.width = taffy::LengthPercentageAuto::length(0.);
        self
    }
    /// Append one UTF-8 range with a foreground override.
    pub fn span(self, t: impl std::fmt::Display, c: Color) -> Self {
        self.styled(t, SpanStyle::default().color(c))
    }
    /// Append an iterator of (value, color) or (value, style) pairs, e.g. syntax tokens.
    pub fn spans<V: std::fmt::Display, S: Into<SpanStyle>>(
        mut self,
        tokens: impl IntoIterator<Item = (V, S)>,
    ) -> Self {
        for (value, style) in tokens {
            self.value.push(value, style.into());
        }
        self
    }
    /// Append plain content using the base style.
    pub fn append(self, value: impl std::fmt::Display) -> Self {
        self.styled(value, SpanStyle::default())
    }
    /// Append content using the current accent.
    pub fn accent(self, value: impl std::fmt::Display) -> Self {
        self.styled(value, SpanStyle::default().accent())
    }
    /// Append secondary information using the muted foreground.
    pub fn muted(self, value: impl std::fmt::Display) -> Self {
        self.styled(value, SpanStyle::default().muted())
    }
    /// Append content with combined inline overrides.
    pub fn styled(mut self, value: impl std::fmt::Display, style: SpanStyle) -> Self {
        self.value.push(value, style);
        self
    }
    /// Use a muted foreground for the whole label.
    pub fn secondary(self) -> Self {
        let t = self.ui.theme();
        self.color(t.muted)
    }
    /// Main heading based on the active theme's body scale.
    pub fn h1(self) -> Self {
        self.preset(14, 18, 700)
    }
    /// Section heading based on the active theme's body scale.
    pub fn h2(self) -> Self {
        self.preset(7, 10, 700)
    }
    /// A title one step below the main heading.
    pub fn title(self) -> Self {
        self.h2()
    }
    /// Restore the theme's body size, line height and normal weight.
    pub fn body(self) -> Self {
        self.preset(0, 0, 400)
    }
    /// Smaller type for captions and metadata.
    pub fn caption(self) -> Self {
        self.preset(-2, -3, 400)
    }
    fn preset(self, size: i32, line: i32, weight: u16) -> Self {
        let m = self.ui.theme().metrics;
        self.font_size((i32::from(m.body) + size).max(1))
            .line_height((i32::from(m.line) + line).max(1))
            .weight(weight)
    }
    /// Append exactly one text node.
    pub fn build(mut self) -> Node {
        let theme = self.ui.theme();
        self.value
            .apply(&mut self.d.props, theme.accent, theme.muted);
        self.d.props.typography = Some(self.ty.into());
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
    ui: &'u ViewBuilder<'v, A>,
    d: NodeDesc,
    label: RichText,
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
    /// Override the accessible name without changing the visible label or glyph.
    pub fn name(mut self, name: &str) -> Self {
        self.d.props.name = Some(name.into());
        self
    }
    /// Override the default accessible role.
    pub fn role(mut self, role: Role) -> Self {
        self.d.props.role = Some(role);
        self
    }
    /// Bind a secondary action without replacing primary activation.
    pub fn on_context_menu(mut self, a: A) -> Self {
        self.d.props.context_action = Some(self.ui.bind(a));
        self
    }
    /// Report the expanded state of a disclosure.
    pub fn expanded(mut self, value: bool) -> Self {
        self.d.props.expanded = Some(value);
        self
    }

    layout!();
    spacing!();
    typography!();
    /// Leading decorative symbol.
    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = Some(i);
        self
    }
    /// Smooth solid fill changes using the implicit host clock.
    pub fn transition(mut self) -> Self {
        self.fx.transition_ms = self.ui.theme().metrics.motion_ms;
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
    /// Override the idle background, matching [`Stack::background`].
    pub fn background(mut self, c: Color) -> Self {
        self.fill = Some(c);
        self
    }
    /// Alias for [`Self::background`]. The most recent call wins.
    pub fn fill(self, c: Color) -> Self {
        self.background(c)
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
        if p.name.is_none() && !self.label.as_str().is_empty() {
            p.name = Some(self.label.as_str().into());
        }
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
        if self.label.as_str().is_empty() {
            return self.ui.node(self.d, children);
        }
        let mut d = NodeDesc::new(WidgetKind::Text);
        d.props.ink = color;
        self.label.apply(&mut d.props, t.accent, t.muted);
        // Preserve the disabled palette even on labels with explicit highlights.
        if p.disabled
            && let Some(spans) = &mut d.props.spans
        {
            for span in std::sync::Arc::make_mut(spans) {
                span.color = None;
                span.background = None;
            }
        }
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
    ui: &'u ViewBuilder<'v, A>,
    d: NodeDesc,
    paint: SliderPaint,
    step: f32,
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
    /// Disable pointer, keyboard and accessibility input.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.d.props.disabled = disabled;
        self
    }
    /// Set the normalized keyboard and accessibility step for on_value_change.
    /// The default is 0.05. Ignore non-finite and non-positive steps.
    pub fn step(mut self, step: f32) -> Self {
        if step.is_finite() && step > 0. {
            self.step = step.min(1.);
        }
        self
    }
    /// Deliver changes from pointer, keyboard and accessibility as application actions.
    /// The next projection must supply the value accepted by the application.
    pub fn on_value_change(mut self, map: fn(f32) -> A) -> Node {
        self.d.props.action = Some(self.ui.bind_fraction(map));
        self.d.props.slider_step = Some(self.step);
        self.build()
    }
    /// Bind the owning action. Read the drag fraction through the kernel.
    pub fn on_change(mut self, a: A) -> Node {
        self.d.props.action = Some(self.ui.bind(a));
        self.build()
    }
    /// Emit the range.
    pub fn build(mut self) -> Node {
        if self.d.props.disabled {
            self.paint.accent = self.ui.theme().muted;
            self.paint.track = self.ui.theme().panel_active;
        }
        self.d.props.slider = Some(self.paint);
        self.ui.node(self.d, [])
    }
}
