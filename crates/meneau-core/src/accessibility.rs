//! Semantic accessibility tree primitives.
//!
//! [`Accessibility`] carries optional semantic metadata that does not affect
//! layout or painting. [`A11yTree`] represents the backend-neutral semantic
//! tree that the UI runtime produces and a window adapter translates to a
//! platform accessibility API.
//!
//! Element ids are positional within one frame; adapters should also use
//! [`A11yNode::key`] when they need identities that survive reordering or
//! insertion.

use crate::{ElementId, ElementKey, Point, Rect, ScrollDirection, ScrollUnit};

/// The semantic role of an element in the accessibility tree.
///
/// This is a deliberately small, backend-neutral role set. It covers the
/// controls Meneau currently ships (focus, buttons, checkboxes, radio buttons,
/// switches, text inputs, lists, trees, menus, tabs, grids, scroll regions,
/// dialogs, and status messages) without exposing every platform-specific
/// role in the core API. Applications can use [`AccessibilityRole::Generic`]
/// for containers that should be structurally present but have no control
/// semantics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AccessibilityRole {
    /// No semantic meaning; the node is a container only.
    ///
    /// Unlabeled generic leaves are omitted from [`A11yTree`].
    #[default]
    Generic,
    /// The root window.
    Window,
    /// A semantic group of controls.
    Group,
    /// An activatable button.
    Button,
    /// A two-state checkbox.
    CheckBox,
    /// One option in a mutually exclusive radio group.
    RadioButton,
    /// A group of mutually exclusive radio buttons.
    ///
    /// The group is a container that owns the radios inside it. It carries
    /// the accessible name of the whole set, and a platform adapter
    /// announces the selected member within it.
    RadioGroup,
    /// A two-state on/off switch.
    Switch,
    /// A continuous or stepped value slider.
    Slider,
    /// A read-only progress indicator.
    ProgressIndicator,
    /// A text field with an attached option list.
    ComboBox,
    /// A numeric field with increment and decrement controls.
    SpinButton,
    /// An editable text control.
    TextInput,
    /// An editable text control that accepts multiple lines.
    MultilineTextInput,
    /// A list container.
    List,
    /// One row in a list.
    ListItem,
    /// A container of tabs.
    TabList,
    /// One tab in a [`AccessibilityRole::TabList`].
    Tab,
    /// The content panel controlled by a [`AccessibilityRole::Tab`].
    TabPanel,
    /// A scrollable viewport.
    ScrollView,
    /// A scrollbar or scroll thumb.
    ScrollBar,
    /// A draggable divider between two resizable regions.
    Splitter,
    /// A horizontal bar of top-level menus.
    MenuBar,
    /// A menu of commands.
    Menu,
    /// One command in a [`AccessibilityRole::Menu`].
    MenuItem,
    /// A hierarchical tree of items.
    Tree,
    /// One node in an [`AccessibilityRole::Tree`].
    TreeItem,
    /// A two-dimensional grid of cells.
    Grid,
    /// One row in a grid or table.
    Row,
    /// A column header in a grid or table.
    ColumnHeader,
    /// One cell in an [`AccessibilityRole::Grid`].
    GridCell,
    /// A transient hint describing another control.
    Tooltip,
    /// A modal dialog.
    Dialog,
    /// A toolbar containing a row of related controls.
    Toolbar,
    /// Static text or a status label.
    Label,
    /// A heading that introduces a section.
    Heading,
    /// An image with an authored alternative label.
    Image,
    /// A hyperlink or navigation target.
    Link,
    /// A polite status message, such as a toast or progress completion.
    Status,
    /// An assertive alert requiring attention.
    Alert,
}

/// Announcement urgency for a live region.
///
/// The framework does not watch for changes. Applications update the label,
/// value, or description of a node whose [`Accessibility::live`] is `Some(...)`
/// and publish an [`A11yTree`] update so the platform can announce it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AccessibilityLive {
    /// Explicitly disable announcements, including inheritance from an ancestor
    /// live region.
    Off,
    /// Announce when the assistive technology is idle.
    Polite,
    /// Interrupt ongoing speech.
    Assertive,
}

