//! A small, composable reactive UI layer for Rust.
//!
//! Import [`prelude`] for read-only [`View`] trees, [`UiAction`] updates,
//! runtime controls, layout, scene commands, theming and localization.
//! Use [`canvas`] for drawing, [`observe_bounds`] for geometry and
//! [`Surface`] for stateful custom graphics with input.
//!
//! Low-level scene construction also works without a desktop window.
//!
//! ```
//! use meneau::prelude::*;
//!
//! let mut scene = Scene::new();
//! scene.push(SceneCommand::FillRect {
//!     rect: Rect::new(0.0, 0.0, 320.0, 24.0),
//!     color: Color::BLACK,
//!     radius: [0.0; 2],
//! });
//! assert_eq!(scene.len(), 1);
//! ```
#![forbid(unsafe_code)]
#![warn(missing_docs)]

#[cfg(feature = "automation")]
pub mod automation;
#[cfg(any(feature = "window", feature = "ui-testing", feature = "automation"))]
#[path = "host/close.rs"]
mod close;
mod config;
#[cfg(any(feature = "ui-testing", feature = "automation"))]
pub mod testing;
#[cfg(any(feature = "ui-testing", feature = "automation"))]
mod verification;
#[cfg(any(feature = "window", feature = "ui-testing", feature = "automation"))]
pub use close::{AppHandle, CloseDecision, CloseIntent, CloseRequest, CloseTicket, WindowId};
/// Opt-in declarative asset reload.
#[cfg(feature = "asset-reload")]
pub mod assets;
#[cfg(any(feature = "window", feature = "ui-testing", feature = "automation"))]
#[path = "host/frame_pipeline.rs"]
mod frame_pipeline;
#[cfg(any(feature = "window", feature = "ui-testing", feature = "automation"))]
mod session;

/// Core geometry, units, layout, and display list primitives.
pub use meneau_core as core;
/// Localization catalogs, locales, and a subset of CLDR integer cardinal rules.
pub use meneau_i18n as i18n;
/// GPU and software scene rendering.
#[cfg(any(feature = "render", feature = "software"))]
pub use meneau_render as render;
#[cfg(any(feature = "software", feature = "render"))]
pub use meneau_render::RepaintReason;
/// Text shaping, wrapping, and glyph rasterization.
pub use meneau_text as text;
/// Semantic theme tokens, palettes, and WCAG contrast utilities.
pub use meneau_theme as theme;
/// Application UI layer, widgets, keymaps, and reactive runtime.
pub use meneau_ui as ui;
/// Hybrid reactive UI runtime combining arena-owned [`Entity`] views with
/// fine-grained [`Signal`](runtime::Signal) bindings.
pub use meneau_ui::runtime;
/// Desktop windowing, input translation, and unified `Application` host.
#[cfg(feature = "window")]
pub use meneau_window as window;
pub use runtime::{
    ActionError, AnchorPosition, AnimationId, BoundDataGrid, BoundMenuBar, BoundToolbar, BoundTree,
    BoundsSnapshot, CancellationToken, CanvasInfo, Clock, CommandItem, CommandPalette,
    CommandPaletteEntry, CommandPaletteEvent, CommandPaletteHost, CommandPaletteModel,
    CommandPaletteState, DataGrid, DataGridColumn, DataGridEvent, DataGridModel, DataGridRow,
    DataGridSort, Delivery, Dialog, Dock, Entity, FillRule, HitRegion, Icon, IconElement,
    Inspector, InspectorRow, IntoNode, LineCap, LineJoin, LocalFileDropEvent, Markdown, Menu,
    MenuBar, MenuBarEvent, MenuBarItem, MenuBarModel, Node, Painter, Path, PathBuilder, PathError,
    Popover, PostError, PostStatus, Progress, Radio, RadioGroup, RadioGroupEvent, RadioGroupModel,
    RadioOption, RichText, ScrollAxis, ScrollBarMetrics, ScrollChange, ScrollView, Select,
    SelectChange, SelectOption, Slider, SliderEvent, SliderModel, SortDirection, SpinBox,
    SpinBoxEvent, SpinBoxModel, SplitResize, Splitter, StrokeStyle, Surface, SurfaceContext,
    SurfaceError, SurfaceEvent, SurfaceNode, Switch, SystemClock, TabBar, Task, TaskError,
    TaskScope, Toast, ToastKind, Toolbar, ToolbarEvent, ToolbarItem, ToolbarModel, Tooltip,
    Transaction, Tree, TreeEvent, TreeItem, TreeModel, Ui, UiAction, View, ViewScope, VirtualClock,
    WakeKey, WakeStats, WeakEntity, WindowScope, canvas, command_palette, data_grid, dialog, icon,
    inspector, layout_anchor, menu_bar, observe_bounds, progress, progress_indeterminate, radio,
    radio_group, slider, spin_box, surface, switch, toast, toolbar, tree,
};
#[cfg(feature = "ui-editing")]
pub use runtime::{
    BoundControlledTextArea, ControlledTextArea, DocumentKey, EditIntent, EditOutcome,
    EditRejection, EditRequest, EditTicket, PendingEdit, ProjectionError, ProjectionSpec, TextArea,
    TextAreaEvent, TextAreaHit, TextAreaHover, TextField, TextSnapshot, ViewKey,
};

