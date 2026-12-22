//! Repaint damage regions.
//!
//! Damage is expressed in target pixels. A view can return partial damage from
//! [`Frame::with_damage`](https://docs.rs/meneau-window) when it knows that only
//! part of the frame changed. The renderer then clears and repaints those
//! regions over the previous frame; untouched pixels keep their previous
//! contents.
//!
//! This type is deliberately conservative. Non-finite rectangles become
//! [`Damage::Full`], because a wrong partial repaint is worse than a full one.
//! Normalization expands fractional edges to whole pixels and merges touching
//! or overlapping rectangles; rectangles that meet only at a diagonal corner
//! stay separate. Too many rectangles, or damage covering at least half the
//! target, also collapse to [`Damage::Full`].

use crate::Rect;

/// The largest number of disjoint rectangles kept before falling back to a
/// full repaint.
const MAX_RECTS: usize = 16;
/// Damage covering at least this fraction of the target becomes a full repaint.
const FULL_AREA_RATIO: f64 = 0.5;
/// The most rectangles [`Damage::normalized`] merges before it gives up.
///
/// Merging rescans its output for every input rectangle, so the work grows
/// quadratically with the input and cubically in the worst case. A list this
/// long almost always collapses to a full repaint anyway, so normalization
/// stops here instead of spending the frame budget on it.
const MAX_MERGE_INPUT: usize = MAX_RECTS * 8;

/// A set of regions that changed since the previous frame.
///
/// Coordinates are target pixels. `Partial` rectangles are not required to be
/// disjoint before [`Damage::normalized`] is called; constructors may keep
/// them as supplied. Rendering code should normalize against the target
/// rectangle before allocating scissor rectangles.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
#[must_use]
pub enum Damage {
    /// Nothing changed. A retained target can be presented without repainting.
    #[default]
    None,
    /// The whole target must be cleared and repainted.
    Full,
    /// Only these rectangles changed.
    ///
    /// Empty rectangles are omitted by [`Damage::rect`] and
    /// [`Damage::rects`]. Non-finite rectangles are treated as a full repaint.
    Partial(Vec<Rect>),
}

impl Damage {
    /// A full-target repaint.
    pub const fn full() -> Self {
        Self::Full
    }

    /// No repaint.
    pub const fn none() -> Self {
        Self::None
    }

    /// Damage for one rectangle.
    ///
    /// An empty rectangle produces [`Damage::None`]. A non-finite rectangle
    /// produces [`Damage::Full`].
    pub fn rect(rect: Rect) -> Self {
        Self::rects([rect])
    }

    /// Damage for several rectangles.
    ///
    /// Empty rectangles are ignored. Any non-finite rectangle produces
    /// [`Damage::Full`]; no empty or non-finite rectangle reaches
    /// [`Damage::Partial`].
    pub fn rects(rects: impl IntoIterator<Item = Rect>) -> Self {
        let mut kept = Vec::new();
        for rect in rects {
            if !finite(rect) {
                return Self::Full;
            }
            if !rect.is_empty() {
                kept.push(rect);
            }
        }
        if kept.is_empty() {
            Self::None
        } else {
            Self::Partial(kept)
        }
    }