/// Current and maximum scroll offsets for an accessibility scroll container.
///
/// Values use the same coordinate space as the scrollable content, usually
/// physical pixels. A range whose maximum equals its minimum is not scrollable
/// and should not expose scroll actions.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct A11yScroll {
    /// Current horizontal offset.
    pub x: f32,
    /// Minimum horizontal offset.
    pub x_min: f32,
    /// Maximum horizontal offset.
    pub x_max: f32,
    /// Current vertical offset.
    pub y: f32,
    /// Minimum vertical offset.
    pub y_min: f32,
    /// Maximum vertical offset.
    pub y_max: f32,
}

impl A11yScroll {
    /// Creates scroll metadata for both axes.
    pub const fn new(x: f32, x_min: f32, x_max: f32, y: f32, y_min: f32, y_max: f32) -> Self {
        Self {
            x,
            x_min,
            x_max,
            y,
            y_min,
            y_max,
        }
    }

    /// Returns whether the horizontal axis has a non-zero range.
    pub const fn can_scroll_x(self) -> bool {
        self.x_max > self.x_min
    }

    /// Returns whether the vertical axis has a non-zero range.
    pub const fn can_scroll_y(self) -> bool {
        self.y_max > self.y_min
    }
}

/// The numeric range of a control's value.
///
/// A screen reader announces a bare "40" without context; the range turns it
/// into "40 of 0 to 100". The increment is the step the control moves by
/// when the platform asks it to increment or decrement.
#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use]
pub struct A11yValueRange {
    /// The lowest value the control accepts.
    pub min: f32,
    /// The highest value the control accepts.
    pub max: f32,
    /// The step between two values, when the control moves in steps.
    pub increment: Option<f32>,
}

impl A11yValueRange {
    /// Creates a continuous range between `min` and `max`.
    pub const fn new(min: f32, max: f32) -> Self {
        Self {
            min,
            max,
            increment: None,
        }
    }

    /// Creates a stepped range between `min` and `max`.
    pub const fn stepped(min: f32, max: f32, increment: f32) -> Self {
        Self {
            min,
            max,
            increment: Some(increment),
        }
    }
}

/// Optional accessibility metadata for a UI node.
///
/// Metadata is independent of visual and layout style. The default has
/// [`AccessibilityRole::Generic`], no label, and no state flags.
#[derive(Clone, Debug, Default, PartialEq)]
#[must_use]
#[non_exhaustive]
pub struct Accessibility {
    /// Semantic role.
    pub role: AccessibilityRole,
    /// Short accessible name, such as a button label.
    pub label: Option<String>,
    /// Current value for controls such as text inputs.
    ///
    /// This is distinct from the name: a search field can be labelled
    /// "Search" while its value is the typed query.
    pub value: Option<String>,
    /// Optional explicit numeric value separate from display [`Self::value`].
    ///
    /// Range controls such as progress bars or sliders can format `"50%"` in
    /// [`Self::value`] while publishing `Some(0.5)` or `Some(50.0)` here so
    /// assistive technology receives both the human label and exact number.
    pub numeric_value: Option<f64>,
    /// The numeric range of the control's value.
    ///
    /// `None` means the control has no numeric range, such as a text field.
    /// A slider or a spin button publishes the range it accepts so a screen
    /// reader can say "40 of 0 to 100" instead of "40".
    pub value_range: Option<A11yValueRange>,
    /// Longer help text or description.
    pub description: Option<String>,
    /// Whether the control is disabled.
    pub disabled: bool,
    /// Whether the item is selected, for lists and tabs.
    pub selected: bool,
    /// Whether a checkbox is checked, or `None` for controls that have no
    /// checked state.
    pub checked: Option<bool>,
    /// Whether a tree item is expanded or collapsed.
    ///
    /// `None` means the control has no expandable state, such as a leaf.
    pub expanded: Option<bool>,
    /// Scroll offset range for a scrollable container.
    pub scroll: Option<A11yScroll>,
    /// Announcement urgency for changes to this node's content.
    ///
    /// `None` inherits an ancestor's live region. `Some(Off)` explicitly opts
    /// out, while `Some(Polite)` and `Some(Assertive)` create a live region.
    pub live: Option<AccessibilityLive>,
    /// Whether this subtree is hidden from assistive technology.
    ///
    /// Use this for decorative layers. A hidden subtree leaves the
    /// accessibility tree and the keyboard focus tree: a control that
    /// assistive technology cannot announce must not be reachable with the
    /// keyboard either, or the two trees would point at different elements.
    ///
    /// Pointer hit testing is not affected, so a hidden layer still takes
    /// clicks where it looks. For a modal background that must also be
    /// non-interactive, use a modal scope in the UI runtime, which
    /// removes the subtree from hit testing, focus, and accessibility
    /// together.
    pub hidden: bool,
    /// Whether this node (typically a [`AccessibilityRole::Dialog`]) is modal
    /// and blocks interaction with underlying content.
    ///
    /// Defaults to `false` so non-modal dialogs, floating tool palettes, and
    /// popovers are not misreported as modal by assistive technology.
    pub modal: bool,
}

