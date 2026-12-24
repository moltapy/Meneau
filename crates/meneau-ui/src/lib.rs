//! Platform-independent reactive views, controls and input routing.
//!
//! Use [`View`] to describe structure and [`runtime::Ui::action`] for mutations.
//! The same runtime drives desktop windows and headless sessions.
//! The application owns its action type and decides what an action means.
//! For example, a pane shell might bind `Escape` globally to quit but bind it
//! to "close modal" inside a `modal` context.
//!
//! ```
//! use meneau_core::{InputKey, Modifiers};
//! use meneau_ui::{KeyChord, KeyContextStack, Keymap};
//!
//! #[derive(Clone, Copy, Debug, PartialEq, Eq)]
//! enum Action {
//!     Quit,
//!     CloseModal,
//! }
//!
//! let mut keymap = Keymap::new();
//! keymap
//!     .bind(InputKey::Escape, Action::Quit)
//!     .bind_in("modal", InputKey::Escape, Action::CloseModal);
//!
//! let mut contexts = KeyContextStack::from_iter(["shell"]);
//! assert_eq!(
//!     keymap.resolve(&contexts, InputKey::Escape),
//!     Some(&Action::Quit)
//! );
//!
//! contexts.push("modal");
//! assert_eq!(
//!     keymap.resolve(&contexts, InputKey::Escape),
//!     Some(&Action::CloseModal)
//! );
//!
//! let save = KeyChord::new(InputKey::Character('s'), Modifiers::CONTROL);
//! assert_eq!(save.to_string(), "Ctrl+S");
//! ```

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub mod channel;
mod input;
mod motion;
pub mod runtime;

pub use channel::{Receiver, Recv, SendError, Sender, TryRecvError};
pub use input::command::{
    Command, CommandId, CommandOutcome, CommandRegistry, CommandRegistryError,
};
pub use input::command_router::{CommandRoute, CommandRouter};
pub use input::keymap::{
    Binding, KeyChord, KeyChordParseError, KeyConditions, KeyContextStack, KeySequence,
    KeySequenceResult, KeySequenceState, Keymap, KeymapConflict, KeymapConflictKind, WhenExpr,
    WhenExprParseError,
};
pub use input::keymap_config::{KeymapConfigError, KeymapSerializeError};
pub use motion::animation::{
    Animatable, Animation, AnimationDirection, AnimationRepeat, Easing, FrameClock, FrameTime,
    MotionPreference,
};
pub use motion::spec::{AnimationSpec, SpringConfig, Transition, TransitionProperty};
pub use motion::spring::Spring;

pub use runtime::{
    AnimationId, AnyView, AppContext, BoundDataGrid, BoundMenuBar, BoundToolbar, BoundTree,
    CommandItem, CommandPalette, CommandPaletteEntry, CommandPaletteEvent, CommandPaletteHost,
    CommandPaletteModel, CommandPaletteState, DataGrid, DataGridColumn, DataGridEvent,
    DataGridModel, DataGridRow, DataGridSort, Dialog, Dock, Entity, FillRule, Icon, IconElement,
    Inspector, InspectorRow, LineCap, LineJoin, LocalFileDropEvent, Markdown, Menu, MenuBar,
    MenuBarEvent, MenuBarItem, MenuBarModel, Node, Path, PathBuilder, PathError, Popover, Progress,
    Radio, RadioGroup, RadioGroupEvent, RadioGroupModel, RadioOption, RichText, ScrollAxis,
    ScrollBarMetrics, ScrollChange, ScrollView, Select, SelectChange, SelectOption, Slider,
    SliderEvent, SliderModel, SortDirection, SpinBox, SpinBoxEvent, SpinBoxModel, SplitResize,
    Splitter, StrokeStyle, Switch, TabBar, Task, TaskError, TaskScope, Toast, ToastKind, Toolbar,
    ToolbarEvent, ToolbarItem, ToolbarModel, Tooltip, Transaction, Tree, TreeEvent, TreeItem,
    TreeModel, Ui, View, button, checkbox, command_palette, data_grid, dialog, dock, icon,
    inspector, list_row, markdown, menu, menu_bar, modal, popover, progress,
    progress_indeterminate, radio, radio_group, rich_text, scroll_view, select, slider, spin_box,
    splitter, switch, tab, tab_bar, toast, toolbar, tooltip, tree,
};
#[cfg(feature = "editing")]
pub use runtime::{
    BoundControlledTextArea, ControlledTextArea, DocumentKey, EditIntent, EditOutcome,
    EditRejection, EditRequest, EditTicket, PendingEdit, ProjectionError, ProjectionSpec, TextArea,
    TextAreaHit, TextAreaHover, TextField, TextSnapshot, ViewKey,
};

/// Common imports for reactive views and keyboard bindings.
pub mod prelude {
    pub use crate::runtime::{
        AnimationId, FillRule, Icon, IconElement, IntoNode, LineCap, LineJoin, LocalFileDropEvent,
        Memo, PathBuilder, PathError, ScrollChange, SelectChange, Signal, SplitResize, StrokeStyle,
        UiAction, WindowContext, button, canvas, checkbox, command_palette, data_grid, dialog, div,
        dock, icon, inspector, layout_anchor, list_row, markdown, menu, menu_bar, modal,
        observe_bounds, popover, progress, progress_indeterminate, radio, radio_group, rich_text,
        scroll_view, select, slider, spin_box, splitter, surface, switch, tab, tab_bar, text,
        toast, toolbar, tooltip, tree,
    };
    pub use crate::{
        Animatable, Animation, AnimationDirection, AnimationRepeat, AnimationSpec, AnyView,
        AppContext, Binding, Command, CommandId, CommandItem, CommandPalette, CommandPaletteEntry,
        CommandPaletteEvent, CommandPaletteHost, CommandPaletteModel, CommandPaletteState,
        CommandRegistry, CommandRouter, DataGrid, DataGridColumn, DataGridEvent, DataGridModel,
        DataGridRow, DataGridSort, Dialog, Dock, Easing, Entity, FrameClock, FrameTime, Inspector,
        InspectorRow, KeyChord, KeyConditions, KeyContextStack, KeySequence, KeySequenceState,
        Keymap, Markdown, Menu, MenuBar, MenuBarEvent, MenuBarItem, MenuBarModel, MotionPreference,
        Node, Popover, Progress, Radio, RadioGroup, RadioGroupEvent, RadioGroupModel, RadioOption,
        RichText, ScrollAxis, ScrollBarMetrics, ScrollView, Select, SelectOption, Slider,
        SliderEvent, SliderModel, SortDirection, SpinBox, SpinBoxEvent, SpinBoxModel, Splitter,
        Spring, SpringConfig, Switch, TabBar, Task, TaskError, TaskScope, Toast, ToastKind,
        Toolbar, ToolbarEvent, ToolbarItem, ToolbarModel, Tooltip, Transaction, Transition,
        TransitionProperty, Tree, TreeEvent, TreeItem, TreeModel, Ui, View,
    };
    #[cfg(feature = "editing")]
    pub use crate::{
        ControlledTextArea, DocumentKey, EditIntent, EditOutcome, EditRejection, EditRequest,
        EditTicket, PendingEdit, ProjectionError, ProjectionSpec, TextArea, TextAreaHit,
        TextAreaHover, TextField, TextSnapshot, ViewKey,
    };
}