pub use crate::config::{Config, ConfigError};
pub use meneau_config::{
    ConfigError as TextConfigError, DEFAULT_CODE_FONT_SIZE, DEFAULT_CODE_LINE_HEIGHT,
    DEFAULT_FONT_SIZE, DEFAULT_LINE_HEIGHT, DEFAULT_TAB_WIDTH, FontFamily, TextConfig,
    app_data_dir, app_logs_dir,
};
pub use meneau_core::desktop::{
    CapabilityStatus, ClipboardFormat, DesktopDialogRequest, DesktopDialogResponse, DesktopError,
    DialogOutcome, DialogRequestId, FileDialogRequest, FileFilter, MessageChoice, MessageChoices,
    MessageDialogRequest, MessageLevel, Pick, RevealOutcome, TrayLeaseId,
};
pub use meneau_core::{
    AvailableSpace, BlendMode, BoxShadow, ClickCount, ClickTracker, Color, ConicGradient,
    CursorIcon, Damage, DesktopPoint, DevicePoint, DeviceRect, Edges, ElementId, ElementKey,
    FileDropEvent, Gradient, GradientId, GradientStop, ImageData, ImageError, ImageFit, ImageId,
    InputBatchId, InputEvent, InputKey, KeyState, LayoutEngine, LayoutHandle, LayoutNode,
    LayoutStats, LayoutTree, LinearGradient, LogicalPoint, Measure, MeasureInput, Modifiers, Point,
    PointerButton, PointerCapture, PointerContact, PointerEvent, PointerId, PointerTilt,
    QuarterTurn, RadialGradient, Rect, Scene, SceneCommand, ScrollDelta, ScrollDirection,
    ScrollUnit, Size, Style, SystemColorScheme, TextDecoration, TransformOrigin, WindowInput,
    format_shortcut, platform_shortcut,
};
pub use meneau_core::{Clipboard, MemoryClipboard};
pub use meneau_core::{
    CommittedScene, FallbackReason, FrameReport, PaintEdit, PaintSlotId, PaintValue,
    SceneCopyScope, SceneCopyStats, ScenePatch, ScenePatchError,
};
pub use meneau_i18n::{
    Catalog, Locale, LocaleError, Localizer, LocalizerError, PluralCategory, PluralRule,
};
pub use meneau_text::{
    Affinity, CosmicTextEngine, FontId, FontWeight, GlyphContent, GlyphImage, GlyphRasterizer, Hit,
    LineKey, LineMeasure, ShapedGlyph, ShapedLine, TextEngine, TextError, TextStyle, VisualLine,
    VisualLineCache, VisualLineCacheStats, VisualLineInput, VisualRowRef, VisualWindow, WrapEngine,
    WrappedHit, WrappedLine, WrappedRow,
};
pub use meneau_theme::{
    ColorVision, Theme, ThemeContrast, ThemeMode, ThemePreference, ThemeToken, ThemeTokenParseError,
};
#[cfg(feature = "theme-config")]
pub use meneau_theme::{ThemeConfig, ThemeConfigError, ThemePatch};
pub use meneau_ui::{
    Animatable, Animation, AnimationDirection, AnimationRepeat, AnimationSpec, Binding, Command,
    CommandId, CommandOutcome, CommandRegistry, CommandRegistryError, CommandRoute, CommandRouter,
    Easing, FrameClock, FrameTime, KeyChord, KeyChordParseError, KeyConditions, KeyContextStack,
    KeySequence, KeySequenceResult, KeySequenceState, Keymap, KeymapConfigError, KeymapConflict,
    KeymapConflictKind, KeymapSerializeError, MotionPreference, Receiver, Recv, SendError, Spring,
    SpringConfig, Transition, TransitionProperty, TryRecvError, WhenExpr, WhenExprParseError,
    channel,
};
#[cfg(feature = "devtools")]
pub use runtime::devtools::{
    ChangeSetSummary, InspectorFrame, InspectorHistory, InvalidationTrace, SceneCommandSummary,
};
#[cfg(feature = "window")]
mod host;
#[cfg(all(feature = "window", feature = "devtools"))]
pub use host::LiveInspector;
#[cfg(feature = "window")]
pub use host::{
    Application, DeviceRecoveryEvent, FrameObservation, TraySpec, UpdateContext,
    WindowGeometryEvent, WindowHost, WindowSpec, WindowUpdate,
};
#[cfg(feature = "window")]
pub use meneau_window::{
    DeviceGeneration, PresentationOutcome, SystemClipboard, SystemTray, TitlebarMetrics,
    TrayConfig, TrayError, TrayEvent, TrayMenuEntry, desktop_open, dialog,
};

