//! Semantic color themes for Meneau.
//!
//! A [`Theme`] names UI roles instead of raw palette entries: `panel` is a
//! panel surface, `muted` is secondary text, and `accent` is the selection and
//! focus color. Applications own their theme value and pass it to scene
//! construction; Meneau does not install a global theme.
//!
//! [`Theme::dark`] and [`Theme::light`] are complete, opaque palettes. Both
//! keep normal text at WCAG AA contrast or better against their surfaces.
//! [`Theme::high_contrast`] raises text, status, and boundary contrast to WCAG
//! AAA where the role allows it. Assign individual fields when an application
//! needs a different brand color. Changing the mode with [`Theme::set_mode`]
//! or [`Theme::toggle`] replaces the whole palette at the current contrast
//! level, so apply brand overrides after selecting a mode.
#![cfg_attr(
    feature = "config",
    doc = "[`ThemePatch`] and [`ThemeConfig`] carry sparse, component-scoped overrides."
)]
//!
//! [`ThemePreference::System`] resolves against the
//! [`SystemColorScheme`](meneau_core::SystemColorScheme) reported by the
//! window layer. [`ColorVision`] simulates protanopia, deuteranopia,
//! tritanopia, and achromatopsia for previews and automated checks.
#![cfg_attr(
    feature = "config",
    doc = "[`ThemeConfig`] serializes the preference, contrast level, and component patches as TOML for persistence."
)]
//!
//! ```
//! use meneau_theme::{Theme, ThemeMode};
//!
//! let mut theme = Theme::dark();
//! assert_eq!(theme.mode(), ThemeMode::Dark);
//! theme.toggle();
//! assert_eq!(theme.mode(), ThemeMode::Light);
//! ```
#![forbid(unsafe_code)]
#![warn(missing_docs)]

#[cfg(feature = "config")]
mod config;
mod contrast;
mod palette;
mod preference;
mod vision;

#[cfg(feature = "config")]
pub use config::{ConfigContrastViolation, ThemeConfig, ThemeConfigError, ThemePatch};
pub use contrast::{
    ContrastRequirement, ContrastViolation, NON_TEXT_CONTRAST, TEXT_CONTRAST_AA, TEXT_CONTRAST_AAA,
    contrast_requirements,
};
pub use palette::{Metrics, Theme, ThemeContrast, ThemeMode, ThemeToken, ThemeTokenParseError};
pub use preference::ThemePreference;
pub use vision::ColorVision;

/// Commonly used theme types.
pub mod prelude {
    pub use crate::{
        ColorVision, ContrastRequirement, ContrastViolation, Theme, ThemeContrast, ThemeMode,
        ThemePreference, ThemeToken,
    };
    #[cfg(feature = "config")]
    pub use crate::{ThemeConfig, ThemePatch};
}
