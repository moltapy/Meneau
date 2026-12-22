//! Color-vision deficiency simulation.
//!
//! The transforms use the Machado et al. (2009) full-severity matrices for
//! protanopia, deuteranopia, and tritanopia, evaluated in linear-light sRGB.
//! Achromatopsia uses the sRGB luminance coefficients. These are preview and
//! testing aids, not a replacement for a calibrated simulation or for testing
//! with users who have color-vision deficiencies.

use meneau_core::Color;

use crate::{Theme, ThemeToken};

/// A simulated color-vision deficiency.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
#[serde(rename_all = "kebab-case")]
pub enum ColorVision {
    /// Reduced sensitivity to red light.
    Protanopia,
    /// Reduced sensitivity to green light.
    Deuteranopia,
    /// Reduced sensitivity to blue light.
    Tritanopia,
    /// Total absence of chromatic vision.
    Achromatopsia,
}

impl ColorVision {
    /// Applies this deficiency to one color.
    ///
    /// Alpha is preserved. RGB channels are converted to linear light, passed
    /// through the deficiency matrix, clamped, and converted back to sRGB.
    pub fn simulate(self, color: Color) -> Color {
        let [red, green, blue] = [
            srgb_to_linear(color.r),
            srgb_to_linear(color.g),
            srgb_to_linear(color.b),
        ];
        let matrix = self.matrix();
        let simulated = [
            dot(matrix[0], [red, green, blue]),
            dot(matrix[1], [red, green, blue]),
            dot(matrix[2], [red, green, blue]),
        ];
        Color::rgba(
            linear_to_srgb(simulated[0]),
            linear_to_srgb(simulated[1]),
            linear_to_srgb(simulated[2]),
            color.a,
        )
    }

    const fn matrix(self) -> [[f32; 3]; 3] {
        match self {
            Self::Protanopia => [
                [0.152_286, 1.052_583, -0.204_868],
                [0.114_503, 0.786_281, 0.099_216],
                [-0.003_882, -0.048_116, 1.051_998],
            ],
            Self::Deuteranopia => [
                [0.367_322, 0.860_646, -0.227_968],
                [0.280_085, 0.672_501, 0.047_413],
                [-0.011_820, 0.042_940, 0.968_881],
            ],
            Self::Tritanopia => [
                [1.255_528, -0.076_749, -0.178_779],
                [-0.078_411, 0.930_809, 0.147_602],
                [0.004_733, 0.691_367, 0.303_900],
            ],
            Self::Achromatopsia => [
                [0.212_6, 0.715_2, 0.072_2],
                [0.212_6, 0.715_2, 0.072_2],
                [0.212_6, 0.715_2, 0.072_2],
            ],
        }
    }
}

impl Theme {
    /// Returns this palette with every token passed through `vision`.
    ///
    /// Mode, contrast, and alpha are preserved. Use this for previews and
    /// automated contrast checks; it does not alter layout or widget state.
    pub fn simulated(self, vision: ColorVision) -> Self {
        let mut result = self;
        for token in ThemeToken::ALL {
            result.set_color(token, vision.simulate(self.color(token)));
        }
        result
    }
}

fn dot(row: [f32; 3], rgb: [f32; 3]) -> f32 {
    row[0] * rgb[0] + row[1] * rgb[1] + row[2] * rgb[2]
}

fn srgb_to_linear(channel: u8) -> f32 {
    let channel = f32::from(channel) / 255.0;
    if channel <= 0.040_45 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(channel: f32) -> u8 {
    let channel = channel.clamp(0.0, 1.0);
    let encoded = if channel <= 0.003_130_8 {
        channel * 12.92
    } else {
        1.055 * channel.powf(1.0 / 2.4) - 0.055
    };
    (encoded * 255.0).round().clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::{linear_to_srgb, srgb_to_linear};

    #[test]
    fn srgb_transfer_round_trips() {
        for channel in [0_u8, 1, 12, 64, 128, 200, 254, 255] {
            assert_eq!(linear_to_srgb(srgb_to_linear(channel)), channel);
        }
    }
}
