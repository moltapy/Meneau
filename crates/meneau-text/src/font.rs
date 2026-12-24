use std::fmt;

use meneau_config::{FontFamily, MAX_TEXT_SIZE, TextConfig};

/// An OpenType font weight.
///
/// Values are clamped to the valid OpenType range `1..=1000`. Use
/// [`FontWeight::NORMAL`] and [`FontWeight::BOLD`] for the common cases.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FontWeight(u16);

impl FontWeight {
    /// Thin weight (100).
    pub const THIN: Self = Self(100);
    /// Extra-light weight (200).
    pub const EXTRA_LIGHT: Self = Self(200);
    /// Light weight (300).
    pub const LIGHT: Self = Self(300);
    /// Normal weight (400).
    pub const NORMAL: Self = Self(400);
    /// Medium weight (500).
    pub const MEDIUM: Self = Self(500);
    /// Semi-bold weight (600).
    pub const SEMI_BOLD: Self = Self(600);
    /// Bold weight (700).
    pub const BOLD: Self = Self(700);
    /// Extra-bold weight (800).
    pub const EXTRA_BOLD: Self = Self(800);
    /// Black weight (900).
    pub const BLACK: Self = Self(900);

    /// Creates a weight, clamping it to `1..=1000`.
    pub fn new(value: u16) -> Self {
        Self(value.clamp(1, 1000))
    }

    /// Returns the numeric OpenType weight.
    pub const fn value(self) -> u16 {
        self.0
    }
}

impl Default for FontWeight {
    fn default() -> Self {
        Self::NORMAL
    }
}

impl From<u16> for FontWeight {
    fn from(value: u16) -> Self {
        Self::new(value)
    }
}

/// An opaque font identifier.
///
/// The identifier is stable for the lifetime of the text engine's font
/// database. Renderers should pass it back to the engine instead of assuming
/// anything about its representation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FontId(pub(crate) fontdb::ID);

impl FontId {
    /// A sentinel for generated glyphs supplied by a custom rasterizer.
    /// This ID never identifies a loaded face in the font database.
    pub fn synthetic() -> Self {
        Self(fontdb::ID::dummy())
    }
}

impl fmt::Display for FontId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// Everything needed to shape one line of text.
///
/// The line height and tab width are layout inputs, not only paint inputs:
/// they change the line box and the shaped tab advances. The style is plain
/// data and does not borrow from the engine.
///
/// The fields are public, so a style can be built by hand; [`TextStyle::validate`]
/// is the single check the shaping and rasterizing entry points run, and it
/// rejects a size above [`MAX_TEXT_SIZE`] as well as the configuration
/// boundary does.
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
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
    /// The requested font weight.
    pub weight: FontWeight,
    /// Whether italic style is requested.
    pub italic: bool,
}

/// Resolve the same scene font settings for intrinsic measurement and rendering.
pub fn scene_text_style(run: &meneau_core::SceneTextRun) -> TextStyle {
    let font_size = if run.font_size.is_finite() && run.font_size > 0.0 {
        run.font_size.min(MAX_TEXT_SIZE)
    } else {
        14.0
    };
    let line_height = if run.line_height.is_finite() && run.line_height > 0.0 {
        run.line_height.min(MAX_TEXT_SIZE)
    } else {
        (font_size * 1.4).min(MAX_TEXT_SIZE)
    };
    TextStyle {
        family: match run.font_family.as_deref() {
            Some("monospace") => FontFamily::Monospace,
            Some("serif") => FontFamily::Serif,
            Some("sans-serif") | None => FontFamily::SansSerif,
            Some(name) => FontFamily::Named(name.to_owned()),
        },
        font_size,
        line_height,
        weight: FontWeight::new(run.weight),
        italic: run.italic,
        letter_spacing: if run.letter_spacing.is_finite() {
            run.letter_spacing
        } else {
            0.0
        },
        ..TextStyle::default()
    }
}

impl TextStyle {
    /// Builds a text style from configuration.
    ///
    /// This does not validate the configuration. The shaping engine validates
    /// the resulting style so every backend gets the same checks.
    pub fn from_config(config: &TextConfig) -> Self {
        Self {
            family: config.family.clone(),
            font_size: config.font_size,
            line_height: config.line_height,
            tab_width: config.tab_width,
            letter_spacing: config.letter_spacing,
            weight: FontWeight::NORMAL,
            italic: false,
        }
    }

