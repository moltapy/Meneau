//! Typed logical and physical coordinate units plus per-corner radii.
//!
//! Meneau separates logical UI coordinates ([`Pixels`]) from framebuffer
//! coordinates ([`ScaledPixels`] and [`DevicePixels`]). Layout, styling,
//! element geometry, hit testing, and text sizes operate in logical
//! [`Pixels`]; the window and rendering layers multiply by `scale_factor` at
//! the platform and rasterization boundaries.
//!
//! The newtypes are available for boundary code and are not enforced: the
//! geometry types ([`crate::Rect`], [`crate::Point`], [`crate::Size`]) carry
//! raw `f32`, so nothing at compile time stops a value from being scaled
//! twice. The window host converts once, at its own boundary.

use std::ops::{Add, AddAssign, Div, DivAssign, Mul, MulAssign, Neg, Sub, SubAssign};

use crate::geometry::Size;
use crate::style::QuarterTurn;

/// Logical UI pixels (density-independent coordinates).
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
#[must_use]
pub struct Pixels(pub f32);

/// Fractional physical pixels (`logical * scale_factor`).
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
pub struct ScaledPixels(pub f32);

/// Integer physical framebuffer pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DevicePixels(pub i32);

/// Integer desktop coordinates in the OS logical workspace. Origins may be negative.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DesktopPoint(pub i32, pub i32);

/// Logical point measured in UI pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LogicalPoint(pub Pixels, pub Pixels);
impl LogicalPoint {
    /// Rounds once at the framebuffer boundary.
    pub fn to_device(self, scale: f32) -> DevicePoint {
        DevicePoint(self.0.to_device(scale), self.1.to_device(scale))
    }
}
impl From<LogicalPoint> for crate::Point {
    fn from(p: LogicalPoint) -> Self {
        Self::new(p.0.get(), p.1.get())
    }
}

/// Physical location in a window's framebuffer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DevicePoint(pub DevicePixels, pub DevicePixels);
impl DevicePoint {
    /// Converts both axes using the effective OS and application scale.
    pub fn to_logical(self, scale: f32) -> LogicalPoint {
        LogicalPoint(self.0.to_logical(scale), self.1.to_logical(scale))
    }
}
/// Integer framebuffer rectangle, used for IME candidate placement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeviceRect {
    /// Physical upper left.
    pub origin: DevicePoint,
    /// Physical width.
    pub width: DevicePixels,
    /// Physical height.
    pub height: DevicePixels,
}
impl DeviceRect {
    /// Converts a logical box at the specified effective scale.
    pub fn from_logical(rect: crate::Rect, scale: f32) -> Self {
        // Round shared edges identically even at fractional DPI.
        let origin = LogicalPoint(px(rect.x), px(rect.y)).to_device(scale);
        let DevicePoint(left, top) = origin;
        let right = px(rect.right()).to_device(scale);
        let bottom = px(rect.bottom()).to_device(scale);
        Self {
            origin,
            width: DevicePixels(right.0.saturating_sub(left.0)),
            height: DevicePixels(bottom.0.saturating_sub(top.0)),
        }
    }
}

/// Platform input before conversion to UI coordinates. Pointer coordinates
/// are fractional device pixels. Scroll distances are OS logical pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowInput(crate::InputEvent);
impl WindowInput {
    /// Wraps input at the native window boundary.
    pub fn from_platform(event: crate::InputEvent) -> Self {
        Self(event)
    }
    /// Inspect a native event without transferring ownership.
    pub fn as_platform(&self) -> &crate::InputEvent {
        &self.0
    }
    /// Raw input for hosts rendering directly in framebuffer coordinates.
    pub fn into_platform(self) -> crate::InputEvent {
        self.0
    }
    /// Converts native positions and OS logical scroll deltas to UI units.
    pub fn into_logical(mut self, os: f32, app: f32) -> crate::InputEvent {
        use crate::{InputEvent, PointerEvent, ScrollDelta};
        let scale = sanitize_scale(os) * sanitize_scale(app);
        match &mut self.0 {
            InputEvent::Pointer(
                PointerEvent::Moved { position, .. }
                | PointerEvent::Pressed { position, .. }
                | PointerEvent::Released { position, .. },
            ) => {
                *position = LogicalPoint(
                    ScaledPixels(position.x).to_logical(scale),
                    ScaledPixels(position.y).to_logical(scale),
                )
                .into();
            }
            InputEvent::Scroll(ScrollDelta::Pixels { x, y }) => {
                *x /= sanitize_scale(app);
                *y /= sanitize_scale(app);
            }
            _ => {}
        }
        self.0
    }
}