    /// Returns `true` for [`Damage::None`].
    pub const fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }

    /// Returns `true` for [`Damage::Full`].
    pub const fn is_full(&self) -> bool {
        matches!(self, Self::Full)
    }

    /// Returns the partial rectangles, or an empty slice for `None`/`Full`.
    pub fn rectangles(&self) -> &[Rect] {
        match self {
            Self::Partial(rects) => rects,
            Self::None | Self::Full => &[],
        }
    }

    /// Returns the bounding rectangle of partial damage.
    ///
    /// Returns `None` for `None` and `Full`, where a single bound would be
    /// misleading.
    pub fn bounds(&self) -> Option<Rect> {
        let mut rects = self.rectangles().iter().copied();
        let first = rects.next()?;
        Some(rects.fold(first, union))
    }

    /// Combines two damage sets.
    ///
    /// `Full` absorbs everything. `None` returns the other set untouched.
    pub fn union(self, other: Self) -> Self {
        match (self, other) {
            (Self::Full, _) | (_, Self::Full) => Self::Full,
            (Self::None, other) => other,
            (this, Self::None) => this,
            (Self::Partial(mut left), Self::Partial(right)) => {
                left.extend(right);
                Self::Partial(left)
            }
        }
    }

    /// Clips, rounds, merges, and bounds this damage for `viewport`.
    ///
    /// Fractional edges expand to whole target pixels so a partially covered
    /// pixel is repainted. Touching rectangles merge into one; rectangles that
    /// meet only at a diagonal corner stay separate. If the result has more
    /// than 16 disjoint rectangles, any non-finite input, or covers at least
    /// half of the viewport, this returns [`Damage::Full`]. More than 128
    /// rectangles inside the viewport also return [`Damage::Full`] without
    /// merging them, which bounds the cost of normalization.
    ///
    /// A non-positive or non-finite viewport produces [`Damage::None`].
    pub fn normalized(self, viewport: Rect) -> Self {
        if !finite(viewport) || viewport.is_empty() {
            return Self::None;
        }
        match self {
            Self::None => Self::None,
            Self::Full => Self::Full,
            Self::Partial(rects) => {
                let mut clipped = Vec::with_capacity(rects.len().min(MAX_MERGE_INPUT + 1));
                for rect in rects {
                    if !finite(rect) {
                        return Self::Full;
                    }
                    let rect = clip_to_pixels(rect, viewport);
                    if !rect.is_empty() {
                        clipped.push(rect);
                        if clipped.len() > MAX_MERGE_INPUT {
                            return Self::Full;
                        }
                    }
                }
                let rects = merge(clipped);
                if rects.is_empty() {
                    return Self::None;
                }
                let area: f64 = rects
                    .iter()
                    .map(|rect| f64::from(rect.width) * f64::from(rect.height))
                    .sum();
                let viewport_area = f64::from(viewport.width) * f64::from(viewport.height);
                if rects.len() > MAX_RECTS || area >= viewport_area * FULL_AREA_RATIO {
                    Self::Full
                } else {
                    Self::Partial(rects)
                }
            }
        }
    }
}

fn finite(rect: Rect) -> bool {
    rect.x.is_finite() && rect.y.is_finite() && rect.width.is_finite() && rect.height.is_finite()
}

/// Clips a rectangle to `viewport`, then expands its edges to whole pixels.
fn clip_to_pixels(rect: Rect, viewport: Rect) -> Rect {
    let clipped = rect.intersect(viewport);
    if clipped.is_empty() {
        return Rect::ZERO;
    }
    let left = clipped.x.floor();
    let top = clipped.y.floor();
    let right = clipped.right().ceil();
    let bottom = clipped.bottom().ceil();
    let rounded = Rect::new(left, top, right - left, bottom - top);
    rounded.intersect(viewport)
}

fn merge(mut rects: Vec<Rect>) -> Vec<Rect> {
    if rects.len() <= 1 {
        return rects;
    }
    rects.sort_unstable_by(|left, right| {
        left.x
            .total_cmp(&right.x)
            .then_with(|| left.y.total_cmp(&right.y))
    });
    let mut merged: Vec<Rect> = Vec::with_capacity(rects.len());
    for mut current in rects {
        loop {
            let mut merged_any = false;
            let mut index = 0;
            while index < merged.len() {
                if touches(current, merged[index]) {
                    current = union(current, merged.swap_remove(index));
                    merged_any = true;
                } else {
                    index += 1;
                }
            }
            if !merged_any {
                break;
            }
        }
        merged.push(current);
    }
    merged
}

/// Returns `true` when `a` and `b` overlap or share a positive-length edge.
///
/// Touching at a single diagonal corner is excluded so two small diagonal
/// damage regions do not explode into a large bounding rectangle.
fn touches(a: Rect, b: Rect) -> bool {
    let x_overlap = a.x < b.right() && b.x < a.right();
    let y_overlap = a.y < b.bottom() && b.y < a.bottom();
    let x_touch = a.x <= b.right() && b.x <= a.right();
    let y_touch = a.y <= b.bottom() && b.y <= a.bottom();
    (x_overlap && y_touch) || (y_overlap && x_touch)
}

