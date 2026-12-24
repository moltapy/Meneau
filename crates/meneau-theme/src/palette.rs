//! Semantic palettes and token lookup.

use meneau_core::{Color, SystemColorScheme};

#[cfg(feature = "config")]
use crate::ThemePatch;

/// Whether a palette is dark or light.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[non_exhaustive]
#[serde(rename_all = "kebab-case")]
#[must_use]
pub enum ThemeMode {
    /// A dark background with light text.
    #[default]
    Dark,
    /// A light background with dark text.
    Light,
}

impl ThemeMode {
    /// Returns `true` for [`ThemeMode::Dark`].
    pub const fn is_dark(self) -> bool {
        matches!(self, Self::Dark)
    }

    /// Returns the other mode.
    pub const fn toggle(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }

    /// Converts an operating system color scheme hint.
    ///
    /// A scheme this crate does not know about maps to
    /// [`ThemeMode::Dark`], which is the default of both enums.
    pub const fn from_system(scheme: SystemColorScheme) -> Self {
        match scheme {
            SystemColorScheme::Dark => Self::Dark,
            SystemColorScheme::Light => Self::Light,
            _ => Self::Dark,
        }
    }
}

impl From<SystemColorScheme> for ThemeMode {
    fn from(scheme: SystemColorScheme) -> Self {
        Self::from_system(scheme)
    }
}

/// The contrast level of a palette.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[non_exhaustive]
#[serde(rename_all = "kebab-case")]
pub enum ThemeContrast {
    /// The standard palette.
    #[default]
    Normal,
    /// A palette with stronger text, status, and boundary contrast.
    High,
}

/// A semantic theme token.
///
/// Tokens name roles rather than raw palette slots. [`Theme::color`] reads a
/// token and [`Theme::set_color`] writes one, which lets applications build
/// typed patches without matching every field by hand.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[non_exhaustive]
#[serde(rename_all = "kebab-case")]
pub enum ThemeToken {
    /// The canvas behind every panel.
    Background,
    /// The base surface of a pane or card.
    Panel,
    /// A pane surface under the pointer but not active.
    PanelHover,
    /// The surface of the active pane.
    PanelActive,
    /// Inactive tab and pane headers.
    Header,
    /// Active tab and pane headers.
    HeaderActive,
    /// The status bar or footer strip.
    Footer,
    /// Separators and inactive outlines.
    Border,
    /// Primary text.
    Text,
    /// Secondary and disabled text.
    Muted,
    /// Editor and terminal text.
    CodeText,
    /// Selection, focus, and active-indicator fill.
    Accent,
    /// Text and icons drawn on [`ThemeToken::Accent`].
    OnAccent,
    /// A row or tab under the pointer.
    Hover,
    /// A selected row or item.
    Selected,
    /// Text drawn on [`ThemeToken::Selected`].
    OnSelected,
    /// A row or item with keyboard focus.
    Focus,
    /// Successful status text.
    Success,
    /// Warning status text.
    Warning,
    /// Error status text.
    Error,
}

impl ThemeToken {
    /// Every token in declaration order.
    pub const ALL: [Self; 20] = [
        Self::Background,
        Self::Panel,
        Self::PanelHover,
        Self::PanelActive,
        Self::Header,
        Self::HeaderActive,
        Self::Footer,
        Self::Border,
        Self::Text,
        Self::Muted,
        Self::CodeText,
        Self::Accent,
        Self::OnAccent,
        Self::Hover,
        Self::Selected,
        Self::OnSelected,
        Self::Focus,
        Self::Success,
        Self::Warning,
        Self::Error,
    ];

