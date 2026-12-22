//! Colors.

/// Converts an sRGB-encoded channel into linear light.
///
/// The value is a channel in `0.0..=1.0`. The result uses the transfer
/// function from the sRGB specification: the low range is expanded by
/// `1/12.92`, and the rest is raised to the power `2.4` after the
/// `0.055` offset.
///
/// Renderers blend in linear light when their target format is sRGB, so
/// they decode their colors with this function before they blend them.
#[must_use]
pub fn srgb_to_linear(value: f32) -> f32 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

/// Converts a linear-light channel into its sRGB encoding.
///
/// The value is a channel in `0.0..=1.0`. This is the inverse of
/// [`srgb_to_linear`], so encoding a decoded color returns the value it
/// came from, up to rounding.
#[must_use]
pub fn linear_to_srgb(value: f32) -> f32 {
    if value <= 0.0031308 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

/// An 8-bit RGBA color.
///
/// The channels are sRGB-encoded and the alpha channel is straight, not
/// premultiplied: a color with alpha 128 still carries the full color that
/// was authored. Renderers premultiply internally and report straight alpha
/// again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[must_use]
pub struct Color {
    /// Red channel.
    pub r: u8,
    /// Green channel.
    pub g: u8,
    /// Blue channel.
    pub b: u8,
    /// Alpha channel; `0` is transparent and `255` is opaque.
    pub a: u8,
}

impl Color {
    /// Fully transparent black.
    pub const TRANSPARENT: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };

    /// Opaque black.
    pub const BLACK: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };

    /// Opaque white.
    pub const WHITE: Self = Self {
        r: 255,
        g: 255,
        b: 255,
        a: 255,
    };

    /// Creates an opaque color.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// Creates a color with an explicit alpha channel.
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Returns the same color with a different alpha channel.
    pub const fn with_alpha(self, a: u8) -> Self {
        Self {
            r: self.r,
            g: self.g,
            b: self.b,
            a,
        }
    }

    /// Returns the channels as `[r, g, b, a]`.
    pub const fn rgba8(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a]
    }

    /// Returns the relative luminance of the RGB channels.
    ///
    /// The result is in `0.0..=1.0` and follows the WCAG 2 definition: each
    /// sRGB channel is linearized, then weighted by its perceptual
    /// coefficients. Alpha is ignored; use this with opaque colors such as
    /// theme tokens.
    pub fn relative_luminance(self) -> f32 {
        let channel = |value: u8| srgb_to_linear(f32::from(value) / 255.0);
        0.2126 * channel(self.r) + 0.7152 * channel(self.g) + 0.0722 * channel(self.b)
    }

    /// Returns the WCAG contrast ratio between two colors.
    ///
    /// The ratio is symmetric and ranges from `1.0` (identical luminance) to
    /// `21.0` (black against white). WCAG AA requires at least `4.5` for
    /// normal text and `3.0` for large text or non-text UI boundaries. Alpha
    /// is ignored; pass opaque colors.
    pub fn contrast_ratio(self, other: Self) -> f32 {
        let first = self.relative_luminance();
        let second = other.relative_luminance();
        (first.max(second) + 0.05) / (first.min(second) + 0.05)
    }
}

#[cfg(test)]
mod tests {
    use super::{linear_to_srgb, srgb_to_linear};

    #[test]
    fn the_transfer_function_round_trips() {
        for step in 0..=255u8 {
            let value = f32::from(step) / 255.0;
            let decoded = srgb_to_linear(value);
            let encoded = linear_to_srgb(decoded);
            assert!(
                (encoded - value).abs() < 0.002,
                "step {step}: {value} -> {decoded} -> {encoded}"
            );
        }
    }

    #[test]
    fn the_transfer_function_matches_the_srgb_specification() {
        assert!((srgb_to_linear(0.0) - 0.0).abs() < f32::EPSILON);
        assert!((srgb_to_linear(1.0) - 1.0).abs() < f32::EPSILON);
        // The low range is the linear segment of the transfer function.
        assert!((srgb_to_linear(0.04045) - 0.04045 / 12.92).abs() < 1e-6);
        // Mid gray is far darker in linear light than in the encoded space.
        let gray = srgb_to_linear(128.0 / 255.0);
        assert!((gray - 0.2158).abs() < 0.001, "gray = {gray}");
    }

    #[test]
    fn encoding_a_decoded_channel_returns_the_original() {
        assert!((linear_to_srgb(srgb_to_linear(0.5)) - 0.5).abs() < 1e-6);
        assert!((linear_to_srgb(srgb_to_linear(0.03)) - 0.03).abs() < 1e-6);
    }
}
