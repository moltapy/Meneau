//! Anchored popup placement.
//!
//! A popup is laid out at its natural size first, then translated relative to
//! an anchor rectangle. Placement is pure geometry: it never changes the
//! parent's layout. The window layer and applications use the same function to
//! keep context menus, tooltips, and popovers inside a viewport.

use crate::{Rect, Size};

/// The side of the anchor a popup prefers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[must_use]
pub enum PopupSide {
    /// Above the anchor.
    Top,
    /// Below the anchor.
    #[default]
    Bottom,
    /// Left of the anchor.
    Left,
    /// Right of the anchor.
    Right,
}

impl PopupSide {
    /// The opposite side.
    pub const fn opposite(self) -> Self {
        match self {
            Self::Top => Self::Bottom,
            Self::Bottom => Self::Top,
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

/// Alignment along the anchor's cross axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PopupAlign {
    /// Align leading edges.
    #[default]
    Start,
    /// Center the popup on the anchor.
    Center,
    /// Align trailing edges.
    End,
}

/// Preferred popup placement.
///
/// `offset` is the gap between the anchor and the popup. `margin` is the
/// minimum distance from the placement bounds. Non-finite and negative values
/// are treated as zero; margins larger than half the bounds are reduced so the
/// available area cannot invert.
#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use]
pub struct PopupPlacement {
    /// Preferred side.
    pub side: PopupSide,
    /// Cross-axis alignment.
    pub align: PopupAlign,
    /// Gap between the anchor and the popup.
    pub offset: f32,
    /// Minimum distance from the placement bounds.
    pub margin: f32,
}

impl PopupPlacement {
    /// The default placement: below the anchor, leading edges aligned, a
    /// 4-pixel gap, and an 8-pixel viewport margin.
    pub const DEFAULT: Self = Self {
        side: PopupSide::Bottom,
        align: PopupAlign::Start,
        offset: 4.0,
        margin: 8.0,
    };

    /// Creates a placement with the default offset and margin.
    pub const fn new(side: PopupSide, align: PopupAlign) -> Self {
        Self {
            side,
            align,
            ..Self::DEFAULT
        }
    }

    /// Sets the gap between the anchor and the popup.
    pub const fn with_offset(mut self, offset: f32) -> Self {
        self.offset = offset;
        self
    }

    /// Sets the minimum distance from the placement bounds.
    pub const fn with_margin(mut self, margin: f32) -> Self {
        self.margin = margin;
        self
    }
}

impl Default for PopupPlacement {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Anchor and bounds for one popup.
///
/// Both rectangles are in window coordinates. `anchor` may be a point (zero
/// width and height) for a context menu. `bounds` is the area the popup should
/// remain inside, usually the window or a scroll viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupSpec {
    /// The popup's anchor rectangle.
    pub anchor: Rect,
    /// The area placement must stay inside.
    pub bounds: Rect,
    /// Preferred placement.
    pub placement: PopupPlacement,
}

/// The resolved popup rectangle and the side actually used.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupGeometry {
    /// Border-box rectangle in window coordinates.
    pub rect: Rect,
    /// The side chosen after flipping for space.
    pub side: PopupSide,
}

/// Places a popup of `size` near `anchor`, inside `bounds`.
///
/// The preferred side is used when it fits. Otherwise the opposite side is
/// tried, then the side with more available space. The result is clamped to
/// the bounds after applying the placement margin. A popup larger than the
/// available area is pinned to the leading edge and may overflow the trailing
/// edge.
///
/// Returns `None` when the anchor, size, or bounds contain non-finite values,
/// or when the size or bounds have negative extents.
pub fn place_popup(
    anchor: Rect,
    size: Size,
    bounds: Rect,
    placement: PopupPlacement,
) -> Option<PopupGeometry> {
    if !finite_rect(anchor)
        || !finite_rect(bounds)
        || !size.width.is_finite()
        || !size.height.is_finite()
        || size.width < 0.0
        || size.height < 0.0
        || bounds.width < 0.0
        || bounds.height < 0.0
    {
        return None;
    }

    let offset = sanitize(placement.offset);
    let margin = sanitize(placement.margin)
        .min(bounds.width / 2.0)
        .min(bounds.height / 2.0);
    let inner = Rect::new(
        bounds.x + margin,
        bounds.y + margin,
        bounds.width - margin * 2.0,
        bounds.height - margin * 2.0,
    );

    let preferred = placement.side;
    let preferred_rect = side_rect(anchor, size, offset, preferred, placement.align);
    let side = if fits(preferred_rect, inner) {
        preferred
    } else {
        let opposite = preferred.opposite();
        let opposite_rect = side_rect(anchor, size, offset, opposite, placement.align);
        if fits(opposite_rect, inner)
            || available(anchor, inner, opposite) > available(anchor, inner, preferred)
        {
            opposite
        } else {
            preferred
        }
    };

    let raw = side_rect(anchor, size, offset, side, placement.align);
    let rect = Rect::new(
        clamp_axis(raw.x, inner.x, inner.right() - size.width),
        clamp_axis(raw.y, inner.y, inner.bottom() - size.height),
        size.width,
        size.height,
    );
    Some(PopupGeometry { rect, side })
}

fn side_rect(anchor: Rect, size: Size, offset: f32, side: PopupSide, align: PopupAlign) -> Rect {
    match side {
        PopupSide::Top | PopupSide::Bottom => {
            let x = aligned(anchor.x, anchor.width, size.width, align);
            let y = match side {
                PopupSide::Bottom => anchor.bottom() + offset,
                _ => anchor.y - offset - size.height,
            };
            Rect::new(x, y, size.width, size.height)
        }
        PopupSide::Left | PopupSide::Right => {
            let y = aligned(anchor.y, anchor.height, size.height, align);
            let x = match side {
                PopupSide::Right => anchor.right() + offset,
                _ => anchor.x - offset - size.width,
            };
            Rect::new(x, y, size.width, size.height)
        }
    }
}

fn aligned(start: f32, anchor_extent: f32, popup_extent: f32, align: PopupAlign) -> f32 {
    match align {
        PopupAlign::Start => start,
        PopupAlign::Center => start + (anchor_extent - popup_extent) / 2.0,
        PopupAlign::End => start + anchor_extent - popup_extent,
    }
}

fn fits(rect: Rect, inner: Rect) -> bool {
    rect.x >= inner.x
        && rect.y >= inner.y
        && rect.right() <= inner.right()
        && rect.bottom() <= inner.bottom()
}

fn available(anchor: Rect, inner: Rect, side: PopupSide) -> f32 {
    match side {
        PopupSide::Top => anchor.y - inner.y,
        PopupSide::Bottom => inner.bottom() - anchor.bottom(),
        PopupSide::Left => anchor.x - inner.x,
        PopupSide::Right => inner.right() - anchor.right(),
    }
}

fn clamp_axis(value: f32, min: f32, max: f32) -> f32 {
    if max < min {
        min
    } else {
        value.clamp(min, max)
    }
}

fn sanitize(value: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

fn finite_rect(rect: Rect) -> bool {
    rect.x.is_finite() && rect.y.is_finite() && rect.width.is_finite() && rect.height.is_finite()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placement(side: PopupSide, align: PopupAlign) -> PopupPlacement {
        PopupPlacement::new(side, align)
    }

    #[test]
    fn default_places_below_with_a_four_pixel_gap() {
        let geometry = place_popup(
            Rect::new(100.0, 100.0, 40.0, 20.0),
            Size::new(80.0, 60.0),
            Rect::new(0.0, 0.0, 400.0, 300.0),
            PopupPlacement::default(),
        )
        .unwrap();
        assert_eq!(geometry.side, PopupSide::Bottom);
        assert_eq!(geometry.rect, Rect::new(100.0, 124.0, 80.0, 60.0));
    }

    #[test]
    fn flips_to_top_when_below_does_not_fit() {
        let geometry = place_popup(
            Rect::new(100.0, 250.0, 40.0, 20.0),
            Size::new(80.0, 60.0),
            Rect::new(0.0, 0.0, 400.0, 300.0),
            PopupPlacement::default(),
        )
        .unwrap();
        assert_eq!(geometry.side, PopupSide::Top);
        assert_eq!(geometry.rect, Rect::new(100.0, 186.0, 80.0, 60.0));
    }

    #[test]
    fn center_and_end_alignment_follow_the_anchor() {
        let anchor = Rect::new(100.0, 100.0, 40.0, 20.0);
        let bounds = Rect::new(0.0, 0.0, 400.0, 300.0);
        let centered = place_popup(
            anchor,
            Size::new(80.0, 60.0),
            bounds,
            placement(PopupSide::Bottom, PopupAlign::Center),
        )
        .unwrap();
        assert_eq!(centered.rect.x, 80.0);

        let ended = place_popup(
            anchor,
            Size::new(80.0, 60.0),
            bounds,
            placement(PopupSide::Bottom, PopupAlign::End),
        )
        .unwrap();
        assert_eq!(ended.rect.x, 60.0);
    }

    #[test]
    fn horizontal_sides_flip_and_align_on_the_vertical_axis() {
        let bounds = Rect::new(0.0, 0.0, 200.0, 200.0);
        let anchor = Rect::new(150.0, 80.0, 20.0, 40.0);
        let geometry = place_popup(
            anchor,
            Size::new(60.0, 50.0),
            bounds,
            placement(PopupSide::Right, PopupAlign::Center),
        )
        .unwrap();
        assert_eq!(geometry.side, PopupSide::Left);
        assert_eq!(geometry.rect, Rect::new(86.0, 75.0, 60.0, 50.0));
    }

    #[test]
    fn oversized_popups_are_pinned_to_the_leading_edge() {
        let geometry = place_popup(
            Rect::new(100.0, 100.0, 10.0, 10.0),
            Size::new(500.0, 400.0),
            Rect::new(0.0, 0.0, 200.0, 150.0),
            PopupPlacement::default(),
        )
        .unwrap();
        assert_eq!(geometry.rect, Rect::new(8.0, 8.0, 500.0, 400.0));
    }

    #[test]
    fn margin_clamps_near_edges() {
        let geometry = place_popup(
            Rect::new(0.0, 0.0, 20.0, 20.0),
            Size::new(50.0, 30.0),
            Rect::new(0.0, 0.0, 200.0, 100.0),
            placement(PopupSide::Bottom, PopupAlign::Start),
        )
        .unwrap();
        assert_eq!(geometry.rect, Rect::new(8.0, 24.0, 50.0, 30.0));
    }

    #[test]
    fn invalid_geometry_is_rejected() {
        let bounds = Rect::new(0.0, 0.0, 100.0, 100.0);
        let anchor = Rect::new(10.0, 10.0, 10.0, 10.0);
        assert!(
            place_popup(
                Rect::new(f32::NAN, 0.0, 1.0, 1.0),
                Size::new(10.0, 10.0),
                bounds,
                PopupPlacement::default()
            )
            .is_none()
        );
        assert!(
            place_popup(
                anchor,
                Size::new(-1.0, 10.0),
                bounds,
                PopupPlacement::default()
            )
            .is_none()
        );
        assert!(
            place_popup(
                anchor,
                Size::new(10.0, 10.0),
                Rect::new(0.0, 0.0, 100.0, f32::INFINITY),
                PopupPlacement::default()
            )
            .is_none()
        );
    }

    #[test]
    fn invalid_offset_and_margin_behave_as_zero() {
        let geometry = place_popup(
            Rect::new(10.0, 10.0, 10.0, 10.0),
            Size::new(20.0, 20.0),
            Rect::new(0.0, 0.0, 100.0, 100.0),
            PopupPlacement {
                offset: f32::NAN,
                margin: -5.0,
                ..PopupPlacement::default()
            },
        )
        .unwrap();
        assert_eq!(geometry.rect, Rect::new(10.0, 20.0, 20.0, 20.0));
    }
}