/// Commonly used Meneau types and functions.
///
/// Shared names resolve to the reactive runtime. Low-level handles remain
/// available under [`crate::core`].
///
/// ```compile_fail
/// use meneau::prelude::App;
/// ```
/// ```compile_fail
/// use meneau::prelude::Executor;
/// ```
/// ```compile_fail
/// use meneau::prelude::TestApp;
/// ```
/// ```
/// use meneau::prelude::*;
/// struct Hello;
/// impl View for Hello {
///     fn view(&self, _: &Ui<Self>) -> Node {
///         text("Hello").into_node()
///     }
/// }
/// ```
pub mod prelude {
    #[cfg(feature = "window")]
    pub use crate::{
        AppHandle, Application, CloseDecision, CloseIntent, CloseRequest, CloseTicket,
        DeviceGeneration, DeviceRecoveryEvent, FrameObservation, TitlebarMetrics, TrayError,
        TraySpec, UpdateContext, WindowGeometryEvent, WindowHost, WindowId, WindowSpec,
    };
    pub use crate::{Config, ConfigError};
    pub use meneau_config::{
        DEFAULT_CODE_FONT_SIZE, DEFAULT_CODE_LINE_HEIGHT, DEFAULT_FONT_SIZE, DEFAULT_LINE_HEIGHT,
        DEFAULT_TAB_WIDTH, FontFamily, MAX_TEXT_SIZE, TextConfig, app_data_dir, app_logs_dir,
    };
    pub use meneau_core::{
        A11yAction, A11yActionKind, A11yNode, A11yScroll, A11yTree, A11yTreeUpdate, A11yValueRange,
        Accessibility, AccessibilityLive, AccessibilityRole, AlignContent, AlignItems, AlignSelf,
        AvailableSpace, BlendMode, BoxShadow, ClickCount, ClickTracker, Clipboard,
        ClipboardContent, ClipboardFormats, Color, ConicGradient, Corners, CursorIcon, Damage,
        DesktopDialogRequest, DesktopDialogResponse, DesktopError, DesktopPoint, DevicePixels,
        DevicePoint, DeviceRect, DialogOutcome, DialogRequestId, Edges, ElementId, ElementKey,
        FallbackReason, FileDialogRequest, FileDropEvent, FileFilter, FlexWrap, FrameReport,
        Gradient, GradientId, GradientStop, GridAutoFlow, GridLine, GridPlacement, GridTrack,
        ImageData, ImageError, ImageFit, ImageId, InputBatchId, InputEvent, InputKey, Insets,
        JustifyContent, JustifyItems, KeyState, LayoutEngine, LayoutHandle, LayoutNode,
        LayoutStats, LayoutTree, Length, LinearGradient, LogicalPoint, Measure, MeasureInput,
        MemoryClipboard, MessageChoice, MessageChoices, MessageDialogRequest, MessageLevel,
        Modifiers, PaintSlotId, Pick, Pixels, PixelsExt, Point, PointerButton, PointerCapture,
        PointerContact, PointerEvent, PointerId, PointerTilt, PopupAlign, PopupGeometry,
        PopupPlacement, PopupSide, PopupSpec, Position, QuarterTurn, RadialGradient, Rect,
        ScaledPixels, Scene, SceneCommand, SceneTextRun, ScrollDelta, ScrollDirection, ScrollUnit,
        Size, Style, SystemColorScheme, TextDecoration, TextDirection, TextId, TextStyleSpan,
        TransformOrigin, WindowInput, format_shortcut, place_popup, platform_shortcut, px,
    };
    pub use meneau_i18n::{
        Catalog, Locale, LocaleError, Localizer, LocalizerError, PluralCategory, PluralRule,
    };
    pub use meneau_text::{
        Affinity, CosmicTextEngine, FontId, FontWeight, GlyphContent, GlyphImage, GlyphRasterizer,
        Hit, LineKey, LineMeasure, ShapedGlyph, ShapedLine, TextEngine, TextError, TextStyle,
        VisualLine, VisualLineCache, VisualLineCacheStats, VisualLineInput, VisualRowRef,
        VisualWindow, WrapEngine, WrappedHit, WrappedLine, WrappedRow,
    };
    #[cfg(feature = "ui-editing")]
    pub use meneau_text::{
        Composition, DEFAULT_UNDO_LIMIT, LineChange, TextChange, TextEdit, TextSelection,
    };
    pub use meneau_theme::{
        ColorVision, ContrastRequirement, ContrastViolation, Theme, ThemeContrast, ThemeMode,
        ThemePreference, ThemeToken,
    };
    #[cfg(feature = "theme-config")]
    pub use meneau_theme::{ThemeConfig, ThemePatch};
    pub use meneau_ui::runtime::{
        ActionError, AnchorPosition, AnimationId, AnyView, AppContext, AppId, AppWakeHandle,
        BoundsSnapshot, CancellationToken, CanvasInfo, CaptureEndReason, ClickEvent, Clock,
        CommandItem, CommandPalette, CommandPaletteEntry, CommandPaletteEvent, CommandPaletteHost,
        CommandPaletteModel, CommandPaletteState, DataGrid, DataGridColumn, DataGridEvent,
        DataGridModel, DataGridRow, DataGridSort, Delivery, Dialog, Div, Dock, DockEvent,
        DockModel, DockNode, DockPaneId, Entity, EntityContext, EventControl, EventEmitter,
        EventPhase, FillRule, FocusId, HitRegion, Icon, IconElement, ImeUpdate, InlineToken,
        Inspector, InspectorRow, InteractKey, IntoNode, KeyAction, KeyDownEvent, KeyUpEvent,
        LineCap, LineJoin, LocalFileDropEvent, Markdown, MarkdownBlock, Memo, Menu, MenuBar,
        MenuBarEvent, MenuBarItem, MenuBarModel, MenuEvent, MenuItemSpec, MenuModel, Modal,
        MouseDownEvent, MouseMoveEvent, MouseUpEvent, Node, Painter, PathBuilder, PathError,
        PointerCaptureLease, Popover, PostError, PostStatus, Progress, Radio, RadioGroup,
        RadioGroupEvent, RadioGroupModel, RadioOption, Reactive, ReadSignal, RichSpan, RichText,
        ScrollAxis, ScrollBarMetrics, ScrollChange, ScrollEvent, ScrollView, ScrollViewModel,
        Select, SelectChange, SelectEvent, SelectModel, SelectOption, SharedString, Signal,
        SizingPolicy, Slider, SliderEvent, SliderModel, SortDirection, SpinBox, SpinBoxEvent,
        SpinBoxModel, SplitDirection, SplitResize, Splitter, SplitterModel, StrokeStyle,
        Subscription, Surface, SurfaceContext, SurfaceError, SurfaceEvent, SurfaceNode, Switch,
        SystemClock, TabBar, TabBarEvent, TabBarModel, TabSpec, Task, TaskError, TaskScope,
        TextElement, TextInputClient, TextInputEvent, TextMeasurer, TextSelectionModel,
        TextSelectionPoint, Toast, ToastKind, Toolbar, ToolbarEvent, ToolbarItem, ToolbarModel,
        Tooltip, Transaction, Tree, TreeEvent, TreeItem, TreeModel, Ui, UiAction,
        VariableHeightVirtualList, View, ViewScope, VirtualClock, WakeKey, WakeStats, WeakEntity,
        WeakSignal, WindowContext, WindowScope, button, canvas, checkbox, command_palette,
        data_grid, dialog, div, dock, icon, inspector, layout_anchor, list_row, markdown, menu,
        menu_bar, modal, observe_bounds, popover, progress, progress_indeterminate, radio,
        radio_group, rich_text, scroll_view, select, slider, spin_box, splitter, surface, switch,
        tab, tab_bar, text, toast, toolbar, tooltip, tree,
    };
    #[cfg(feature = "ui-editing")]
    pub use meneau_ui::runtime::{
        ControlledTextArea, DocumentKey, EditIntent, EditOutcome, EditRejection, EditRequest,
        EditTicket, PendingEdit, PreeditState, ProjectionError, ProjectionSpec, TextArea,
        TextAreaDiagnostic, TextAreaEvent, TextAreaHit, TextAreaHover, TextAreaModel, TextField,
        TextFieldEvent, TextFieldModel, TextSnapshot, ViewKey, text_area, text_field,
    };
    pub use meneau_ui::{
        Animatable, Animation, AnimationDirection, AnimationRepeat, AnimationSpec, Easing,
        FrameClock, FrameTime, KeyChord, KeyConditions, KeyContextStack, KeySequence,
        KeySequenceResult, KeySequenceState, Keymap, KeymapConflict, KeymapConflictKind,
        MotionPreference, Spring, SpringConfig, Transition, TransitionProperty, WhenExpr,
        WhenExprParseError,
    };
}

/// The version of this crate.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Detects the preferred message locale, using POSIX variables in headless builds.
pub fn system_locale() -> Option<meneau_i18n::Locale> {
    #[cfg(feature = "window")]
    {
        Locale::parse(&meneau_window::system_locale_tag()?).ok()
    }
    #[cfg(not(feature = "window"))]
    {
        Locale::from_environment()
    }
}

#[cfg(test)]
mod system_locale_tests {
    use super::*;

    #[test]
    fn native_and_posix_tags_round_trip() {
        for (tag, expected) in [
            ("en-US", "en-US"),
            ("zh-Hant_TW", "zh-Hant-TW"),
            ("ja_JP.UTF-8", "ja-JP"),
        ] {
            assert_eq!(
                Locale::parse(tag).map(|l| l.to_string()).as_deref(),
                Ok(expected)
            );
        }
        #[cfg(feature = "window")]
        assert_eq!(
            system_locale().map(|l| l.to_string()),
            meneau_window::system_locale_tag()
        );
        #[cfg(not(feature = "window"))]
        assert_eq!(system_locale(), Locale::from_environment());
    }
}