    /// Checks that the style can be shaped and rasterized.
    ///
    /// The limits match [`TextConfig::validate`]: finite, positive values with
    /// a font size and line height of at most [`MAX_TEXT_SIZE`]. The upper
    /// bound exists because the rasterizer allocates a bitmap proportional to
    /// the square of the font size before it can notice an overflow.
    pub fn validate(&self) -> Result<(), TextError> {
        if let FontFamily::Named(name) = &self.family
            && name.trim().is_empty()
        {
            return Err(TextError::InvalidStyle("font family is empty"));
        }
        if !self.font_size.is_finite() {
            return Err(TextError::InvalidStyle("font_size is not finite"));
        }
        if self.font_size <= 0.0 {
            return Err(TextError::InvalidStyle("font_size must be positive"));
        }
        if self.font_size > MAX_TEXT_SIZE {
            return Err(TextError::InvalidStyle("font_size is above the maximum"));
        }
        if !self.line_height.is_finite() {
            return Err(TextError::InvalidStyle("line_height is not finite"));
        }
        if self.line_height <= 0.0 {
            return Err(TextError::InvalidStyle("line_height must be positive"));
        }
        if self.line_height > MAX_TEXT_SIZE {
            return Err(TextError::InvalidStyle("line_height is above the maximum"));
        }
        if self.tab_width == 0 {
            return Err(TextError::InvalidStyle("tab_width must be positive"));
        }
        if !self.letter_spacing.is_finite() {
            return Err(TextError::InvalidStyle("letter_spacing is not finite"));
        }
        Ok(())
    }
}

impl Default for TextStyle {
    fn default() -> Self {
        Self::from_config(&TextConfig::default())
    }
}

/// An error returned by the text layer.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TextError {
    /// A style field was invalid. The string names the field or constraint.
    #[error("invalid text style: {0}")]
    InvalidStyle(&'static str),
    /// A line contained a line ending. Shape one line at a time.
    #[error("shape_line accepts one line without line endings")]
    MultilineInput,
    /// A wrap width was not finite or was not positive.
    #[error("wrap width must be finite and positive")]
    InvalidWrapWidth,
    /// The backend produced no layout line for non-empty input.
    #[error("text shaping produced no layout line")]
    LayoutFailed,
    /// A shaped glyph referred to a font the backend does not know.
    #[error("shaped glyph font is not available")]
    FontNotFound,
    /// A rasterized glyph had dimensions or storage that did not match.
    #[error("invalid rasterized glyph: {0}")]
    InvalidGlyphImage(&'static str),
    /// A backend returned geometry that cannot be used for layout.
    #[error("invalid text geometry: {0}")]
    InvalidGeometry(&'static str),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weight_is_clamped() {
        assert_eq!(FontWeight::new(0).value(), 1);
        assert_eq!(FontWeight::new(400).value(), 400);
        assert_eq!(FontWeight::new(u16::MAX).value(), 1000);
    }

    #[test]
    fn style_defaults_follow_config() {
        let style = TextStyle::default();
        let config = TextConfig::default();
        assert_eq!(style.family, config.family);
        assert_eq!(style.font_size, config.font_size);
        assert_eq!(style.line_height, config.line_height);
        assert_eq!(style.tab_width, config.tab_width);
        assert_eq!(style.letter_spacing, config.letter_spacing);
        assert_eq!(style.weight, FontWeight::NORMAL);
        assert!(!style.italic);
        assert_eq!(style.validate(), Ok(()));
    }

    #[test]
    fn oversized_styles_are_rejected() {
        // The configuration boundary caps the sizes; a style built by hand
        // must hit the same limit before it reaches the rasterizer, which
        // allocates a bitmap from the size before it can see an overflow.
        let at_cap = TextStyle {
            font_size: MAX_TEXT_SIZE,
            line_height: MAX_TEXT_SIZE,
            ..Default::default()
        };
        assert_eq!(at_cap.validate(), Ok(()));

        let style = TextStyle {
            font_size: MAX_TEXT_SIZE + 1.0,
            ..Default::default()
        };
        assert_eq!(
            style.validate(),
            Err(TextError::InvalidStyle("font_size is above the maximum"))
        );

        let style = TextStyle {
            font_size: 100_000.0,
            ..Default::default()
        };
        assert_eq!(
            style.validate(),
            Err(TextError::InvalidStyle("font_size is above the maximum"))
        );

        let style = TextStyle {
            line_height: MAX_TEXT_SIZE * 2.0,
            ..Default::default()
        };
        assert_eq!(
            style.validate(),
            Err(TextError::InvalidStyle("line_height is above the maximum"))
        );

        // Finite, positive, but still too large is a different error from the
        // other bounds.
        for (font_size, line_height) in [
            (f32::NAN, 20.0),
            (f32::INFINITY, 20.0),
            (0.0, 20.0),
            (-1.0, 20.0),
            (14.0, f32::NAN),
            (14.0, f32::INFINITY),
            (14.0, 0.0),
            (14.0, -1.0),
        ] {
            let style = TextStyle {
                font_size,
                line_height,
                ..Default::default()
            };
            assert!(
                style.validate().is_err(),
                "accepted font_size={font_size} line_height={line_height}"
            );
        }
    }

    #[test]
    fn invalid_styles_are_rejected() {
        let style = TextStyle {
            font_size: f32::NAN,
            ..Default::default()
        };
        assert_eq!(
            style.validate(),
            Err(TextError::InvalidStyle("font_size is not finite"))
        );

        let style = TextStyle {
            tab_width: 0,
            ..Default::default()
        };
        assert_eq!(
            style.validate(),
            Err(TextError::InvalidStyle("tab_width must be positive"))
        );

        let style = TextStyle {
            family: FontFamily::Named(String::new()),
            ..Default::default()
        };
        assert_eq!(
            style.validate(),
            Err(TextError::InvalidStyle("font family is empty"))
        );
    }
}
