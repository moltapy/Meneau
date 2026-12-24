//! Hybrid reactive UI runtime: arena-owned [`Entity<T>`] views and
//! fine-grained [`Signal<T>`] / [`Memo<T>`] property bindings.
//!
//! This module implements Meneau's two-tier reactive foundation:
//!
//! - **Strong-ref [`Entity<T>`] & lease-based [`AppContext`]**: structural
//!   views, domain models, event emitters, and global state (such as
//!   [`Theme`](meneau_theme::Theme)), supporting cross-entity reads/updates
//!   without `RefCell` panics and automatic reclamation on drop. Reclamation is
//!   reference-counted, so it only happens when the last strong handle is gone:
//!   ownership edges point one way (a parent owns `Entity` children) and
//!   back-edges are [`WeakEntity`], otherwise the cycle and everything hanging
//!   off it leaks.
//! - **Fine-grained [`Signal<T>`], [`Memo<T>`], and [`Reactive<T>`]**:
//!   behavior-free leaf reactive values backed by the same [`AppContext`]
//!   arena with `PartialEq` short-circuiting and direct element-property
//!   binding. Direct background, border color and opacity slots can skip
//!   [`View::view`]. Text content and dimensions rebuild layout.
//! - **Extensible three-phase [`UiElement`] trait**:
//!   `request_layout` → `prepaint` → `paint` with [`AnyElement`] and
//!   composable child [`View`] / [`AnyView`] subtrees.
//! - **Interactive [`Div`] & [`TextElement`]**: hit-tested capture/bubble
//!   pointer dispatch, focus-chain `key_context` collection, typed [`KeyAction`]
//!   dispatch, and first-class in-scene text that measures itself and renders
//!   directly into [`Scene`](meneau_core::Scene).

/// Immutable accessibility tree for a single committed frame.
#[cfg(any(feature = "diagnostics", feature = "semantic-driver"))]
pub type SemanticSnapshot = std::sync::Arc<meneau_core::A11yTree>;
#[cfg(feature = "semantic-driver")]
pub mod automation;
#[cfg(any(feature = "diagnostics", feature = "semantic-driver"))]
pub mod diagnostics;
#[cfg(feature = "semantic-driver")]
pub use automation::*;

mod change_set;
mod dependency;
#[cfg(feature = "devtools")]
pub mod devtools;
#[doc(hidden)]
pub use change_set::FrameToken;
#[doc(hidden)]
pub use element::FrameOutput;

mod anchor;
mod animation;
mod bounds;
mod canvas;
mod desktop;
mod element;
mod executor;
mod icon;
mod metrics;
mod painter;
mod path;
mod store;
mod surface;
mod transaction;
mod view;
mod widgets;

use executor::ForegroundExecutor;

