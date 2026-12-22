//! Theme preference and system appearance following.

use meneau_core::SystemColorScheme;

use crate::ThemeMode;

/// The user's theme preference.
///
/// [`ThemePreference::System`] follows the operating system hint delivered by
/// the window layer. Explicit variants keep their mode regardless of the
/// system setting.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[non_exhaustive]
#[serde(rename_all = "kebab-case")]
pub enum ThemePreference {
    /// Follow the operating system color scheme.
    #[default]
    System,
    /// Always use the light palette.
    Light,
    /// Always use the dark palette.
    Dark,
}

impl ThemePreference {
    /// Resolves this preference against the operating system scheme.
    pub const fn resolve(self, system: SystemColorScheme) -> ThemeMode {
        match self {
            Self::System => ThemeMode::from_system(system),
            Self::Light => ThemeMode::Light,
            Self::Dark => ThemeMode::Dark,
        }
    }

    /// Returns `true` for [`ThemePreference::System`].
    pub const fn is_system(self) -> bool {
        matches!(self, Self::System)
    }

    /// Returns the explicit mode, or `None` when following the system.
    pub const fn explicit(self) -> Option<ThemeMode> {
        match self {
            Self::System => None,
            Self::Light => Some(ThemeMode::Light),
            Self::Dark => Some(ThemeMode::Dark),
        }
    }
}
