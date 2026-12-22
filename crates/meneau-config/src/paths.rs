//! Platform-native application data and log directories.
//!
//! Applications pass their display name (e.g. `"AcmeStudio"`) and receive the
//! operating system's standard per-user storage locations without writing any
//! platform conditionals:
//!
//! - **Windows**: `%LOCALAPPDATA%\<AppName>` and `%LOCALAPPDATA%\<AppName>\logs`
//! - **macOS**: `~/Library/Application Support/<AppName>` and `~/Library/Logs/<AppName>`
//! - **Linux / other Unix**: `$XDG_DATA_HOME/<appname>` (or
//!   `~/.local/share/<appname>`) and `<data_dir>/logs`

use std::path::PathBuf;

/// Returns the platform-native per-user application data directory for `app_name`.
pub fn app_data_dir(app_name: &str) -> PathBuf {
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA")
            .map(|value| PathBuf::from(value).join(app_name))
            .unwrap_or_else(|| std::env::temp_dir().join(app_name.to_ascii_lowercase()))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .map(|home| {
                PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
                    .join(app_name)
            })
            .unwrap_or_else(|| std::env::temp_dir().join(app_name.to_ascii_lowercase()))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let slug = app_name.to_ascii_lowercase();
        std::env::var_os("XDG_DATA_HOME")
            .map(|value| PathBuf::from(value).join(&slug))
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(|home| PathBuf::from(home).join(".local").join("share").join(&slug))
            })
            .unwrap_or_else(|| std::env::temp_dir().join(slug))
    }
}

/// Returns the platform-native per-user log directory for `app_name`.
pub fn app_logs_dir(app_name: &str) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .map(|home| {
                PathBuf::from(home)
                    .join("Library")
                    .join("Logs")
                    .join(app_name)
            })
            .unwrap_or_else(|| {
                std::env::temp_dir().join(format!("{}-logs", app_name.to_ascii_lowercase()))
            })
    }
    #[cfg(not(target_os = "macos"))]
    {
        app_data_dir(app_name).join("logs")
    }
}
