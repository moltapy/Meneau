//! Application-owned document snapshots and checked view-local editing transactions.
#![forbid(unsafe_code)]
#![deny(missing_docs)]
mod controlled;
pub use controlled::{ControlledEditor, PendingEdit};
mod buffer;
pub use buffer::*;
mod coordinates;
mod transaction;
pub use coordinates::*;
pub use meneau_core::identity::{DocumentId, EditorViewId, MountId, SemanticId};
use std::ops::Range;
pub use transaction::*;

/// A bounded view into an application snapshot.
#[derive(Clone, Copy, Debug)]
pub struct TextSlice<'a> {
    /// Absolute origin of the borrowed data.
    pub start: RawByteOffset,
    /// Text within the requested window.
    pub text: &'a str,
}
/// Read-only protocol. The owner chooses storage and history representation.
pub trait DocumentSnapshot {
    /// Stable identity across all open views.
    fn document_id(&self) -> DocumentId;
    /// Monotonically increasing version.
    fn revision(&self) -> Revision;
    /// Logical line count, including the empty final line.
    fn line_count(&self) -> usize;
    /// Total document byte length with original line endings.
    fn byte_len(&self) -> RawByteOffset;
    /// Bounded raw slice, excluding invalid cursor boundaries.
    fn read(&self, range: Range<RawByteOffset>) -> Option<TextSlice<'_>>;
    /// Largest valid prefix of a logical line within a byte budget.
    /// Indexed stores can override this fallback to seek directly to a boundary.
    fn line_prefix(&self, line: usize, bytes: usize) -> Option<TextSlice<'_>> {
        let start = self.line_start(line)?;
        let limit = self
            .line_start(line.checked_add(1)?)
            .unwrap_or_else(|| self.byte_len());
        let end = start.0.saturating_add(bytes).min(limit.0);
        (start.0..=end)
            .rev()
            .find_map(|at| self.read(start..RawByteOffset(at)))
    }
    /// Absolute start of a logical line.
    fn line_start(&self, line: usize) -> Option<RawByteOffset>;
    /// Containing logical line.
    fn offset_to_line(&self, position: RawByteOffset) -> Option<usize>;
    /// Read only a contiguous line range.
    fn read_lines(&self, lines: Range<usize>) -> Option<TextSlice<'_>> {
        if lines.start > lines.end || lines.end > self.line_count() {
            return None;
        }
        let end = if lines.end == self.line_count() {
            self.byte_len()
        } else {
            self.line_start(lines.end)?
        };
        self.read(self.line_start(lines.start)?..end)
    }
    /// Bounded read in a long logical line, excluding any adjacent line.
    fn read_line_window(&self, line: usize, bytes: Range<LineByteOffset>) -> Option<TextSlice<'_>> {
        let start = self.line_start(line)?.0;
        let limit = self
            .line_start(line.checked_add(1)?)
            .unwrap_or(self.byte_len())
            .0;
        let end = start.checked_add(bytes.end.0)?;
        if end > limit {
            return None;
        }
        self.read(RawByteOffset(start.checked_add(bytes.start.0)?)..RawByteOffset(end))
    }
}
