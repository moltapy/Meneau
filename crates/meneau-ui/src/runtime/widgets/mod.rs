//! Reactive UI widgets built on top of [`crate::runtime`].

pub(super) mod command_palette;
pub(super) mod data_grid;
pub(super) mod dialog;
pub(super) mod dock;
pub(super) mod inspector;
pub(super) mod markdown;
pub(super) mod menu;
pub(super) mod menu_bar;
pub(super) mod modal;
pub(super) mod popover;
pub(super) mod progress;
pub(super) mod radio;
pub(super) mod rich_text;
pub(super) mod scroll_view;
pub(super) mod select;
pub(super) mod selection;
pub(super) mod slider;
pub(super) mod spin_box;
pub(super) mod splitter;
pub(super) mod switch;
pub(super) mod tab_bar;
#[cfg(feature = "editing")]
pub(super) mod text_area;
#[cfg(feature = "editing")]
pub(super) mod text_field;
pub(super) mod toast;
pub(super) mod toolbar;
pub(super) mod tooltip;
pub(super) mod tree;
pub(super) mod virtual_list;

pub use command_palette::{
    CommandItem, CommandPalette, CommandPaletteEntry, CommandPaletteEvent, CommandPaletteHost,
    CommandPaletteLayoutState, CommandPaletteModel, CommandPaletteState, command_palette,
};
pub use data_grid::{
    BoundDataGrid, DataGrid, DataGridColumn, DataGridEvent, DataGridLayoutState, DataGridModel,
    DataGridRow, DataGridSort, SortDirection, data_grid,
};
pub use dialog::{Dialog, DialogLayoutState, dialog};
pub use dock::{Dock, DockEvent, DockLayoutState, DockModel, DockNode, DockPaneId, dock};
pub use inspector::{Inspector, InspectorLayoutState, InspectorRow, inspector};
pub use markdown::{
    InlineToken, Markdown, MarkdownBlock, MarkdownLayoutState, TableAlignment, markdown,
    parse_inline_tokens, parse_markdown_blocks,
};
pub use menu::{
    Menu, MenuEvent, MenuItemSpec, MenuLayoutState, MenuModel, MenuPrepaintState, menu,
};
pub use menu_bar::{
    BoundMenuBar, MenuBar, MenuBarEvent, MenuBarItem, MenuBarLayoutState, MenuBarModel, menu_bar,
};
pub use modal::{Modal, ModalLayoutState, modal};
pub use popover::{Popover, PopoverLayoutState, PopoverPrepaintState, popover};
pub use progress::{Progress, ProgressLayoutState, progress, progress_indeterminate};
pub use radio::{
    Radio, RadioGroup, RadioGroupEvent, RadioGroupLayoutState, RadioGroupModel, RadioLayoutState,
    RadioOption, radio, radio_group,
};
pub use rich_text::{RichSpan, RichText, RichTextLayoutState, rich_text};
pub use scroll_view::{
    ScrollAxis, ScrollBarMetrics, ScrollChange, ScrollView, ScrollViewLayoutState, ScrollViewModel,
    ScrollViewPrepaintState, scroll_view,
};
pub use select::{
    Select, SelectChange, SelectEvent, SelectLayoutState, SelectModel, SelectOption, select,
};
pub use selection::{TextSelectionModel, TextSelectionPoint};
pub use slider::{Slider, SliderEvent, SliderLayoutState, SliderModel, slider};
pub use spin_box::{SpinBox, SpinBoxEvent, SpinBoxLayoutState, SpinBoxModel, spin_box};
pub use splitter::{
    SplitDirection, SplitResize, Splitter, SplitterModel, SplitterPrepaintState, splitter,
};
pub use switch::{Switch, SwitchLayoutState, switch};
pub use tab_bar::{TabBar, TabBarEvent, TabBarLayoutState, TabBarModel, TabSpec, tab_bar};
#[cfg(feature = "editing")]
pub use text_area::{
    BoundControlledTextArea, ControlledTextArea, DocumentKey, EditIntent, EditOutcome,
    EditRejection, EditRequest, EditTicket, PendingEdit, PreeditState, ProjectionError,
    ProjectionSpec, TextArea, TextAreaDiagnostic, TextAreaEvent, TextAreaHit, TextAreaHover,
    TextAreaLayoutState, TextAreaModel, TextAreaPrepaintState, TextSnapshot, ViewKey, text_area,
};
#[cfg(feature = "editing")]
pub use text_field::{
    TextField, TextFieldEvent, TextFieldLayoutState, TextFieldModel, TextFieldPrepaintState,
    text_field,
};
pub use toast::{Toast, ToastKind, ToastLayoutState, toast};
pub use toolbar::{
    BoundToolbar, Toolbar, ToolbarEvent, ToolbarItem, ToolbarLayoutState, ToolbarModel, toolbar,
};
pub use tooltip::{Tooltip, TooltipLayoutState, TooltipPrepaintState, tooltip};
pub use tree::{BoundTree, Tree, TreeEvent, TreeItem, TreeLayoutState, TreeModel, tree};
pub use virtual_list::VariableHeightVirtualList;
