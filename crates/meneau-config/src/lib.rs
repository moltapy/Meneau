//! Configuration and defaults for Meneau.
//!
//! This crate is the single source of truth for values that are shared by
//! more than one Meneau crate. A font size default belongs here; a layout
//! algorithm's internal tolerance does not. Keeping the policy explicit stops
//! `meneau-text`, `meneau-render`, and the application from drifting apart.
//!
//! The text configuration also has a TOML form, so it can live in the same
//! document as the theme and the keymap. The application configuration that
//! assembles the document lives in the `meneau` crate, because it needs the
//! theme and the keymap as well.
//!
//! # Example
//!
//! ```
//! use meneau_config::{FontFamily, TextConfig};
//!
//! let config = TextConfig::code();
//! assert_eq!(config.family, FontFamily::Monospace);
//! assert!(config.validate().is_ok());
//! ```
#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod paths;
mod text;

pub use paths::{app_data_dir, app_logs_dir};
pub use text::{
    ConfigError, DEFAULT_CODE_FONT_SIZE, DEFAULT_CODE_LINE_HEIGHT, DEFAULT_FONT_SIZE,
    DEFAULT_LINE_HEIGHT, DEFAULT_TAB_WIDTH, FontFamily, MAX_TEXT_SIZE, TextConfig,
};

/// Commonly used configuration types and defaults.
pub mod prelude {
    pub use crate::{
        ConfigError, DEFAULT_CODE_FONT_SIZE, DEFAULT_CODE_LINE_HEIGHT, DEFAULT_FONT_SIZE,
        DEFAULT_LINE_HEIGHT, DEFAULT_TAB_WIDTH, FontFamily, MAX_TEXT_SIZE, TextConfig,
        app_data_dir, app_logs_dir,
    };
}
