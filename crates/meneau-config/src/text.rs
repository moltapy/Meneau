/// Default font size for interface text, in logical pixels.
pub const DEFAULT_FONT_SIZE: f32 = 14.0;

/// Default line height for interface text, in logical pixels.
pub const DEFAULT_LINE_HEIGHT: f32 = 20.0;

/// Default font size for code and terminal text, in logical pixels.
pub const DEFAULT_CODE_FONT_SIZE: f32 = 13.0;

/// Default line height for code and terminal text, in logical pixels.
pub const DEFAULT_CODE_LINE_HEIGHT: f32 = 20.0;

/// Default number of columns used to expand a tab.
pub const DEFAULT_TAB_WIDTH: u16 = 4;

/// Largest accepted font size and line height, in logical pixels.
///
/// The rasterizer allocates a glyph bitmap from the size before it can notice
/// that the size overflows, so a style is bounded before it reaches a text
/// backend. Rasterizing one glyph at this size costs at most a bitmap of
/// 1024 x 1024 pixels (about 4 MiB with colour output), the same order as the
/// largest window a Meneau application draws; an unbounded size such as
/// 100000 px would ask for a bitmap of about 40 GB and abort the process.
/// At 1024 px the cap is more than seventy times the default interface size,
/// so it leaves every zoom level an application can reasonably offer intact.
pub const MAX_TEXT_SIZE: f32 = 1024.0;

/// A font family requested by configuration.
///
/// This is intentionally independent from any shaping backend. The text
/// layer maps it to its backend's family type, so changing backends does not
/// change the public configuration format.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FontFamily {
    /// A serif font family.
    Serif,
    /// A sans-serif font family.
    SansSerif,
    /// A cursive or script font family.
    Cursive,
    /// A decorative font family.
    Fantasy,
    /// A monospace font family.
    Monospace,
    /// A specific installed family name, without style suffixes.
    Named(String),
}

/// Typed text configuration shared by all Meneau text consumers.
///
/// The fields are deliberately small in number: values are added only when a
/// crate actually reads them. Use [`TextConfig::validate`] after constructing
/// a configuration from user input.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
#[must_use]
pub struct TextConfig {
    /// The requested font family.
    pub family: FontFamily,
    /// Font size in logical pixels.
    pub font_size: f32,
    /// Line height in logical pixels.
    pub line_height: f32,
    /// Number of columns used to expand a tab.
    pub tab_width: u16,
    /// Additional spacing between glyphs, in logical pixels.
    pub letter_spacing: f32,
}

impl FontFamily {
    /// The name the family has in a configuration document.
    ///
    /// A named family keeps its own name, so the name round trips through
    /// a document unchanged.
    pub fn name(&self) -> &str {
        match self {
            Self::Serif => "serif",
            Self::SansSerif => "sans-serif",
            Self::Cursive => "cursive",
            Self::Fantasy => "fantasy",
            Self::Monospace => "monospace",
            Self::Named(name) => name,
        }
    }

    /// The family with the name of a configuration document.
    ///
    /// The five generic names select the matching family, and any other
    /// name selects a named family.
    pub fn from_name(name: &str) -> Self {
        match name {
            "serif" => Self::Serif,
            "sans-serif" => Self::SansSerif,
            "cursive" => Self::Cursive,
            "fantasy" => Self::Fantasy,
            "monospace" => Self::Monospace,
            other => Self::Named(other.to_owned()),
        }
    }
}

/// Reads a floating-point field of a configuration table.
///
/// Accepts both TOML floats (`14.0`) and TOML integers (`14`).
fn number(value: &toml::Value, field: &'static str) -> Result<f32, ConfigError> {
    let value = value
        .as_float()
        .or_else(|| value.as_integer().map(|integer| integer as f64))
        .ok_or(ConfigError::InvalidField {
            field,
            reason: "must be a number",
        })?;
    // The value becomes a single precision number. A value that does not
    // fit becomes infinite, and the validation rejects it.
    Ok(value as f32)
}

impl TextConfig {
    /// Returns the default interface text configuration.
    ///
    /// This is the same value as [`TextConfig::default`].
    pub fn ui() -> Self {
        Self {
            family: FontFamily::SansSerif,
            font_size: DEFAULT_FONT_SIZE,
            line_height: DEFAULT_LINE_HEIGHT,
            tab_width: DEFAULT_TAB_WIDTH,
            letter_spacing: 0.0,
        }
    }

