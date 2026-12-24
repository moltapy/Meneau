//! Relative line starts keep an early edit from rewriting every later row.
const BLOCK: usize = 512;
struct Block {
    row: usize,
    base: usize,
    offsets: Vec<usize>,
}
pub(super) struct Lines(Vec<Block>);
impl Lines {
    pub fn new(t: &str) -> Self {
        Self(Self::pack(
            std::iter::once(0).chain(t.match_indices('\n').map(|(i, _)| i + 1)),
            0,
        ))
    }
    fn pack(mut starts: impl Iterator<Item = usize>, mut row: usize) -> Vec<Block> {
        let mut result = Vec::new();
        while let Some(base) = starts.next() {
            let mut offsets = vec![0];
            offsets.extend(starts.by_ref().take(BLOCK - 1).map(|i| i - base));
            result.push(Block { row, base, offsets });
            row += BLOCK;
        }
        // Repeated newlines at the front must not create one block per edit.
        if result.len() > 1 && result.last().is_some_and(|b| b.offsets.len() < BLOCK / 2) {
            let i = result.len() - 2;
            let (left, right) = result.split_at_mut(i + 1);
            let (a, b) = (&mut left[i], &mut right[0]);
            let mut spill = a.offsets.split_off(BLOCK / 2);
            let base = spill[0] + a.base;
            for n in &mut spill {
                *n -= base - a.base;
            }
            spill.extend(b.offsets.iter().map(|v| v + (b.base - base)));
            *b = Block {
                base,
                row: a.row + BLOCK / 2,
                offsets: spill,
            };
        }
        result
    }
    pub fn len(&self) -> usize {
        let last = &self.0[self.0.len() - 1];
        last.row + last.offsets.len()
    }
    pub fn get(&self, i: usize) -> Option<usize> {
        let block = &self.0[self.0.partition_point(|b| b.row <= i) - 1];
        block.offsets.get(i - block.row).map(|n| n + block.base)
    }
    fn block(&self, at: usize) -> usize {
        self.0.partition_point(|b| b.base <= at) - 1
    }
    pub fn row(&self, at: usize) -> usize {
        let b = &self.0[self.block(at)];
        b.row + b.offsets.partition_point(|n| *n <= at - b.base) - 1
    }
    pub fn splice(&mut self, start: usize, end: usize, t: &str) {
        let first = self.block(start);
        let last = self.block(end);
        let removed = end - start;
        let left = &self.0[first];
        let right = &self.0[last];
        let from = left.offsets.partition_point(|n| *n <= start - left.base);
        let until = right.offsets.partition_point(|n| *n <= end - right.base);
        let deleted = right.row + until - left.row - from;
        if deleted == 0 && !t.contains('\n') {
            if removed != t.len() {
                for n in &mut self.0[first].offsets[from..] {
                    *n = *n - removed + t.len();
                }
                for b in &mut self.0[first + 1..] {
                    b.base = b.base - removed + t.len();
                }
            }
            return;
        }
        // Include a neighbour to coalesce small blocks after repeated joins.
        let tail = (last + 1).min(self.0.len() - 1);
        let starts = left.offsets[..from]
            .iter()
            .map(|n| n + left.base)
            .chain(t.match_indices('\n').map(|(i, _)| start + i + 1))
            .chain(
                right.offsets[until..]
                    .iter()
                    .map(|n| n + right.base - removed + t.len()),
            )
            .chain(self.0[last + 1..tail + 1].iter().flat_map(|b| {
                b.offsets
                    .iter()
                    .map(move |n| n + b.base - removed + t.len())
            }));
        let replacement = Self::pack(starts, left.row);
        let added = t.matches('\n').count();
        for b in &mut self.0[tail + 1..] {
            b.base = b.base - removed + t.len();
            b.row = b.row - deleted + added;
        }
        self.0.splice(first..=tail, replacement);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[cfg(not(miri))]
    fn repeated_front_edits_keep_index_compact() {
        let mut lines = Lines::new(&"a\n".repeat(4095));
        for _ in 0..1024 {
            lines.splice(0, 0, "\n");
        }
        assert!(lines.0.len() <= 20);
        assert_eq!(lines.get(1024), Some(1024));
        assert_eq!(lines.get(5119), Some(9214));
    }
    #[test]
    fn edits_across_block_edges_match_a_full_scan() {
        let mut text = "aaa\nb\n".repeat(if cfg!(miri) { 16 } else { 1300 });
        let mut lines = Lines::new(&text);
        for i in 0..if cfg!(miri) { 2 } else { 150 } {
            let start = (i * 317) % text.len();
            let end = (start + if i == 19 { 2300 } else { i % 13 }).min(text.len());
            let t = ["abcd", "\n", "a\n\n", "", "x\ny\nz"][i % 5];
            lines.splice(start, end, t);
            text.replace_range(start..end, t);
            let mut count = 0;
            for (row, pos) in std::iter::once(0)
                .chain(text.match_indices('\n').map(|(i, _)| i + 1))
                .enumerate()
            {
                assert_eq!(lines.get(row), Some(pos));
                assert_eq!(lines.row(pos), row);
                count += 1;
            }
            assert_eq!(lines.row(text.len()), count - 1);
            assert_eq!(lines.len(), count);
        }
    }
}
