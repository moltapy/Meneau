//! The configuration of an application.
//!
//! One document holds the text configuration, the theme configuration, and
//! the keymap, so an application keeps its settings in one place instead of
//! three files in three formats. The document is a TOML file with one table
//! per part:
//!
//! ```toml
//! [text]
//! family = "monospace"
//! font_size = 13.0
//!
//! [theme]
//! mode = "dark"
//!
//! [keymap]
//! [[keymap.bindings]]
//! key = "ctrl+s"
//! action = "save"
//! ```
//!
//! A section the document does not hold keeps the default of that part, so
//! a document only has to name what it changes. A table with any other name
//! is an error, so a misspelled section does not load the default silently.
//! Note that the `[theme]` section is only recognized when the `theme-config`
//! Cargo feature is enabled; when `theme-config` is disabled, a `[theme]`
//! table is rejected as [`ConfigError::UnknownSection`].

use meneau_config::TextConfig;
#[cfg(feature = "theme-config")]
use meneau_theme::ThemeConfig;
use meneau_ui::{Keymap, KeymapSerializeError};

/// The name of the text section of a configuration document.
pub const TEXT_SECTION: &str = "text";

/// The name of the theme section of a configuration document.
#[cfg(feature = "theme-config")]
pub const THEME_SECTION: &str = "theme";

/// The name of the keymap section of a configuration document.
pub const KEYMAP_SECTION: &str = "keymap";

