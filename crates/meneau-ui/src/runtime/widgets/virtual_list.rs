//! Estimated row heights with logarithmic prefix queries and updates.
use std::ops::Range;

/// Scroll model for virtualizing variable-height rows. Heights are logical pixels.
pub struct VariableHeightVirtualList {
    heights: Vec<f64>,
    tree: Vec<f64>,
    estimate: f64,
    scroll: f64,
    viewport: f64,
    geometry: Option<(f32, u64)>,
    overscan: (usize, usize),
}
impl VariableHeightVirtualList {
    /// Creates a virtual list, returning `None` when `estimate` is non-finite or `<= 0.0`,
    /// or when `count` overflows or exceeds available memory.
    pub fn try_new(count: usize, estimate: f32) -> Option<Self> {
        if !estimate.is_finite() || estimate <= 0.0 {
            return None;
        }
        let prefix_len = count.checked_add(1)?;
        let elem_size = std::mem::size_of::<f64>();
        let heights_bytes = count.checked_mul(elem_size)?;
        let tree_bytes = prefix_len.checked_mul(elem_size)?;
        if heights_bytes > isize::MAX as usize || tree_bytes > isize::MAX as usize {
            return None;
        }
        let estimate_f64: f64 = estimate.into();
        let mut heights = Vec::new();
        heights.try_reserve_exact(count).ok()?;
        heights.resize(count, estimate_f64);
        let mut tree = Vec::new();
        tree.try_reserve_exact(prefix_len).ok()?;
        tree.resize(prefix_len, 0.0);
        let mut list = Self {
            heights,
            tree,
            estimate: estimate_f64,
            scroll: 0.,
            viewport: 0.,
            geometry: None,
            overscan: (2, 2),
        };
        list.reset();
        Some(list)
    }