/// Shorthand constructor for logical [`Pixels`].
pub const fn px(value: f32) -> Pixels {
    Pixels(value)
}

/// Extension trait for writing `12.0.px()` or `12.px()`.
pub trait PixelsExt {
    /// Converts `self` into logical [`Pixels`].
    fn px(self) -> Pixels;
}

impl PixelsExt for f32 {
    fn px(self) -> Pixels {
        Pixels(self)
    }
}

impl PixelsExt for f64 {
    fn px(self) -> Pixels {
        Pixels(self as f32)
    }
}

impl PixelsExt for i32 {
    fn px(self) -> Pixels {
        Pixels(self as f32)
    }
}

impl PixelsExt for u32 {
    fn px(self) -> Pixels {
        Pixels(self as f32)
    }
}

impl Pixels {
    /// Zero logical pixels.
    pub const ZERO: Self = Self(0.0);

    /// Returns the raw `f32` value.
    pub const fn get(self) -> f32 {
        self.0
    }

    /// Converts logical pixels into fractional physical [`ScaledPixels`].
    pub fn scale(self, factor: f32) -> ScaledPixels {
        ScaledPixels(self.0 * sanitize_scale(factor))
    }

    /// Converts logical pixels into rounded integer [`DevicePixels`].
    pub fn to_device(self, factor: f32) -> DevicePixels {
        self.scale(factor).round()
    }

    /// Clamps negative or non-finite values to zero.
    pub fn non_negative(self) -> Self {
        if self.0.is_finite() && self.0 > 0.0 {
            self
        } else {
            Self::ZERO
        }
    }
}

impl ScaledPixels {
    /// Zero scaled pixels.
    pub const ZERO: Self = Self(0.0);

    /// Returns the raw `f32` value.
    pub const fn get(self) -> f32 {
        self.0
    }

    /// Converts back into logical [`Pixels`] using `factor`.
    pub fn to_logical(self, factor: f32) -> Pixels {
        Pixels(self.0 / sanitize_scale(factor))
    }

    /// Rounds to the nearest integer [`DevicePixels`].
    pub fn round(self) -> DevicePixels {
        if self.0.is_finite() {
            DevicePixels(self.0.round() as i32)
        } else {
            DevicePixels(0)
        }
    }

    /// Floors to integer [`DevicePixels`].
    pub fn floor(self) -> DevicePixels {
        if self.0.is_finite() {
            DevicePixels(self.0.floor() as i32)
        } else {
            DevicePixels(0)
        }
    }

    /// Ceils to integer [`DevicePixels`].
    pub fn ceil(self) -> DevicePixels {
        if self.0.is_finite() {
            DevicePixels(self.0.ceil() as i32)
        } else {
            DevicePixels(0)
        }
    }
}

impl DevicePixels {
    /// Zero device pixels.
    pub const ZERO: Self = Self(0);

    /// Returns the raw `i32` value.
    pub const fn get(self) -> i32 {
        self.0
    }

    /// Converts physical device pixels into logical [`Pixels`].
    pub fn to_logical(self, factor: f32) -> Pixels {
        Pixels(self.0 as f32 / sanitize_scale(factor))
    }
}

fn sanitize_scale(factor: f32) -> f32 {
    if factor.is_finite() && factor > 0.0 {
        factor
    } else {
        1.0
    }
}

impl From<f32> for Pixels {
    fn from(value: f32) -> Self {
        Self(value)
    }
}

impl From<Pixels> for f32 {
    fn from(value: Pixels) -> Self {
        value.0
    }
}

impl Add for Pixels {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self(self.0 + rhs.0)
    }
}

impl AddAssign for Pixels {
    fn add_assign(&mut self, rhs: Self) {
        self.0 += rhs.0;
    }
}

impl Sub for Pixels {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self(self.0 - rhs.0)
    }
}

