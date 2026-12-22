//! Contrast requirements for theme palettes.
//!
//! The factory palettes promise a contrast floor: normal text at least at
//! WCAG AA against every surface, high-contrast palettes at AAA where the
//! role allows it, and non-text roles at the WCAG non-text minimum. A patch
//! can break that promise, so the requirements are public and every palette
//! can be checked. The `config` feature adds a checked apply that rejects a
//! patch that would break it instead of applying it.

use meneau_core::Color;

use crate::{Theme, ThemeContrast, ThemeToken};

/// The WCAG AA minimum contrast ratio for normal text.
pub const TEXT_CONTRAST_AA: f32 = 4.5;
/// The WCAG AAA minimum contrast ratio for normal text.
pub const TEXT_CONTRAST_AAA: f32 = 7.0;
/// The WCAG minimum contrast ratio for large text and non-text roles.
pub const NON_TEXT_CONTRAST: f32 = 3.0;

/// The roles that carry text.
const TEXT_ROLES: [ThemeToken; 6] = [
    ThemeToken::Text,
    ThemeToken::Muted,
    ThemeToken::CodeText,
    ThemeToken::Success,
    ThemeToken::Warning,
    ThemeToken::Error,
];

/// The roles that paint a surface behind text.
const SURFACE_ROLES: [ThemeToken; 9] = [
    ThemeToken::Background,
    ThemeToken::Panel,
    ThemeToken::PanelHover,
    ThemeToken::PanelActive,
    ThemeToken::Header,
    ThemeToken::HeaderActive,
    ThemeToken::Footer,
    ThemeToken::Hover,
    ThemeToken::Focus,
];

/// One contrast requirement between two theme roles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContrastRequirement {
    /// The role that carries the text or the boundary.
    pub foreground: ThemeToken,
    /// The role behind it.
    pub background: ThemeToken,
    /// The smallest contrast ratio that satisfies the requirement.
    pub minimum: f32,
}

/// A requirement a palette does not meet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContrastViolation {
    /// The role that carries the text or the boundary.
    pub foreground: ThemeToken,
    /// The role behind it.
    pub background: ThemeToken,
    /// The smallest contrast ratio that satisfies the requirement.
    pub minimum: f32,
    /// The contrast ratio the palette actually has.
    pub ratio: f32,
}

/// Returns the requirements a palette at `contrast` has to meet.
///
/// The requirements are the promise the factory palettes keep. A patched
/// palette only keeps them if its colors still satisfy the list.
pub fn contrast_requirements(contrast: ThemeContrast) -> Vec<ContrastRequirement> {
    let text_minimum = match contrast {
        ThemeContrast::Normal => TEXT_CONTRAST_AA,
        ThemeContrast::High => TEXT_CONTRAST_AAA,
    };
    let mut requirements = Vec::new();
    for foreground in TEXT_ROLES {
        for background in SURFACE_ROLES {
            requirements.push(ContrastRequirement {
                foreground,
                background,
                minimum: text_minimum,
            });
        }
    }
    // Text on a filled role keeps the AA floor in every contrast level: the
    // accent fill is a brand color, so raising it to AAA would reject
    // ordinary palettes.
    requirements.push(ContrastRequirement {
        foreground: ThemeToken::OnAccent,
        background: ThemeToken::Accent,
        minimum: TEXT_CONTRAST_AA,
    });
    requirements.push(ContrastRequirement {
        foreground: ThemeToken::OnSelected,
        background: ThemeToken::Selected,
        minimum: text_minimum,
    });
    requirements.push(ContrastRequirement {
        foreground: ThemeToken::Accent,
        background: ThemeToken::Background,
        minimum: NON_TEXT_CONTRAST,
    });
    requirements.push(ContrastRequirement {
        foreground: ThemeToken::Accent,
        background: ThemeToken::Panel,
        minimum: NON_TEXT_CONTRAST,
    });
    if contrast == ThemeContrast::High {
        // Boundaries only promise the non-text minimum in the high-contrast
        // palette; the standard palette draws them as separators.
        requirements.push(ContrastRequirement {
            foreground: ThemeToken::Border,
            background: ThemeToken::Background,
            minimum: NON_TEXT_CONTRAST,
        });
        requirements.push(ContrastRequirement {
            foreground: ThemeToken::Border,
            background: ThemeToken::Panel,
            minimum: NON_TEXT_CONTRAST,
        });
    }
    requirements
}

impl Theme {
    /// Returns the contrast requirements this palette does not meet.
    ///
    /// An empty result means the palette keeps the promise of its contrast
    /// level. A patch that breaks it shows up here.
    pub fn contrast_violations(&self) -> Vec<ContrastViolation> {
        contrast_requirements(self.contrast())
            .into_iter()
            .filter_map(|requirement| {
                let raw_bg = self.color(requirement.background);
                let effective_bg = if raw_bg.a < 255 {
                    composite_over(raw_bg, self.background)
                } else {
                    raw_bg
                };
                let effective_fg = composite_over(self.color(requirement.foreground), effective_bg);
                let ratio = effective_fg.contrast_ratio(effective_bg);
                // The epsilon keeps a ratio that rounds to the minimum from
                // failing the check.
                (ratio + 0.001 < requirement.minimum).then_some(ContrastViolation {
                    foreground: requirement.foreground,
                    background: requirement.background,
                    minimum: requirement.minimum,
                    ratio,
                })
            })
            .collect()
    }
}

/// Alpha-composites `fg` over opaque `bg` in sRGB so translucent foregrounds
/// are evaluated at their actual rendered contrast rather than ignoring alpha.
fn composite_over(fg: Color, bg: Color) -> Color {
    if fg.a == 255 {
        return fg;
    }
    if fg.a == 0 {
        return bg.with_alpha(255);
    }
    let alpha = f32::from(fg.a) / 255.0;
    let inv = 1.0 - alpha;
    let blend = |f: u8, b: u8| -> u8 {
        (f32::from(f) * alpha + f32::from(b) * inv)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color::rgb(blend(fg.r, bg.r), blend(fg.g, bg.g), blend(fg.b, bg.b))
}
