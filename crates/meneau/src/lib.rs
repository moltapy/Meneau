//! Application assembly for the retained UI kernel.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub use meneau_config as config;
pub use meneau_core as core;
#[cfg(feature = "devtools")]
pub use meneau_devtools as devtools;
pub use meneau_editor as editor;
pub use meneau_i18n as i18n;
pub use meneau_kernel as kernel;
#[cfg(any(feature = "render", feature = "software"))]
pub use meneau_render as render;
#[cfg(feature = "ui-testing")]
pub use meneau_test as test;
pub use meneau_text as text;
pub use meneau_theme as theme;
pub use meneau_view as view;
pub use meneau_widgets as widgets;
#[cfg(feature = "window")]
pub use meneau_window as window;

pub use meneau_core::{Point, Rect, Size};
/// Explicit retained UI, geometry and native window imports.
pub mod prelude {
    pub use meneau_core::{Point, Rect, Size};
    pub use meneau_kernel::{DataVersion, Kernel, RegionId, WindowKey};
    pub use meneau_view::{
        AppProjection, Command, CommandQueue, CommandQueueExt, Node, Region, ViewBuilder,
    };
    pub use meneau_widgets::{Icon, RichText, SpanStyle, WidgetExt, rich};
    #[cfg(feature = "window")]
    pub use meneau_window::{SurfaceHost, WindowError};
}

#[cfg(all(feature = "window", feature = "software"))]
pub mod desktop;