impl Accessibility {
    /// Creates metadata with `role` and no label or state flags.
    pub const fn new(role: AccessibilityRole) -> Self {
        Self {
            role,
            label: None,
            value: None,
            numeric_value: None,
            value_range: None,
            description: None,
            disabled: false,
            selected: false,
            checked: None,
            expanded: None,
            scroll: None,
            live: None,
            hidden: false,
            modal: false,
        }
    }

    /// Sets the accessible name.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Sets the current control value.
    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }

    /// Sets an explicit numeric value independent of display text.
    pub const fn numeric_value(mut self, value: f64) -> Self {
        self.numeric_value = Some(value);
        self
    }

    /// Sets the numeric range of the control's value.
    pub const fn value_range(mut self, range: A11yValueRange) -> Self {
        self.value_range = Some(range);
        self
    }

    /// Sets the longer description.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Marks the control disabled.
    pub const fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Marks the item selected.
    pub const fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Marks a checkbox checked or unchecked.
    pub const fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    /// Marks a tree item expanded or collapsed.
    pub const fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = Some(expanded);
        self
    }

    /// Sets the live-region announcement urgency.
    ///
    /// Use [`AccessibilityLive::Off`] to opt out of an inherited live region.
    pub const fn live(mut self, live: AccessibilityLive) -> Self {
        self.live = Some(live);
        self
    }

    /// Sets the scroll offset range.
    pub const fn scroll(mut self, scroll: A11yScroll) -> Self {
        self.scroll = Some(scroll);
        self
    }

    /// Hides this subtree from assistive technology.
    pub const fn hidden(mut self, hidden: bool) -> Self {
        self.hidden = hidden;
        self
    }

    /// Marks whether this node is modal (for example, a modal dialog).
    pub const fn modal(mut self, modal: bool) -> Self {
        self.modal = modal;
        self
    }
}

/// A request produced by an accessibility client.
#[derive(Clone, Debug, PartialEq)]
pub struct A11yAction {
    /// The element that received the request.
    pub target: ElementId,
    /// The requested operation.
    pub kind: A11yActionKind,
}

/// The subset of accessibility actions Meneau currently routes.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum A11yActionKind {
    /// Activate the target, equivalent to a primary click.
    Click,
    /// Move keyboard focus to the target without activating it.
    Focus,
    /// Increase the target's numeric value by one application-defined step.
    Increment,
    /// Decrease the target's numeric value by one application-defined step.
    Decrement,
    /// Scroll the target by one item or page in `direction`.
    Scroll {
        /// Direction to reveal content.
        direction: ScrollDirection,
        /// Distance to scroll.
        unit: ScrollUnit,
    },
    /// Set the target's scroll offset.
    ///
    /// The position uses the target node's content coordinate space.
    SetScrollOffset {
        /// Requested offset.
        position: Point,
    },
    /// Expand an expandable control such as a tree item, disclosure, or combo box.
    Expand,
    /// Collapse an expandable control such as a tree item, disclosure, or combo box.
    Collapse,
    /// Replace editable text.
    SetValue(String),
    /// Set a range control's numeric value directly (for example, a slider or spin button).
    SetNumericValue {
        /// Requested numeric value.
        value: f64,
    },
}

