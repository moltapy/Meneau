//! Core geometry, layout, and scene primitives for Meneau.
//!
//! This crate contains no windowing, GPU, or text-shaping code. It provides
//! retained CSS Flexbox/Grid layout via [`LayoutEngine`], backend-agnostic
//! display lists via [`Scene`], [`CommittedScene`], and [`ScenePatch`],
//! semantic accessibility trees via [`A11yTree`], input/clipboard types, and
//! damage/frame diagnostics.
//!
//! # Example
//!
//! ```
//! use meneau_core::{Color, Rect, Scene, SceneCommand};
//!
//! let mut scene = Scene::new();
//! scene.push(SceneCommand::FillRect {
//!     rect: Rect::new(0.0, 0.0, 320.0, 32.0),
//!     color: Color::rgb(30, 30, 30),
//!     radius: [0.0; 2],
//! });
//! scene.push(SceneCommand::FillRect {
//!     rect: Rect::new(0.0, 40.0, 320.0, 32.0),
//!     color: Color::rgb(60, 60, 60),
//!     radius: [0.0; 2],
//! });
//! assert_eq!(scene.len(), 2);
//! ```
#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod accessibility;
mod appearance;
mod clipboard;
pub mod desktop;
pub use desktop::{
    CapabilityStatus, ClipboardFormat, DesktopDialogRequest, DesktopDialogResponse, DesktopError,
    DialogOutcome, DialogRequestId, FileDialogRequest, FileFilter, MessageChoice, MessageChoices,
    MessageDialogRequest, MessageLevel, Pick, RevealOutcome, TrayLeaseId,
};
mod color;
mod cursor;
mod damage;
mod element;
mod frame_report;
pub use frame_report::{
    FallbackReason, FrameReport, FrameWorkScope, SceneCopyScope, SceneCopyStats, ViewportTiming,
};
mod geometry;
mod image;
mod input;
mod layout;
mod measure;
mod popup;
mod scene;
mod style;
mod text;
mod units;

pub use accessibility::{
    A11yAction, A11yActionKind, A11yNode, A11yScroll, A11yTree, A11yTreeUpdate, A11yValueRange,
    Accessibility, AccessibilityLive, AccessibilityRole,
};
pub use appearance::{SystemColorScheme, TextDirection};
pub use clipboard::{Clipboard, ClipboardContent, ClipboardFormats, MemoryClipboard};
pub use color::{Color, linear_to_srgb, srgb_to_linear};
pub use cursor::CursorIcon;
pub use damage::Damage;
pub use element::{Element, ElementKey, ElementKind};
pub use geometry::{Edges, Insets, Point, Rect, Size};
pub use image::{ImageData, ImageError, ImageFit};
pub use input::{
    ClickCount, ClickTracker, FileDropEvent, InputBatchId, InputEvent, InputKey, KeyState,
    Modifiers, PointerButton, PointerCapture, PointerContact, PointerEvent, PointerId, PointerTilt,
    ScrollDelta, ScrollDirection, ScrollUnit, format_shortcut, platform_shortcut,
};
pub use layout::{
    ElementId, LayoutEngine, LayoutNode, LayoutStats, LayoutTree, intrinsic_size, layout,
};
pub use measure::{AvailableSpace, Measure, MeasureInput};
pub use popup::{PopupAlign, PopupGeometry, PopupPlacement, PopupSide, PopupSpec, place_popup};
pub use scene::{
    CommittedScene, GradientId, ImageId, PaintEdit, PaintSlotId, PaintValue, PathId, Scene,
    SceneCommand, ScenePatch, ScenePatchError, TextId,
};
pub use style::{
    AlignContent, AlignItems, AlignSelf, BlendMode, BoxShadow, ConicGradient, FlexWrap, Gradient,
    GradientStop, GridAutoFlow, GridLine, GridPlacement, GridTrack, JustifyContent, JustifyItems,
    Length, LinearGradient, Position, QuarterTurn, RadialGradient, Style, TransformOrigin,
};
pub use text::{
    LayoutGeometry, LayoutHandle, SceneTextRun, TextAttributes, TextDecoration, TextStyleSpan,
};
pub use units::{
    Corners, DesktopPoint, DevicePixels, DevicePoint, DeviceRect, LogicalPoint, Pixels, PixelsExt,
    ScaledPixels, WindowInput, px,
};

/// Commonly used Meneau core primitives.
pub mod prelude {
    pub use crate::{
        A11yAction, A11yActionKind, A11yNode, A11yScroll, A11yTree, A11yTreeUpdate, A11yValueRange,
        Accessibility, AccessibilityLive, AccessibilityRole, AlignContent, AlignItems, AlignSelf,
        AvailableSpace, BlendMode, BoxShadow, ClickCount, ClickTracker, Clipboard,
        ClipboardContent, ClipboardFormats, Color, ConicGradient, Corners, CursorIcon, Damage,
        DesktopDialogRequest, DesktopDialogResponse, DesktopError, DesktopPoint, DevicePixels,
        DevicePoint, DeviceRect, DialogOutcome, DialogRequestId, Edges, Element, ElementId,
        ElementKey, ElementKind, FileDialogRequest, FileDropEvent, FileFilter, FlexWrap, Gradient,
        GradientId, GradientStop, GridAutoFlow, GridLine, GridPlacement, GridTrack, ImageData,
        ImageError, ImageFit, ImageId, InputBatchId, InputEvent, InputKey, Insets, JustifyContent,
        JustifyItems, KeyState, LayoutEngine, LayoutHandle, LayoutNode, LayoutStats, LayoutTree,
        Length, LinearGradient, LogicalPoint, Measure, MeasureInput, MemoryClipboard,
        MessageChoice, MessageChoices, MessageDialogRequest, MessageLevel, Modifiers, Pick, Pixels,
        PixelsExt, Point, PointerButton, PointerCapture, PointerContact, PointerEvent, PointerId,
        PointerTilt, PopupAlign, PopupGeometry, PopupPlacement, PopupSide, PopupSpec, Position,
        QuarterTurn, RadialGradient, Rect, ScaledPixels, Scene, SceneCommand, SceneTextRun,
        ScrollDelta, ScrollDirection, ScrollUnit, Size, Style, SystemColorScheme, TextAttributes,
        TextDecoration, TextDirection, TextId, TextStyleSpan, TransformOrigin, WindowInput,
        format_shortcut, intrinsic_size, layout, place_popup, platform_shortcut, px,
    };
}

pub mod identity;
pub use ::color as palette_color;
pub use {kurbo, peniko, ui_events};