    /// Returns the configuration name of this token.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Background => "background",
            Self::Panel => "panel",
            Self::PanelHover => "panel-hover",
            Self::PanelActive => "panel-active",
            Self::Header => "header",
            Self::HeaderActive => "header-active",
            Self::Footer => "footer",
            Self::Border => "border",
            Self::Text => "text",
            Self::Muted => "muted",
            Self::CodeText => "code-text",
            Self::Accent => "accent",
            Self::OnAccent => "on-accent",
            Self::Hover => "hover",
            Self::Selected => "selected",
            Self::OnSelected => "on-selected",
            Self::Focus => "focus",
            Self::Success => "success",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

impl std::fmt::Display for ThemeToken {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// An error returned when parsing a [`ThemeToken`] name.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("unknown theme token `{name}`")]
pub struct ThemeTokenParseError {
    name: String,
}

impl ThemeTokenParseError {
    /// Returns the unknown token name.
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl std::str::FromStr for ThemeToken {
    type Err = ThemeTokenParseError;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        match name {
            "background" => Ok(Self::Background),
            "panel" => Ok(Self::Panel),
            "panel-hover" => Ok(Self::PanelHover),
            "panel-active" => Ok(Self::PanelActive),
            "header" => Ok(Self::Header),
            "header-active" => Ok(Self::HeaderActive),
            "footer" => Ok(Self::Footer),
            "border" => Ok(Self::Border),
            "text" => Ok(Self::Text),
            "muted" => Ok(Self::Muted),
            "code-text" => Ok(Self::CodeText),
            "accent" => Ok(Self::Accent),
            "on-accent" => Ok(Self::OnAccent),
            "hover" => Ok(Self::Hover),
            "selected" => Ok(Self::Selected),
            "on-selected" => Ok(Self::OnSelected),
            "focus" => Ok(Self::Focus),
            "success" => Ok(Self::Success),
            "warning" => Ok(Self::Warning),
            "error" => Ok(Self::Error),
            _ => Err(ThemeTokenParseError {
                name: name.to_owned(),
            }),
        }
    }
}

/// Shared component dimensions in logical pixels, independent of color scheme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Metrics {
    /// Horizontal and vertical spacing unit.
    pub gap: u16,
    /// Horizontal content inset.
    pub inset: u16,
    /// Control height.
    pub height: u16,
    /// Standard corner radius.
    pub radius: u16,
    /// Base text size.
    pub body: u16,
    /// Text line box.
    pub line: u16,
    /// Duration of opt-in motion in milliseconds. Zero requests reduced motion.
    pub motion_ms: u16,
}
impl Metrics {
    /// Standard density.
    pub const REGULAR: Self = Self {
        gap: 8,
        inset: 14,
        height: 36,
        radius: 8,
        body: 14,
        line: 20,
        motion_ms: 140,
    };
    /// Smaller controls for information-dense surfaces.
    pub const COMPACT: Self = Self {
        gap: 6,
        inset: 10,
        height: 28,
        radius: 5,
        body: 13,
        line: 18,
        motion_ms: 110,
    };
}

/// A semantic color palette.
///
/// All fields are opaque [`Color`] values. The mode and contrast level are
/// private so the palette cannot drift from its reported variants; use
/// [`Theme::mode`], [`Theme::contrast`], [`Theme::set_mode`],
/// [`Theme::with_contrast`], or [`Theme::toggle`] to change them.
///
/// The colors are public so an application can brand them directly. A
/// palette branded that way can break the contrast floor of its contrast
/// level, and [`Theme::contrast_violations`] reports the requirements it
/// breaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub struct Theme {
    /// Geometry, motion and typography preserved across palette changes.
    pub metrics: Metrics,
    mode: ThemeMode,
    contrast: ThemeContrast,
    /// The canvas behind every panel.
    pub background: Color,
    /// The base surface of a pane or card.
    pub panel: Color,
    /// A pane surface under the pointer but not active.
    pub panel_hover: Color,
    /// The surface of the active pane.
    pub panel_active: Color,
    /// Inactive tab and pane headers.
    pub header: Color,
    /// Active tab and pane headers.
    pub header_active: Color,
    /// The status bar or footer strip.
    pub footer: Color,
    /// Separators and inactive outlines.
    pub border: Color,
    /// Primary text.
    pub text: Color,
    /// Secondary and disabled text.
    pub muted: Color,
    /// Editor and terminal text.
    pub code_text: Color,
    /// Selection, focus, and active-indicator fill.
    pub accent: Color,
    /// Text and icons drawn on [`Theme::accent`].
    pub on_accent: Color,
    /// A row or tab under the pointer.
    pub hover: Color,
    /// A selected row or item.
    pub selected: Color,
    /// Text drawn on [`Theme::selected`].
    pub on_selected: Color,
    /// A row or item with keyboard focus.
    pub focus: Color,
    /// Successful status text.
    pub success: Color,
    /// Warning status text.
    pub warning: Color,
    /// Error status text.
    pub error: Color,
}