/// One node in an [`A11yTree`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct A11yNode {
    /// Positional id from the layout that produced this node.
    pub id: ElementId,
    /// Optional stable key supplied by the application.
    pub key: Option<ElementKey>,
    /// Semantic role.
    pub role: AccessibilityRole,
    /// Accessible name.
    pub label: Option<String>,
    /// Current control value, such as text input contents.
    pub value: Option<String>,
    /// Optional explicit numeric value separate from display [`Self::value`].
    pub numeric_value: Option<f64>,
    /// The numeric range of the control's value, when it has one.
    pub value_range: Option<A11yValueRange>,
    /// Longer description.
    pub description: Option<String>,
    /// Border-box rectangle in physical window pixels.
    pub rect: Rect,
    /// Whether keyboard focus can reach this element.
    pub focusable: bool,
    /// Activation and text replacement supported by this node.
    pub clickable: bool,
    /// Whether a text SetValue request can be accepted.
    pub editable: bool,
    /// Whether this element currently owns focus.
    pub focused: bool,
    /// Whether the control is disabled.
    pub disabled: bool,
    /// Whether the item is selected.
    pub selected: bool,
    /// Whether a checkbox is checked, or `None` when not applicable.
    pub checked: Option<bool>,
    /// Whether a tree item is expanded, or `None` when not expandable.
    pub expanded: Option<bool>,
    /// Scroll offset range, when this node is scrollable.
    pub scroll: Option<A11yScroll>,
    /// Announcement urgency for changes to this node's content.
    ///
    /// `None` inherits an ancestor's live region.
    pub live: Option<AccessibilityLive>,
    /// Whether this node is modal (blocks interaction with underlying content).
    pub modal: bool,
    /// Semantic children in tree order.
    pub children: Vec<Self>,
}

impl A11yNode {
    /// Creates an accessibility node with default state flags and no children.
    #[must_use]
    pub fn new(id: ElementId, role: AccessibilityRole, rect: Rect) -> Self {
        Self {
            id,
            key: None,
            role,
            label: None,
            value: None,
            numeric_value: None,
            value_range: None,
            description: None,
            rect,
            focusable: false,
            clickable: false,
            editable: false,
            focused: false,
            disabled: false,
            selected: false,
            checked: None,
            expanded: None,
            scroll: None,
            live: None,
            modal: false,
            children: Vec::new(),
        }
    }

    /// Finds a descendant by positional id.
    pub fn find(&self, id: ElementId) -> Option<&Self> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter().find_map(|child| child.find(id))
    }

    /// Finds the first descendant with `key` in pre-order.
    pub fn find_key(&self, key: ElementKey) -> Option<&Self> {
        if self.key == Some(key) {
            return Some(self);
        }
        self.children.iter().find_map(|child| child.find_key(key))
    }

    /// Iterates over this subtree in pre-order.
    pub fn iter(&self) -> impl Iterator<Item = &Self> {
        let mut stack = vec![self];
        std::iter::from_fn(move || {
            let node = stack.pop()?;
            stack.extend(node.children.iter().rev());
            Some(node)
        })
    }
}

/// A semantic tree ready for a platform accessibility adapter.
#[derive(Clone, Debug, PartialEq)]
pub struct A11yTree {
    /// Root node. This is never a spacer or hidden node.
    pub root: A11yNode,
    /// Element that should receive accessibility focus.
    ///
    /// The focused node id for the current frame.
    /// tree, otherwise the root.
    pub focus: ElementId,
}

/// An incremental update for a platform accessibility adapter.
///
/// AccessKit (`TreeUpdate`) and the platform adapters accept partial node
/// updates: unchanged nodes are omitted, while changed nodes carry their full
/// serialized state and child id list. This type keeps that decision in core so
/// the window layer does not have to compare trees itself.
///
/// Structural changes (insertion, removal, or a changed root id) conservatively
/// produce a [`Self::is_full`] update. Value, state, bounds, focus, and
/// same-position reordering changes produce an incremental update; positional
/// ids remain the node identity, so reordered content is published as changed
/// nodes at those ids. [`A11yNode::focused`] is not part of an AccessKit node,
/// so focus changes are communicated solely by [`Self::focus`] and still
/// produce an update when no node changed.
#[derive(Clone, Debug, PartialEq)]
pub struct A11yTreeUpdate<'a> {
    nodes: Vec<&'a A11yNode>,
    focus: ElementId,
    root: ElementId,
    full: bool,
}