/// An error in an application configuration document.
///
/// The section that failed is part of the message, and the error of that
/// section is the source, so an application can report where the document
/// went wrong.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ConfigError {
    /// The document is not valid TOML.
    #[error("invalid configuration TOML: {0}")]
    Toml(#[from] toml::de::Error),
    /// A section of the document is not a table.
    #[error("the `[{0}]` section is not a table")]
    InvalidSection(&'static str),
    /// A top-level table of the document is not a section of the configuration.
    #[error("unknown `[{0}]` section")]
    UnknownSection(String),
    /// A section of the document could not be written.
    #[error("failed to write the `[{0}]` section: {1}")]
    Serialize(&'static str, toml::ser::Error),
    /// The text section is invalid.
    #[error("invalid `[text]` section: {0}")]
    Text(#[from] meneau_config::ConfigError),
    /// The theme section is invalid.
    #[cfg(feature = "theme-config")]
    #[error("invalid `[theme]` section: {0}")]
    Theme(#[from] meneau_theme::ThemeConfigError),
    /// The keymap section is invalid.
    #[error("invalid `[keymap]` section: {0}")]
    Keymap(#[from] meneau_ui::KeymapConfigError),
    /// The keymap section could not be written.
    #[error("failed to write the `[keymap]` section: {0}")]
    KeymapSerialize(#[from] KeymapSerializeError),
}

/// The configuration of an application.
///
/// The configuration holds the text configuration, the theme configuration,
/// and the keymap. The actions of the keymap are the names of the
/// document, so an application maps them to the actions it wants.
#[derive(Clone, Debug, Default, PartialEq)]
#[must_use]
#[non_exhaustive]
pub struct Config {
    /// The text configuration.
    pub text: TextConfig,
    /// The theme configuration.
    #[cfg(feature = "theme-config")]
    pub theme: ThemeConfig,
    /// The keymap.
    pub keymap: Keymap<String>,
}

impl Config {
    /// Creates an application configuration with default settings.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the text configuration.
    pub fn with_text(mut self, text: TextConfig) -> Self {
        self.text = text;
        self
    }

    /// Sets the keymap.
    pub fn with_keymap(mut self, keymap: Keymap<String>) -> Self {
        self.keymap = keymap;
        self
    }

    /// Sets the theme configuration.
    #[cfg(feature = "theme-config")]
    pub fn with_theme(mut self, theme: ThemeConfig) -> Self {
        self.theme = theme;
        self
    }

    /// Parses a configuration document.
    ///
    /// The document holds a `[text]` table, a `[keymap]` table, and (when the
    /// `theme-config` Cargo feature is enabled) a `[theme]` table. A table the
    /// document does not hold keeps the default of that part. A table with any
    /// other name—including `[theme]` when `theme-config` is disabled—returns
    /// [`ConfigError::UnknownSection`] so a misspelled or disabled section does
    /// not silently fall back to defaults.
    ///
    /// ```
    /// use meneau::Config;
    ///
    /// let config = Config::from_toml(
    ///     "[text]\nfamily = \"monospace\"\nfont_size = 13.0\n",
    /// )
    /// .unwrap();
    /// assert_eq!(config.text.font_size, 13.0);
    /// ```
    pub fn from_toml(source: &str) -> Result<Self, ConfigError> {
        let document: toml::Table = toml::from_str(source)?;
        for name in document.keys() {
            if !is_known_section(name) {
                return Err(ConfigError::UnknownSection(name.clone()));
            }
        }
        let mut config = Self::default();
        if let Some(value) = document.get(TEXT_SECTION) {
            let table = value
                .as_table()
                .ok_or(ConfigError::InvalidSection(TEXT_SECTION))?;
            config.text = TextConfig::from_toml_table(table)?;
        }
        #[cfg(feature = "theme-config")]
        if let Some(value) = document.get(THEME_SECTION) {
            let table = value
                .as_table()
                .ok_or(ConfigError::InvalidSection(THEME_SECTION))?;
            config.theme = ThemeConfig::from_toml(&section_source(THEME_SECTION, table)?)?;
        }
        if let Some(value) = document.get(KEYMAP_SECTION) {
            let table = value
                .as_table()
                .ok_or(ConfigError::InvalidSection(KEYMAP_SECTION))?;
            config.keymap = Keymap::from_toml(&section_source(KEYMAP_SECTION, table)?, |action| {
                Some(action.to_owned())
            })?;
        }
        Ok(config)
    }

    /// Writes the configuration as a document.
    ///
    /// The document holds a `[text]` table, a `[theme]` table, and a
    /// `[keymap]` table, so it round trips through
    /// `[Config::from_toml]`.
    pub fn to_toml(&self) -> Result<String, ConfigError> {
        self.text.validate()?;
        #[cfg(feature = "theme-config")]
        self.theme.validate()?;
        let mut document = toml::Table::new();
        document.insert(
            TEXT_SECTION.to_owned(),
            toml::Value::Table(self.text.to_toml_table()),
        );
        #[cfg(feature = "theme-config")]
        {
            let value = toml::Value::try_from(&self.theme)
                .map_err(|error| ConfigError::Serialize(THEME_SECTION, error))?;
            document.insert(THEME_SECTION.to_owned(), value);
        }
        {
            let source = self.keymap.to_toml(|action| Some(action.clone()))?;
            let table: toml::Table = toml::from_str(&source)?;
            document.insert(KEYMAP_SECTION.to_owned(), toml::Value::Table(table));
        }
        toml::to_string(&document).map_err(|error| ConfigError::Serialize("document", error))
    }
}

/// Whether a top-level table of a document is a section this build reads.
///
/// `[theme]` is a section only when the `theme-config` feature is on, so a
/// document that names it without the feature reports the table as unknown
/// instead of dropping it silently.
fn is_known_section(name: &str) -> bool {
    if name == TEXT_SECTION || name == KEYMAP_SECTION {
        return true;
    }
    #[cfg(feature = "theme-config")]
    {
        if name == THEME_SECTION {
            return true;
        }
    }
    false
}

/// Writes a section of a document as a document of its own.
///
/// The section parsers read a document, so the table is written out and
/// read back in. The round trip happens once, when the configuration is
/// loaded.
fn section_source(section: &'static str, table: &toml::Table) -> Result<String, ConfigError> {
    toml::to_string(table).map_err(|error| ConfigError::Serialize(section, error))
}