    /// Returns the default code and terminal text configuration.
    pub fn code() -> Self {
        Self {
            family: FontFamily::Monospace,
            font_size: DEFAULT_CODE_FONT_SIZE,
            line_height: DEFAULT_CODE_LINE_HEIGHT,
            tab_width: DEFAULT_TAB_WIDTH,
            letter_spacing: 0.0,
        }
    }

    /// Sets the requested font family.
    pub fn with_family(mut self, family: FontFamily) -> Self {
        self.family = family;
        self
    }

    /// Sets the font size in logical pixels.
    pub fn with_font_size(mut self, font_size: f32) -> Self {
        self.font_size = font_size;
        self
    }

    /// Sets the line height in logical pixels.
    pub fn with_line_height(mut self, line_height: f32) -> Self {
        self.line_height = line_height;
        self
    }

    /// Sets the number of columns used to expand a tab.
    pub fn with_tab_width(mut self, tab_width: u16) -> Self {
        self.tab_width = tab_width;
        self
    }

    /// Sets the additional spacing between glyphs, in logical pixels.
    pub fn with_letter_spacing(mut self, letter_spacing: f32) -> Self {
        self.letter_spacing = letter_spacing;
        self
    }

    /// Checks that every field is usable.
    ///
    /// The text layer rejects invalid styles as well, but validation at the
    /// configuration boundary gives callers one place to report user input
    /// errors. A font size or line height must be finite, positive, and at most
    /// [`MAX_TEXT_SIZE`]; without the upper bound a value from a configuration
    /// file reaches the rasterizer, whose bitmap allocation happens before any
    /// overflow check.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if let FontFamily::Named(name) = &self.family
            && name.trim().is_empty()
        {
            return Err(ConfigError::EmptyFamily);
        }
        if !self.font_size.is_finite() {
            return Err(ConfigError::NonFinite("font_size"));
        }
        if self.font_size <= 0.0 {
            return Err(ConfigError::NonPositive("font_size"));
        }
        if self.font_size > MAX_TEXT_SIZE {
            return Err(ConfigError::TooLarge {
                field: "font_size",
                max: MAX_TEXT_SIZE as u16,
            });
        }
        if !self.line_height.is_finite() {
            return Err(ConfigError::NonFinite("line_height"));
        }
        if self.line_height <= 0.0 {
            return Err(ConfigError::NonPositive("line_height"));
        }
        if self.line_height > MAX_TEXT_SIZE {
            return Err(ConfigError::TooLarge {
                field: "line_height",
                max: MAX_TEXT_SIZE as u16,
            });
        }
        if self.tab_width == 0 {
            return Err(ConfigError::NonPositive("tab_width"));
        }
        if !self.letter_spacing.is_finite() {
            return Err(ConfigError::NonFinite("letter_spacing"));
        }
        Ok(())
    }

    /// Reads the text configuration from a TOML table.
    ///
    /// The table holds the fields of a text configuration: `family`,
    /// `named_family`, `font_size`, `line_height`, `tab_width`, and
    /// `letter_spacing`. A missing field keeps its default, so a document
    /// only has to name what it changes.
    ///
    /// `family` names one of the generic families, and `named_family`
    /// names an installed one. The two cannot both be set, because the
    /// last one read would silently win.
    pub fn from_toml_table(table: &toml::Table) -> Result<Self, ConfigError> {
        const KNOWN_FIELDS: [&str; 6] = [
            "family",
            "named_family",
            "font_size",
            "line_height",
            "tab_width",
            "letter_spacing",
        ];
        if table
            .keys()
            .any(|key| !KNOWN_FIELDS.contains(&key.as_str()))
        {
            return Err(ConfigError::InvalidField {
                field: "text",
                reason: "contains an unknown field",
            });
        }
        if table.contains_key("family") && table.contains_key("named_family") {
            return Err(ConfigError::InvalidField {
                field: "named_family",
                reason: "cannot be set together with `family`",
            });
        }
        let mut config = Self::default();
        if let Some(family) = table.get("family") {
            let family = family.as_str().ok_or(ConfigError::InvalidField {
                field: "family",
                reason: "must be a string",
            })?;
            config.family = FontFamily::from_name(family);
        }
        if let Some(family) = table.get("named_family") {
            let family = family.as_str().ok_or(ConfigError::InvalidField {
                field: "named_family",
                reason: "must be a string",
            })?;
            config.family = FontFamily::Named(family.to_owned());
        }
        if let Some(size) = table.get("font_size") {
            config.font_size = number(size, "font_size")?;
        }
        if let Some(height) = table.get("line_height") {
            config.line_height = number(height, "line_height")?;
        }
        if let Some(width) = table.get("tab_width") {
            let width = width.as_integer().ok_or(ConfigError::InvalidField {
                field: "tab_width",
                reason: "must be a whole number",
            })?;
            let width = u16::try_from(width).map_err(|_| ConfigError::InvalidField {
                field: "tab_width",
                reason: "must fit in sixteen bits",
            })?;
            config.tab_width = width;
        }
        if let Some(spacing) = table.get("letter_spacing") {
            config.letter_spacing = number(spacing, "letter_spacing")?;
        }
        config.validate()?;
        Ok(config)
    }

    /// Writes the text configuration into a TOML table.
    ///
    /// The table holds the same fields that [`TextConfig::from_toml_table`]
    /// reads, so the two round trip.
    pub fn to_toml_table(&self) -> toml::Table {
        let mut table = toml::Table::new();
        match &self.family {
            FontFamily::Named(name) => {
                table.insert("named_family".to_owned(), toml::Value::String(name.clone()));
            }
            family => {
                table.insert(
                    "family".to_owned(),
                    toml::Value::String(family.name().to_owned()),
                );
            }
        }
        table.insert(
            "font_size".to_owned(),
            toml::Value::Float(f64::from(self.font_size)),
        );
        table.insert(
            "line_height".to_owned(),
            toml::Value::Float(f64::from(self.line_height)),
        );
        table.insert(
            "tab_width".to_owned(),
            toml::Value::Integer(i64::from(self.tab_width)),
        );
        table.insert(
            "letter_spacing".to_owned(),
            toml::Value::Float(f64::from(self.letter_spacing)),
        );
        table
    }
}