impl Theme {
    /// Returns the default dark palette.
    pub const fn dark() -> Self {
        Self {
            mode: ThemeMode::Dark,
            metrics: Metrics::REGULAR,
            contrast: ThemeContrast::Normal,
            background: Color::rgb(15, 17, 21),
            panel: Color::rgb(22, 25, 31),
            panel_hover: Color::rgb(29, 33, 41),
            panel_active: Color::rgb(26, 30, 37),
            header: Color::rgb(19, 22, 27),
            header_active: Color::rgb(32, 38, 48),
            footer: Color::rgb(18, 21, 26),
            border: Color::rgb(45, 51, 62),
            text: Color::rgb(228, 233, 241),
            muted: Color::rgb(139, 148, 163),
            code_text: Color::rgb(206, 214, 226),
            accent: Color::rgb(45, 110, 190),
            on_accent: Color::WHITE,
            hover: Color::rgb(38, 44, 55),
            selected: Color::rgb(36, 54, 82),
            on_selected: Color::WHITE,
            focus: Color::rgb(30, 45, 66),
            success: Color::rgb(126, 200, 160),
            warning: Color::rgb(240, 190, 90),
            error: Color::rgb(235, 110, 110),
        }
    }

    /// Returns a light palette.
    pub const fn light() -> Self {
        Self {
            mode: ThemeMode::Light,
            metrics: Metrics::REGULAR,
            contrast: ThemeContrast::Normal,
            background: Color::rgb(247, 248, 250),
            panel: Color::rgb(255, 255, 255),
            panel_hover: Color::rgb(248, 250, 253),
            panel_active: Color::rgb(252, 253, 255),
            header: Color::rgb(240, 242, 246),
            header_active: Color::rgb(228, 234, 244),
            footer: Color::rgb(243, 245, 248),
            border: Color::rgb(210, 216, 226),
            text: Color::rgb(26, 32, 44),
            muted: Color::rgb(82, 92, 108),
            code_text: Color::rgb(45, 52, 64),
            accent: Color::rgb(34, 105, 200),
            on_accent: Color::WHITE,
            hover: Color::rgb(236, 240, 247),
            selected: Color::rgb(220, 233, 250),
            on_selected: Color::rgb(26, 32, 44),
            focus: Color::rgb(205, 225, 250),
            success: Color::rgb(25, 105, 65),
            warning: Color::rgb(135, 85, 0),
            error: Color::rgb(180, 45, 45),
        }
    }