impl SubAssign for Pixels {
    fn sub_assign(&mut self, rhs: Self) {
        self.0 -= rhs.0;
    }
}

impl Mul<f32> for Pixels {
    type Output = Self;
    fn mul(self, rhs: f32) -> Self {
        Self(self.0 * rhs)
    }
}

impl MulAssign<f32> for Pixels {
    fn mul_assign(&mut self, rhs: f32) {
        self.0 *= rhs;
    }
}

impl Div<f32> for Pixels {
    type Output = Self;
    fn div(self, rhs: f32) -> Self {
        Self(self.0 / rhs)
    }
}

impl DivAssign<f32> for Pixels {
    fn div_assign(&mut self, rhs: f32) {
        self.0 /= rhs;
    }
}

impl Neg for Pixels {
    type Output = Self;
    fn neg(self) -> Self {
        Self(-self.0)
    }
}

/// Per-corner border or clip radii in clockwise order starting at top-left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[must_use]
pub struct Corners {
    /// Top-left corner radius.
    pub top_left: f32,
    /// Top-right corner radius.
    pub top_right: f32,
    /// Bottom-right corner radius.
    pub bottom_right: f32,
    /// Bottom-left corner radius.
    pub bottom_left: f32,
}

impl Corners {
    /// Square corners (all radii zero).
    pub const ZERO: Self = Self::all(0.0);

    /// Uniform radius on all four corners.
    pub const fn all(radius: f32) -> Self {
        Self {
            top_left: radius,
            top_right: radius,
            bottom_right: radius,
            bottom_left: radius,
        }
    }

    /// Explicit radii in CSS clockwise order: top-left, top-right,
    /// bottom-right, bottom-left.
    pub const fn new(top_left: f32, top_right: f32, bottom_right: f32, bottom_left: f32) -> Self {
        Self {
            top_left,
            top_right,
            bottom_right,
            bottom_left,
        }
    }

    /// Rounds only the top two corners.
    pub const fn top(radius: f32) -> Self {
        Self::new(radius, radius, 0.0, 0.0)
    }

    /// Rounds only the bottom two corners.
    pub const fn bottom(radius: f32) -> Self {
        Self::new(0.0, 0.0, radius, radius)
    }

    /// Rounds only the left two corners.
    pub const fn left(radius: f32) -> Self {
        Self::new(radius, 0.0, 0.0, radius)
    }

    /// Rounds only the right two corners.
    pub const fn right(radius: f32) -> Self {
        Self::new(0.0, radius, radius, 0.0)
    }

    /// Returns `true` when every corner radius is zero or non-positive.
    pub fn is_zero(self) -> bool {
        let s = self.sanitized();
        s.top_left == 0.0 && s.top_right == 0.0 && s.bottom_right == 0.0 && s.bottom_left == 0.0
    }

    /// Returns the uniform radius if all four corners match within `1e-4`.
    pub fn uniform_radius(self) -> Option<f32> {
        let s = self.sanitized();
        if (s.top_left - s.top_right).abs() < 1e-4
            && (s.top_left - s.bottom_right).abs() < 1e-4
            && (s.top_left - s.bottom_left).abs() < 1e-4
        {
            Some(s.top_left)
        } else {
            None
        }
    }

    /// Replaces negative or non-finite components with `0.0`.
    pub fn sanitized(self) -> Self {
        let clean = |v: f32| if v.is_finite() && v > 0.0 { v } else { 0.0 };
        Self {
            top_left: clean(self.top_left),
            top_right: clean(self.top_right),
            bottom_right: clean(self.bottom_right),
            bottom_left: clean(self.bottom_left),
        }
    }

    /// Clamps corners according to CSS border-radius overlap rules for `size`.
    pub fn clamped(self, size: Size) -> Self {
        let s = self.sanitized();
        if !size.width.is_finite()
            || !size.height.is_finite()
            || size.width <= 0.0
            || size.height <= 0.0
        {
            return Self::ZERO;
        }
        let mut factor = 1.0_f32;
        for (sum, limit) in [
            (s.top_left + s.top_right, size.width),
            (s.bottom_left + s.bottom_right, size.width),
            (s.top_left + s.bottom_left, size.height),
            (s.top_right + s.bottom_right, size.height),
        ] {
            if sum > limit && sum > 0.0 {
                factor = factor.min(limit / sum);
            }
        }
        s.scale(factor)
    }