    /// Starts with a uniform estimate and two buffered rows on either side.
    ///
    /// Non-finite or non-positive estimates fall back to `1.0`. Counts that
    /// overflow or cannot be allocated fall back to an empty virtual list.
    pub fn new(count: usize, estimate: f32) -> Self {
        let sanitized = if estimate.is_finite() && estimate > 0.0 {
            estimate
        } else {
            1.0
        };
        Self::try_new(count, sanitized).unwrap_or_else(|| Self {
            heights: Vec::new(),
            tree: vec![0.0],
            estimate: sanitized.into(),
            scroll: 0.,
            viewport: 0.,
            geometry: None,
            overscan: (2, 2),
        })
    }
    fn reset(&mut self) {
        self.heights.fill(self.estimate);
        for (i, v) in self.tree.iter_mut().enumerate().skip(1) {
            *v = (i & i.wrapping_neg()) as f64 * self.estimate;
        }
    }
    fn prefix(&self, index: usize) -> f64 {
        let mut i = index.min(self.heights.len());
        let mut y = 0.;
        while i > 0 {
            y += self.tree[i];
            i &= i - 1;
        }
        y
    }
    // Fenwick binary lifting. Upper edges of the viewport are exclusive.
    fn row(&self, mut y: f64, exclusive: bool) -> usize {
        let mut i = 0;
        let mut step = self.tree.len().next_power_of_two();
        while step > 0 {
            let j = i + step;
            if j < self.tree.len() && (self.tree[j] < y || (!exclusive && self.tree[j] == y)) {
                y -= self.tree[j];
                i = j;
            }
            step >>= 1;
        }
        i.min(self.heights.len().saturating_sub(1))
    }
    fn anchor(&self) -> (usize, f64) {
        let i = self.row(self.scroll, false);
        (i, self.scroll - self.prefix(i))
    }
    fn restore(&mut self, (i, dy): (usize, f64)) {
        self.scroll = self.prefix(i)
            + dy.min(self.heights.get(i).copied().unwrap_or_default() * (1. - f64::EPSILON));
        self.clamp();
    }
    fn clamp(&mut self) {
        self.scroll = self
            .scroll
            .max(0.)
            .min((self.prefix(self.heights.len()) - self.viewport).max(0.));
    }
    /// Invalidates measurements when wrapping or fonts change.
    pub fn set_viewport(&mut self, width: f32, height: f32, font_gen: u64) {
        self.viewport = height.max(0.).into();
        if self.geometry != Some((width, font_gen)) {
            let anchor = self.anchor();
            self.geometry = Some((width, font_gen));
            self.reset();
            self.restore(anchor);
        }
        self.clamp();
    }
    /// Configures separate buffers above and below.
    pub fn set_overscan(&mut self, above: usize, below: usize) {
        self.overscan = (above, below);
    }
    /// Updates the scroll position, clamped to content.
    pub fn scroll_to(&mut self, y: f32) {
        self.scroll = if y.is_finite() { y.into() } else { 0.0 };
        self.clamp();
    }
    /// Aligns an anchor row with the viewport top.
    pub fn jump_to(&mut self, index: usize) {
        self.scroll = self.prefix(index);
        self.clamp();
    }
    /// Current compensated offset.
    pub fn scroll_offset(&self) -> f32 {
        self.scroll as f32
    }
    /// Row top, or total extent for an index past the end.
    pub fn offset(&self, index: usize) -> f32 {
        self.prefix(index) as f32
    }
    /// Applies measured heights without moving the first visible row.
    pub fn measure(&mut self, index: usize, height: f32) {
        if index >= self.heights.len() || !height.is_finite() || height <= 0. {
            return;
        }
        let anchor = self.anchor();
        let delta = height as f64 - self.heights[index];
        self.heights[index] = height.into();
        let mut i = index + 1;
        while i < self.tree.len() {
            self.tree[i] += delta;
            i += i & i.wrapping_neg();
        }
        self.restore(anchor);
    }
    /// Rows intersecting the viewport including configured buffers.
    pub fn range(&self) -> Range<usize> {
        if self.viewport <= 0. || self.heights.is_empty() {
            return 0..0;
        }
        self.row(self.scroll, false).saturating_sub(self.overscan.0)
            ..(self.row(self.scroll + self.viewport, true) + 1)
                .saturating_add(self.overscan.1)
                .min(self.heights.len())
    }
    /// Builds only buffered visible subtrees, passing viewport-relative row tops.
    pub fn build<T>(&self, mut row: impl FnMut(usize, f32) -> T) -> Vec<T> {
        self.range()
            .map(|i| row(i, (self.prefix(i) - self.scroll) as f32))
            .collect()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a10_ten_thousand_dynamic_rows() {
        let count = if cfg!(miri) { 200usize } else { 10_000usize };
        let mut list = VariableHeightVirtualList::new(count, 20.);
        list.set_viewport(300., 200., 1);
        list.set_overscan(2, 3);
        assert_eq!(list.range(), 0..13);
        let jumps: &[usize] = if cfg!(miri) {
            &[0, 55, 120, 180, 71]
        } else {
            &[0, 55, 5000, 9900, 71]
        };
        for &first in jumps {
            list.jump_to(first);
            let mut calls = 0;
            let rows = list.build(|i, _| {
                calls += 1;
                (i, crate::runtime::div().h(10. + (i % 25) as f32))
            });
            assert_eq!(calls, list.range().len());
            assert!(calls <= 25);
            for (i, _) in rows {
                list.measure(i, 10. + (i % 25) as f32);
            }
            assert_eq!(list.scroll_offset(), list.offset(first));
            assert_eq!(list.anchor().0, first);
        }
        list.scroll_to(list.offset(71) + 3.);
        list.measure(0, 70.);
        assert_eq!(list.anchor(), (71, 3.));
        list.set_viewport(400., 200., 1);
        assert_eq!(list.offset(71), 1420.);
        list.measure(0, 90.);
        list.set_viewport(400., 200., 2);
        assert_eq!(list.offset(71), 1420.);
    }

    #[test]
    fn non_positive_or_non_finite_estimate_never_panics() {
        for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -10.0] {
            assert!(VariableHeightVirtualList::try_new(4, invalid).is_none());
            let mut list = VariableHeightVirtualList::new(4, invalid);
            list.set_viewport(200.0, 100.0, 1);
            assert_eq!(list.offset(1), 1.0);
            assert_eq!(list.offset(4), 4.0);
            assert_eq!(list.range(), 0..4);
        }
        let valid = VariableHeightVirtualList::try_new(5, 24.0).expect("valid estimate");
        assert_eq!(valid.offset(2), 48.0);
    }

    #[test]
    fn huge_or_overflowing_count_fails_gracefully_without_panicking() {
        for huge in [
            usize::MAX,
            usize::MAX - 1,
            (isize::MAX as usize / std::mem::size_of::<f64>()) + 1,
        ] {
            assert!(VariableHeightVirtualList::try_new(huge, 1.0).is_none());
            let mut list = VariableHeightVirtualList::new(huge, 1.0);
            list.set_viewport(300.0, 200.0, 1);
            assert_eq!(list.range(), 0..0);
            assert_eq!(list.offset(0), 0.0);
            assert!(list.build(|i, y| (i, y)).is_empty());
        }
    }
}