    /// Returns a high-contrast dark palette.
    ///
    /// Text, secondary text, status text, and selection text meet WCAG AAA
    /// contrast against every surface role, and boundaries meet the WCAG
    /// non-text contrast minimum.
    pub const fn high_contrast(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self {
                mode: ThemeMode::Dark,
                metrics: Metrics::REGULAR,
                contrast: ThemeContrast::High,
                background: Color::rgb(0, 0, 0),
                panel: Color::rgb(8, 8, 8),
                panel_hover: Color::rgb(20, 20, 20),
                panel_active: Color::rgb(16, 16, 16),
                header: Color::rgb(4, 4, 4),
                header_active: Color::rgb(28, 28, 28),
                footer: Color::rgb(4, 4, 4),
                border: Color::rgb(110, 110, 110),
                text: Color::WHITE,
                muted: Color::rgb(190, 190, 190),
                code_text: Color::WHITE,
                accent: Color::rgb(0, 108, 238),
                on_accent: Color::WHITE,
                hover: Color::rgb(30, 30, 30),
                selected: Color::rgb(0, 60, 120),
                on_selected: Color::WHITE,
                focus: Color::rgb(40, 40, 40),
                success: Color::rgb(120, 255, 180),
                warning: Color::rgb(255, 220, 120),
                error: Color::rgb(255, 150, 150),
            },
            ThemeMode::Light => Self {
                mode: ThemeMode::Light,
                metrics: Metrics::REGULAR,
                contrast: ThemeContrast::High,
                background: Color::WHITE,
                panel: Color::WHITE,
                panel_hover: Color::rgb(245, 245, 245),
                panel_active: Color::rgb(250, 250, 250),
                header: Color::rgb(235, 235, 235),
                header_active: Color::rgb(220, 220, 220),
                footer: Color::rgb(245, 245, 245),
                border: Color::rgb(60, 60, 60),
                text: Color::BLACK,
                muted: Color::rgb(45, 45, 45),
                code_text: Color::BLACK,
                accent: Color::rgb(0, 60, 180),
                on_accent: Color::WHITE,
                hover: Color::rgb(230, 230, 230),
                selected: Color::rgb(0, 60, 150),
                on_selected: Color::WHITE,
                focus: Color::rgb(255, 235, 120),
                success: Color::rgb(0, 75, 30),
                warning: Color::rgb(100, 55, 0),
                error: Color::rgb(135, 0, 0),
            },
        }
    }

    /// Returns the palette for `mode` at normal contrast.
    pub const fn new(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self::dark(),
            ThemeMode::Light => Self::light(),
        }
    }

    /// Returns the palette for `mode` at `contrast`.
    pub const fn new_with_contrast(mode: ThemeMode, contrast: ThemeContrast) -> Self {
        match contrast {
            ThemeContrast::Normal => Self::new(mode),
            ThemeContrast::High => Self::high_contrast(mode),
        }
    }

    /// Returns the palette mode.
    pub const fn mode(self) -> ThemeMode {
        self.mode
    }

    /// Returns the palette contrast level.
    pub const fn contrast(self) -> ThemeContrast {
        self.contrast
    }

    /// Reads a semantic token.
    pub const fn color(self, token: ThemeToken) -> Color {
        match token {
            ThemeToken::Background => self.background,
            ThemeToken::Panel => self.panel,
            ThemeToken::PanelHover => self.panel_hover,
            ThemeToken::PanelActive => self.panel_active,
            ThemeToken::Header => self.header,
            ThemeToken::HeaderActive => self.header_active,
            ThemeToken::Footer => self.footer,
            ThemeToken::Border => self.border,
            ThemeToken::Text => self.text,
            ThemeToken::Muted => self.muted,
            ThemeToken::CodeText => self.code_text,
            ThemeToken::Accent => self.accent,
            ThemeToken::OnAccent => self.on_accent,
            ThemeToken::Hover => self.hover,
            ThemeToken::Selected => self.selected,
            ThemeToken::OnSelected => self.on_selected,
            ThemeToken::Focus => self.focus,
            ThemeToken::Success => self.success,
            ThemeToken::Warning => self.warning,
            ThemeToken::Error => self.error,
        }
    }

    /// Writes a semantic token.
    pub fn set_color(&mut self, token: ThemeToken, color: Color) {
        match token {
            ThemeToken::Background => self.background = color,
            ThemeToken::Panel => self.panel = color,
            ThemeToken::PanelHover => self.panel_hover = color,
            ThemeToken::PanelActive => self.panel_active = color,
            ThemeToken::Header => self.header = color,
            ThemeToken::HeaderActive => self.header_active = color,
            ThemeToken::Footer => self.footer = color,
            ThemeToken::Border => self.border = color,
            ThemeToken::Text => self.text = color,
            ThemeToken::Muted => self.muted = color,
            ThemeToken::CodeText => self.code_text = color,
            ThemeToken::Accent => self.accent = color,
            ThemeToken::OnAccent => self.on_accent = color,
            ThemeToken::Hover => self.hover = color,
            ThemeToken::Selected => self.selected = color,
            ThemeToken::OnSelected => self.on_selected = color,
            ThemeToken::Focus => self.focus = color,
            ThemeToken::Success => self.success = color,
            ThemeToken::Warning => self.warning = color,
            ThemeToken::Error => self.error = color,
        }
    }

    /// Applies a sparse token patch.
    ///
    /// The patch is not checked against the contrast requirements; see
    /// [`ThemePatch::apply`].
    #[cfg(feature = "config")]
    pub fn with_patch(mut self, patch: &ThemePatch) -> Self {
        patch.apply(&mut self);
        self
    }

    /// Applies a sparse token patch when the result keeps the contrast floor.
    ///
    /// # Errors
    ///
    /// Returns [`crate::ThemeConfigError::LowContrast`] when the patched
    /// palette breaks a contrast requirement.
    #[cfg(feature = "config")]
    pub fn with_patch_checked(
        mut self,
        patch: &ThemePatch,
    ) -> Result<Self, crate::ThemeConfigError> {
        patch.apply_checked(&mut self)?;
        Ok(self)
    }

    /// Replaces every token with the palette for `mode` at the current
    /// contrast level.
    ///
    /// This discards field-level brand overrides.
    pub fn set_mode(&mut self, mode: ThemeMode) {
        *self = Self {
            metrics: self.metrics,
            ..Self::new_with_contrast(mode, self.contrast)
        };
    }

    /// Replaces every token with the palette for `contrast` in the current
    /// mode.
    ///
    /// This discards field-level brand overrides.
    pub fn set_contrast(&mut self, contrast: ThemeContrast) {
        *self = Self {
            metrics: self.metrics,
            ..Self::new_with_contrast(self.mode, contrast)
        };
    }

    /// Replaces the palette with the other mode.
    ///
    /// This discards field-level brand overrides and preserves the contrast
    /// level.
    pub fn toggle(&mut self) {
        self.set_mode(self.mode.toggle());
    }

    /// Returns this theme with all tokens replaced by the palette for `mode`
    /// at the current contrast level.
    pub fn with_mode(mut self, mode: ThemeMode) -> Self {
        self.set_mode(mode);
        self
    }

    /// Returns this theme with all tokens replaced by the palette for
    /// `contrast`.
    pub fn with_contrast(mut self, contrast: ThemeContrast) -> Self {
        self.set_contrast(contrast);
        self
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::dark()
    }
}