    /// Scales all four radii by `factor`.
    pub fn scale(self, factor: f32) -> Self {
        let f = if factor.is_finite() && factor > 0.0 {
            factor
        } else {
            0.0
        };
        let s = self.sanitized();
        Self {
            top_left: s.top_left * f,
            top_right: s.top_right * f,
            bottom_right: s.bottom_right * f,
            bottom_left: s.bottom_left * f,
        }
    }

    /// Returns `[top_left, top_right, bottom_right, bottom_left]`.
    pub fn to_array(self) -> [f32; 4] {
        let s = self.sanitized();
        [s.top_left, s.top_right, s.bottom_right, s.bottom_left]
    }

    /// Mirrors corner radii horizontally.
    pub const fn mirror_x(self) -> Self {
        Self {
            top_left: self.top_right,
            top_right: self.top_left,
            bottom_right: self.bottom_left,
            bottom_left: self.bottom_right,
        }
    }

    /// Mirrors corner radii vertically.
    pub const fn mirror_y(self) -> Self {
        Self {
            top_left: self.bottom_left,
            top_right: self.bottom_right,
            bottom_right: self.top_right,
            bottom_left: self.top_left,
        }
    }

    /// Rotates corner radii clockwise by `turns`.
    pub const fn rotate_quarter_turns(self, turns: QuarterTurn) -> Self {
        match turns {
            QuarterTurn::None => self,
            QuarterTurn::Clockwise90 => Self {
                top_left: self.bottom_left,
                top_right: self.top_left,
                bottom_right: self.top_right,
                bottom_left: self.bottom_right,
            },
            QuarterTurn::Clockwise180 => Self {
                top_left: self.bottom_right,
                top_right: self.bottom_left,
                bottom_right: self.top_left,
                bottom_left: self.top_right,
            },
            QuarterTurn::Clockwise270 => Self {
                top_left: self.top_right,
                top_right: self.bottom_right,
                bottom_right: self.bottom_left,
                bottom_left: self.top_left,
            },
        }
    }
}

impl From<f32> for Corners {
    fn from(radius: f32) -> Self {
        Self::all(radius)
    }
}

impl From<Pixels> for Corners {
    fn from(radius: Pixels) -> Self {
        Self::all(radius.0)
    }
}

impl From<[f32; 4]> for Corners {
    fn from([tl, tr, br, bl]: [f32; 4]) -> Self {
        Self::new(tl, tr, br, bl)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adjacent_device_rects_share_edges_at_fractional_dpi() {
        for scale in [1.25, 1.5] {
            let a = DeviceRect::from_logical(crate::Rect::new(1., 1., 1., 1.), scale);
            let b = DeviceRect::from_logical(crate::Rect::new(2., 2., 1., 1.), scale);
            let DevicePoint(x, y) = a.origin;
            assert_eq!(
                DevicePoint(
                    DevicePixels(x.0 + a.width.0),
                    DevicePixels(y.0 + a.height.0)
                ),
                b.origin
            );
        }
    }

    #[test]
    fn logical_and_device_pixels_round_trip() {
        let logical = 16.0.px();
        let scaled = logical.scale(1.5);
        assert_eq!(scaled, ScaledPixels(24.0));
        assert_eq!(logical.to_device(1.5), DevicePixels(24));
        assert_eq!(DevicePixels(24).to_logical(1.5), px(16.0));
    }

    #[test]
    fn corners_clamp_proportionally_when_exceeding_box() {
        let clamped = Corners::new(30.0, 30.0, 0.0, 0.0).clamped(Size::new(30.0, 20.0));
        assert_eq!(clamped, Corners::new(15.0, 15.0, 0.0, 0.0));
    }

    #[test]
    fn corners_rotate_clockwise() {
        let c = Corners::new(1.0, 2.0, 3.0, 4.0);
        assert_eq!(
            c.rotate_quarter_turns(QuarterTurn::Clockwise90),
            Corners::new(4.0, 1.0, 2.0, 3.0)
        );
    }
}