pub use anchor::{AnchorPosition, layout_anchor};
pub use animation::AnimationId;
pub use bounds::{BoundsSnapshot, observe_bounds};
pub use canvas::{CanvasInfo, canvas};
#[doc(hidden)]
pub use desktop::DesktopWindowCommand;
pub use element::{
    AnyElement, AnyView, CaptureEndReason, ClickEvent, Div, DivLayoutState, DivPrepaintState,
    EventControl, EventPhase, FocusId, ImeUpdate, InteractKey, IntoUiElement, KeyAction,
    KeyDownEvent, KeyUpEvent, LocalFileDropEvent, MonospaceEstimateMeasurer, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PointerCaptureLease, ScrollEvent, SizingPolicy, TextElement,
    TextInputClient, TextInputEvent, TextMeasurer, UiElement, WindowContext, button, checkbox, div,
    list_row, tab, text,
};
pub use executor::{
    AppWakeHandle, CancellationToken, Clock, Delivery, PostError, PostStatus, SystemClock, Task,
    TaskError, TaskScope, ViewScope, VirtualClock, WakeKey, WakeStats, WindowScope,
};
pub use icon::{Icon, IconElement, icon};
pub use painter::Painter;
pub use path::{FillRule, LineCap, LineJoin, Path, PathBuilder, PathError, StrokeStyle};
pub use store::{
    AppContext, AppId, Entity, EntityContext, EventEmitter, Memo, Reactive, ReadSignal,
    SharedString, Signal, SlotId, Subscription, WeakEntity, WeakSignal,
};
pub use surface::{
    HitRegion, Surface, SurfaceContext, SurfaceError, SurfaceEvent, SurfaceNode, surface,
};
pub use transaction::{ActionError, Transaction, UiAction};
pub use view::{IntoNode, Node, Ui, View};
#[cfg(feature = "editing")]
pub use widgets::{
    BoundControlledTextArea, ControlledTextArea, DocumentKey, EditIntent, EditOutcome,
    EditRejection, EditRequest, EditTicket, PendingEdit, PreeditState, ProjectionError,
    ProjectionSpec, TextArea, TextAreaDiagnostic, TextAreaEvent, TextAreaHit, TextAreaHover,
    TextAreaLayoutState, TextAreaModel, TextAreaPrepaintState, TextField, TextFieldEvent,
    TextFieldLayoutState, TextFieldModel, TextFieldPrepaintState, TextSnapshot, ViewKey, text_area,
    text_field,
};
pub use widgets::{
    BoundDataGrid, BoundMenuBar, BoundToolbar, BoundTree, CommandItem, CommandPalette,
    CommandPaletteEntry, CommandPaletteEvent, CommandPaletteHost, CommandPaletteLayoutState,
    CommandPaletteModel, CommandPaletteState, DataGrid, DataGridColumn, DataGridEvent,
    DataGridLayoutState, DataGridModel, DataGridRow, DataGridSort, Dialog, DialogLayoutState, Dock,
    DockEvent, DockLayoutState, DockModel, DockNode, DockPaneId, InlineToken, Inspector,
    InspectorLayoutState, InspectorRow, Markdown, MarkdownBlock, MarkdownLayoutState, Menu,
    MenuBar, MenuBarEvent, MenuBarItem, MenuBarLayoutState, MenuBarModel, MenuEvent, MenuItemSpec,
    MenuLayoutState, MenuModel, MenuPrepaintState, Modal, ModalLayoutState, Popover,
    PopoverLayoutState, PopoverPrepaintState, Progress, ProgressLayoutState, Radio, RadioGroup,
    RadioGroupEvent, RadioGroupLayoutState, RadioGroupModel, RadioLayoutState, RadioOption,
    RichSpan, RichText, RichTextLayoutState, ScrollAxis, ScrollBarMetrics, ScrollChange,
    ScrollView, ScrollViewLayoutState, ScrollViewModel, ScrollViewPrepaintState, Select,
    SelectChange, SelectEvent, SelectLayoutState, SelectModel, SelectOption, Slider, SliderEvent,
    SliderLayoutState, SliderModel, SortDirection, SpinBox, SpinBoxEvent, SpinBoxLayoutState,
    SpinBoxModel, SplitDirection, SplitResize, Splitter, SplitterModel, SplitterPrepaintState,
    Switch, SwitchLayoutState, TabBar, TabBarEvent, TabBarLayoutState, TabBarModel, TabSpec,
    TableAlignment, TextSelectionModel, TextSelectionPoint, Toast, ToastKind, ToastLayoutState,
    Toolbar, ToolbarEvent, ToolbarItem, ToolbarLayoutState, ToolbarModel, Tooltip,
    TooltipLayoutState, TooltipPrepaintState, Tree, TreeEvent, TreeItem, TreeLayoutState,
    TreeModel, VariableHeightVirtualList, command_palette, data_grid, dialog, dock, inspector,
    markdown, menu, menu_bar, modal, parse_inline_tokens, parse_markdown_blocks, popover, progress,
    progress_indeterminate, radio, radio_group, rich_text, scroll_view, select, slider, spin_box,
    splitter, switch, tab_bar, toast, toolbar, tooltip, tree,
};