impl Default for TextConfig {
    fn default() -> Self {
        Self::ui()
    }
}

/// A validation error for [`TextConfig`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ConfigError {
    /// A floating-point field was NaN or infinite.
    #[error("`{0}` must be finite")]
    NonFinite(&'static str),
    /// A numeric field was zero or negative.
    #[error("`{0}` must be greater than zero")]
    NonPositive(&'static str),
    /// A numeric field was above its documented maximum.
    ///
    /// Text sizes are capped at [`MAX_TEXT_SIZE`]; a larger value would reach
    /// the rasterizer, which allocates a bitmap proportional to the square of
    /// the size before it can reject an overflow.
    #[error("`{field}` must not exceed {max}")]
    TooLarge {
        /// The name of the field.
        field: &'static str,
        /// The largest accepted value.
        max: u16,
    },
    /// A named font family was empty or only whitespace.
    #[error("named font family must not be empty")]
    EmptyFamily,
    /// A field in a configuration document is not usable.
    #[error("`{field}` is not usable: {reason}")]
    InvalidField {
        /// The name of the field.
        field: &'static str,
        /// What is wrong with it.
        reason: &'static str,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_defaults_come_from_constants() {
        let config = TextConfig::default();
        assert_eq!(config.family, FontFamily::SansSerif);
        assert_eq!(config.font_size, DEFAULT_FONT_SIZE);
        assert_eq!(config.line_height, DEFAULT_LINE_HEIGHT);
        assert_eq!(config.tab_width, DEFAULT_TAB_WIDTH);
        assert_eq!(config.letter_spacing, 0.0);
        assert_eq!(config.validate(), Ok(()));
    }

    #[test]
    fn code_defaults_are_monospace() {
        let config = TextConfig::code();
        assert_eq!(config.family, FontFamily::Monospace);
        assert_eq!(config.font_size, DEFAULT_CODE_FONT_SIZE);
        assert_eq!(config.line_height, DEFAULT_CODE_LINE_HEIGHT);
        assert_eq!(config.tab_width, DEFAULT_TAB_WIDTH);
        assert_eq!(config.validate(), Ok(()));
    }

    #[test]
    fn rejects_sizes_above_the_maximum() {
        let at_cap = TextConfig::default()
            .with_font_size(MAX_TEXT_SIZE)
            .with_line_height(MAX_TEXT_SIZE);
        assert_eq!(at_cap.validate(), Ok(()));

        let config = TextConfig::default().with_font_size(MAX_TEXT_SIZE + 0.5);
        assert_eq!(
            config.validate(),
            Err(ConfigError::TooLarge {
                field: "font_size",
                max: MAX_TEXT_SIZE as u16,
            })
        );

        // The value the audit reached the rasterizer with.
        let config = TextConfig::default().with_font_size(100_000.0);
        assert_eq!(
            config.validate(),
            Err(ConfigError::TooLarge {
                field: "font_size",
                max: MAX_TEXT_SIZE as u16,
            })
        );

        let config = TextConfig::default().with_line_height(MAX_TEXT_SIZE * 2.0);
        assert_eq!(
            config.validate(),
            Err(ConfigError::TooLarge {
                field: "line_height",
                max: MAX_TEXT_SIZE as u16,
            })
        );

        // The other bounds keep their own errors.
        for (font_size, line_height, expected) in [
            (
                f32::NAN,
                DEFAULT_LINE_HEIGHT,
                ConfigError::NonFinite("font_size"),
            ),
            (
                f32::INFINITY,
                DEFAULT_LINE_HEIGHT,
                ConfigError::NonFinite("font_size"),
            ),
            (
                0.0,
                DEFAULT_LINE_HEIGHT,
                ConfigError::NonPositive("font_size"),
            ),
            (
                -1.0,
                DEFAULT_LINE_HEIGHT,
                ConfigError::NonPositive("font_size"),
            ),
            (
                DEFAULT_FONT_SIZE,
                f32::NAN,
                ConfigError::NonFinite("line_height"),
            ),
            (
                DEFAULT_FONT_SIZE,
                f32::INFINITY,
                ConfigError::NonFinite("line_height"),
            ),
            (
                DEFAULT_FONT_SIZE,
                0.0,
                ConfigError::NonPositive("line_height"),
            ),
            (
                DEFAULT_FONT_SIZE,
                -1.0,
                ConfigError::NonPositive("line_height"),
            ),
        ] {
            let config = TextConfig::default()
                .with_font_size(font_size)
                .with_line_height(line_height);
            assert_eq!(
                config.validate(),
                Err(expected),
                "{font_size} {line_height}"
            );
        }
    }

    #[test]
    fn a_document_with_an_oversized_font_is_rejected() {
        let table = TextConfig::default()
            .with_font_size(100_000.0)
            .to_toml_table();
        assert_eq!(
            TextConfig::from_toml_table(&table),
            Err(ConfigError::TooLarge {
                field: "font_size",
                max: MAX_TEXT_SIZE as u16,
            })
        );
        assert_eq!(
            ConfigError::TooLarge {
                field: "font_size",
                max: MAX_TEXT_SIZE as u16,
            }
            .to_string(),
            "`font_size` must not exceed 1024"
        );
    }

    #[test]
    fn rejects_invalid_fields() {
        let config = TextConfig::default().with_font_size(0.0);
        assert_eq!(
            config.validate(),
            Err(ConfigError::NonPositive("font_size"))
        );

        let config = TextConfig::default().with_line_height(f32::NAN);
        assert_eq!(
            config.validate(),
            Err(ConfigError::NonFinite("line_height"))
        );

        let config = TextConfig::default().with_tab_width(0);
        assert_eq!(
            config.validate(),
            Err(ConfigError::NonPositive("tab_width"))
        );

        let config = TextConfig::default().with_letter_spacing(f32::INFINITY);
        assert_eq!(
            config.validate(),
            Err(ConfigError::NonFinite("letter_spacing"))
        );
    }

    #[test]
    fn rejects_empty_named_family() {
        let config = TextConfig::default().with_family(FontFamily::Named("  ".to_owned()));
        assert_eq!(config.validate(), Err(ConfigError::EmptyFamily));
    }

    #[test]
    fn toml_accepts_integers_and_rejects_conflicting_or_unknown_fields() {
        let table: toml::Table = toml::from_str(
            "family = \"monospace\"\nfont_size = 14\nline_height = 22\nletter_spacing = 0\n",
        )
        .expect("parse integer fields");
        let config = TextConfig::from_toml_table(&table).expect("integers accepted");
        assert_eq!(config.font_size, 14.0);
        assert_eq!(config.line_height, 22.0);
        assert_eq!(config.letter_spacing, 0.0);

        let conflicting: toml::Table =
            toml::from_str("family = \"serif\"\nnamed_family = \"Inter\"\n").expect("parse");
        assert!(matches!(
            TextConfig::from_toml_table(&conflicting),
            Err(ConfigError::InvalidField {
                field: "named_family",
                ..
            })
        ));

        let unknown: toml::Table = toml::from_str("font_weigh = 700\n").expect("parse");
        assert!(matches!(
            TextConfig::from_toml_table(&unknown),
            Err(ConfigError::InvalidField { field: "text", .. })
        ));
    }
}