impl From<ThemeMode> for Theme {
    fn from(mode: ThemeMode) -> Self {
        Self::new(mode)
    }
}

#[cfg(test)]
mod tests {
    use super::ThemeToken;

    /// The declaration index of a token.
    ///
    /// The match has no wildcard arm, so a new variant makes this fail to
    /// compile until it is given an index here. That is the gate that keeps
    /// [`ThemeToken::ALL`] complete: a variant that is not indexed cannot be
    /// reported as missing from the array.
    fn index_of(token: ThemeToken) -> usize {
        match token {
            ThemeToken::Background => 0,
            ThemeToken::Panel => 1,
            ThemeToken::PanelHover => 2,
            ThemeToken::PanelActive => 3,
            ThemeToken::Header => 4,
            ThemeToken::HeaderActive => 5,
            ThemeToken::Footer => 6,
            ThemeToken::Border => 7,
            ThemeToken::Text => 8,
            ThemeToken::Muted => 9,
            ThemeToken::CodeText => 10,
            ThemeToken::Accent => 11,
            ThemeToken::OnAccent => 12,
            ThemeToken::Hover => 13,
            ThemeToken::Selected => 14,
            ThemeToken::OnSelected => 15,
            ThemeToken::Focus => 16,
            ThemeToken::Success => 17,
            ThemeToken::Warning => 18,
            ThemeToken::Error => 19,
        }
    }

    /// The number of variants, which must match the length of
    /// [`ThemeToken::ALL`].
    const VARIANTS: usize = 20;

    #[test]
    fn all_lists_every_variant_exactly_once() {
        assert_eq!(
            ThemeToken::ALL.len(),
            VARIANTS,
            "ThemeToken::ALL and the variant count must agree"
        );

        let mut seen = [false; VARIANTS];
        for token in ThemeToken::ALL {
            let index = index_of(token);
            assert!(index < VARIANTS, "`{}` has no index", token.as_str());
            assert!(
                !seen[index],
                "`{}` is listed more than once in ThemeToken::ALL",
                token.as_str()
            );
            seen[index] = true;
        }
        assert!(
            seen.iter().all(|seen| *seen),
            "ThemeToken::ALL must list every variant; a missing variant leaves an index uncovered"
        );
    }
}
