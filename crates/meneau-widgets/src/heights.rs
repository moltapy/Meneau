/// Prefix sums for measured variable-height rows. Keep one per viewport.
/// Invalidate from the first changed row, or change the layout version on reflow.
#[derive(Default, Debug)]
pub struct RowHeights {
    ends: Vec<f64>,
    version: Option<u64>,
}
impl RowHeights {
    /// Discard only the affected suffix.
    pub fn invalidate_from(&mut self, first: usize) {
        self.ends.truncate(first)
    }
    /// Measure missing rows. Appending one item preserves previous heights.
    pub fn sync(&mut self, count: usize, version: u64, mut height: impl FnMut(usize) -> f32) {
        if self.version != Some(version) {
            self.ends.clear();
            self.version = Some(version)
        }
        self.ends.truncate(count);
        let mut end = self.ends.last().copied().unwrap_or_default();
        for i in self.ends.len()..count {
            let h = height(i);
            if h.is_finite() {
                end += h.max(0.) as f64
            }
            self.ends.push(end)
        }
    }
    /// Top of a row or total extent at the end.
    pub fn start(&self, i: usize) -> f32 {
        if i == 0 {
            0.
        } else {
            self.ends
                .get(i - 1)
                .or_else(|| self.ends.last())
                .copied()
                .unwrap_or_default() as f32
        }
    }
    /// Total height.
    pub fn total(&self) -> f32 {
        self.start(self.ends.len())
    }
    /// Half-open range of visible rows in logarithmic time.
    pub fn visible(&self, y: f32, height: f32) -> std::ops::Range<usize> {
        let start = self.ends.partition_point(|v| *v <= y as f64);
        if height <= 0. {
            return start..start;
        }
        let end = self.ends.partition_point(|v| *v < (y + height) as f64);
        start..(end + 1).min(self.ends.len())
    }
}