fn union(a: Rect, b: Rect) -> Rect {
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    let right = a.right().max(b.right());
    let bottom = a.bottom().max(b.bottom());
    Rect::new(x, y, right - x, bottom - y)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect::new(x, y, width, height)
    }

    #[test]
    fn constructors_filter_empty_and_reject_non_finite() {
        assert_eq!(Damage::rect(Rect::ZERO), Damage::None);
        assert_eq!(Damage::rects([]), Damage::None);
        assert_eq!(Damage::rect(rect(f32::NAN, 0.0, 1.0, 1.0)), Damage::Full);
        assert_eq!(
            Damage::rects([rect(0.0, 0.0, 1.0, 1.0), rect(2.0, 2.0, 0.0, 1.0)]),
            Damage::Partial(vec![rect(0.0, 0.0, 1.0, 1.0)])
        );
    }

    #[test]
    fn normalization_clips_and_expands_to_pixels() {
        let viewport = rect(0.0, 0.0, 64.0, 32.0);
        let damage = Damage::rect(rect(-2.5, 4.25, 10.0, 5.0)).normalized(viewport);
        assert_eq!(damage, Damage::Partial(vec![rect(0.0, 4.0, 8.0, 6.0)]));
    }

    #[test]
    fn normalization_merges_touching_and_overlapping_rectangles() {
        let viewport = rect(0.0, 0.0, 100.0, 100.0);
        let damage = Damage::rects([
            rect(0.0, 0.0, 10.0, 10.0),
            rect(10.0, 0.0, 10.0, 10.0),
            rect(4.0, 4.0, 8.0, 8.0),
            rect(80.0, 80.0, 5.0, 5.0),
        ])
        .normalized(viewport);
        assert_eq!(
            damage,
            Damage::Partial(vec![rect(0.0, 0.0, 20.0, 12.0), rect(80.0, 80.0, 5.0, 5.0)])
        );
    }

    #[test]
    fn diagonal_corner_touch_does_not_merge_into_bounding_box() {
        let viewport = rect(0.0, 0.0, 100.0, 100.0);
        let damage = Damage::rects([rect(0.0, 0.0, 10.0, 10.0), rect(10.0, 10.0, 10.0, 10.0)])
            .normalized(viewport);
        assert_eq!(
            damage,
            Damage::Partial(vec![
                rect(0.0, 0.0, 10.0, 10.0),
                rect(10.0, 10.0, 10.0, 10.0)
            ])
        );
    }

    #[test]
    fn normalization_drops_outside_and_empty_damage() {
        let viewport = rect(0.0, 0.0, 32.0, 32.0);
        assert_eq!(
            Damage::rect(rect(40.0, 40.0, 4.0, 4.0)).normalized(viewport),
            Damage::None
        );
        assert_eq!(Damage::None.normalized(viewport), Damage::None);
        assert_eq!(
            Damage::Full.normalized(Rect::ZERO),
            Damage::None,
            "an empty target cannot be drawn"
        );
    }

    #[test]
    fn normalization_collapses_large_or_fragmented_damage() {
        let viewport = rect(0.0, 0.0, 100.0, 100.0);
        assert_eq!(
            Damage::rect(rect(0.0, 0.0, 100.0, 50.0)).normalized(viewport),
            Damage::Full,
            "half the target is a full repaint"
        );
        let many: Vec<_> = (0..17)
            .map(|index| rect(index as f32 * 5.0, 0.0, 1.0, 1.0))
            .collect();
        assert_eq!(Damage::rects(many).normalized(viewport), Damage::Full);
    }

    #[test]
    fn normalization_stops_merging_a_long_list() {
        let viewport = rect(0.0, 0.0, 1000.0, 1000.0);
        // A strip of touching pixels: one rectangle after merging, but more
        // inputs than normalization is willing to merge.
        let strip: Vec<_> = (0..200)
            .map(|index| rect(index as f32, 0.0, 1.0, 1.0))
            .collect();
        assert_eq!(Damage::rects(strip).normalized(viewport), Damage::Full);

        // Rectangles outside the viewport are dropped before the limit counts.
        let outside: Vec<_> = (0..10_000)
            .map(|index| rect(2000.0 + index as f32, 0.0, 1.0, 1.0))
            .collect();
        assert_eq!(Damage::rects(outside).normalized(viewport), Damage::None);
    }

    #[test]
    fn union_and_bounds_follow_explicit_damage() {
        let first = Damage::rect(rect(4.0, 4.0, 4.0, 4.0));
        let second = Damage::rect(rect(20.0, 8.0, 2.0, 2.0));
        let combined = first.clone().union(second);
        assert_eq!(combined.rectangles().len(), 2);
        assert_eq!(combined.bounds(), Some(rect(4.0, 4.0, 18.0, 6.0)));
        assert_eq!(combined.clone().union(Damage::Full), Damage::Full);
        assert_eq!(combined.union(Damage::None).rectangles().len(), 2);
        assert_eq!(Damage::Full.bounds(), None);
        assert_eq!(Damage::None.rectangles(), &[]);
    }
}