impl<'a> A11yTreeUpdate<'a> {
    /// Creates a full update containing every node in `tree`.
    pub fn full(tree: &'a A11yTree) -> Self {
        Self {
            nodes: tree.iter().collect(),
            focus: tree.focus,
            root: tree.root.id,
            full: true,
        }
    }

    /// Returns changed nodes, or every node for a full update.
    ///
    /// Nodes are in pre-order. For incremental updates, only changed nodes are
    /// present; unchanged descendants are not included merely because an
    /// ancestor changed.
    pub fn nodes(&self) -> &[&'a A11yNode] {
        &self.nodes
    }

    /// Returns the element that should receive accessibility focus.
    ///
    /// This value is always present, including updates whose `nodes` slice is
    /// empty.
    pub const fn focus(&self) -> ElementId {
        self.focus
    }

    /// Returns the root element id.
    pub const fn root(&self) -> ElementId {
        self.root
    }

    /// Returns `true` when this update carries a complete tree and tree info.
    pub const fn is_full(&self) -> bool {
        self.full
    }
}

impl A11yTree {
    /// Compares this tree with the previously published tree.
    ///
    /// Returns `None` when neither the serialized node state nor focus changed.
    /// A topology change (node insertion/removal or a changed root id) returns
    /// a full update because AccessKit requires parent child lists and removed
    /// subtree rules to be applied atomically; treating topology changes
    /// conservatively avoids publishing an invalid partial tree.
    ///
    /// `previous` must be a tree built from the preceding frame of the same
    /// view. Comparing unrelated trees is allowed but will normally produce a
    /// full update.
    pub fn diff<'a>(&'a self, previous: &Self) -> Option<A11yTreeUpdate<'a>> {
        if self.root.id != previous.root.id || !same_topology(&self.root, &previous.root) {
            return Some(A11yTreeUpdate::full(self));
        }

        let nodes = std::iter::zip(self.iter(), previous.iter())
            .filter_map(|(current, old)| platform_changed(current, old).then_some(current))
            .collect::<Vec<_>>();
        if nodes.is_empty() && self.focus == previous.focus {
            return None;
        }
        Some(A11yTreeUpdate {
            nodes,
            focus: self.focus,
            root: self.root.id,
            full: false,
        })
    }
}

fn same_topology(current: &A11yNode, previous: &A11yNode) -> bool {
    current.id == previous.id
        && current.children.len() == previous.children.len()
        && std::iter::zip(&current.children, &previous.children)
            .all(|(current, previous)| same_topology(current, previous))
}

fn platform_changed(current: &A11yNode, previous: &A11yNode) -> bool {
    current.role != previous.role
        || current.key != previous.key
        || current.label != previous.label
        || current.value != previous.value
        || current.numeric_value != previous.numeric_value
        || current.value_range != previous.value_range
        || current.description != previous.description
        || current.rect != previous.rect
        || current.clickable != previous.clickable
        || current.editable != previous.editable
        || current.focusable != previous.focusable
        || current.disabled != previous.disabled
        || current.selected != previous.selected
        || current.checked != previous.checked
        || current.expanded != previous.expanded
        || current.scroll != previous.scroll
        || current.live != previous.live
        || current.modal != previous.modal
}

impl A11yTree {
    /// Finds a node by positional id.
    pub fn find(&self, id: ElementId) -> Option<&A11yNode> {
        self.root.find(id)
    }

    /// Finds the first node with `key` in pre-order.
    pub fn find_key(&self, key: ElementKey) -> Option<&A11yNode> {
        self.root.find_key(key)
    }

    /// Iterates over all nodes in pre-order.
    pub fn iter(&self) -> impl Iterator<Item = &A11yNode> {
        self.root.iter()
    }
}
