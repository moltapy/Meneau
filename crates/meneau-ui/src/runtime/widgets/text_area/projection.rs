use super::*;

/// A stable snapshot of an application-owned document.
pub trait TextSnapshot {
    /// Identity of the backing document, independent of its revision.
    fn document_key(&self) -> DocumentKey;
    /// Monotone revision shared by all projections.
    fn revision(&self) -> u64;
    /// Logical line count, including a final empty line.
    fn line_count(&self) -> usize;
    /// Return the starting byte and contiguous raw lines with separators
    /// between rows. Omit the separator after the last requested row.
    fn read_lines(&self, lines: Range<usize>) -> Option<(usize, String)>;
}

/// Requested logical window of the backing document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectionSpec {
    /// A mount-specific identity allocated by the application.
    pub view: ViewKey,
    /// Zero-based half-open range of logical lines.
    pub lines: Range<usize>,
    /// Anchor and focus in absolute, raw UTF-8 bytes.
    pub selection: TextSelection,
}

/// A rejected snapshot leaves the mounted projection untouched.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProjectionError {
    /// Empty or out-of-bounds request.
    #[error("invalid projection line range")]
    InvalidLines,
    /// The backing store did not return coherent rows.
    #[error("inconsistent text snapshot")]
    InvalidSnapshot,
    /// A boundary splits a scalar, grapheme, or line ending.
    #[error("invalid selection in projection")]
    InvalidSelection,
    /// Attempt to rebind an existing projection to another document.
    #[error("wrong document")]
    WrongDocument,
    /// The caller used another mount.
    #[error("wrong view")]
    WrongView,
    /// An older snapshot or an unexpected acknowledgement.
    #[error("unexpected revision or selection")]
    Conflict,
    /// The model is no longer available in this context.
    #[error("view unavailable")]
    Closed,
}

/// The nth removed CR was at raw offset cr[n] and local offset cr[n] - n.
/// Binary search in either direction keeps translation independent of doc size.
#[derive(PartialEq)]
pub(super) struct Mapping {
    lines: Range<usize>,
    base: usize,
    raw: String,
    cr: Vec<usize>,
}

impl Mapping {
    pub(super) fn lines(&self) -> Range<usize> {
        self.lines.clone()
    }
    // Two projections of an immutable revision must agree in their overlap.
    pub(super) fn agrees_with(&self, other: &Self) -> bool {
        if self.lines == other.lines {
            return self == other;
        }
        let (earlier, later) = if self.lines.start <= other.lines.start {
            (self, other)
        } else {
            (other, self)
        };
        let end = earlier.base + earlier.raw.len();
        if earlier.lines.end <= later.lines.start {
            return end < later.base;
        }
        let Some(start) = later.base.checked_sub(earlier.base) else {
            return false;
        };
        let Some(overlap) = earlier.raw.get(start..) else {
            return false;
        };
        if earlier.raw[..start].bytes().filter(|b| *b == b'\n').count()
            != later.lines.start - earlier.lines.start
            || (start != 0 && !earlier.raw[..start].ends_with('\n'))
        {
            return false;
        }
        let (short, long) = if overlap.len() < later.raw.len() {
            (overlap, later.raw.as_str())
        } else {
            (later.raw.as_str(), overlap)
        };
        long.strip_prefix(short).is_some_and(|rest| {
            rest.is_empty() || rest.starts_with('\n') || rest.starts_with("\r\n")
        })
    }
    pub(super) fn local(&self, byte: usize) -> Result<usize, EditRejection> {
        let raw = byte
            .checked_sub(self.base)
            .ok_or(EditRejection::InvalidRange)?;
        check_boundary(&self.raw, raw)?;
        Ok(raw - self.cr.partition_point(|&cr| cr < raw))
    }
    pub(super) fn absolute(&self, byte: usize) -> usize {
        let mut lo = 0;
        let mut hi = self.cr.len();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.cr[mid] - mid < byte {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        self.base + byte + lo
    }
    pub(super) fn checked_absolute(
        &self,
        local_text: &str,
        byte: usize,
    ) -> Result<usize, EditRejection> {
        if byte > local_text.len() {
            return Err(EditRejection::InvalidRange);
        }
        if !local_text.is_char_boundary(byte) {
            return Err(EditRejection::InvalidUtf8Boundary);
        }
        let mut lo = 0;
        let mut hi = self.cr.len();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.cr[mid] - mid < byte {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        self.base
            .checked_add(byte)
            .and_then(|v| v.checked_add(lo))
            .ok_or(EditRejection::InvalidRange)
    }
}

pub(super) struct Projection {
    pub(super) map: Mapping,
    pub(super) edit: TextEdit,
    pub(super) document: DocumentKey,
    pub(super) revision: u64,
}
impl Projection {
    pub(super) fn read(
        snapshot: &dyn TextSnapshot,
        spec: &ProjectionSpec,
    ) -> Result<Self, ProjectionError> {
        let document = snapshot.document_key();
        let revision = snapshot.revision();
        let lines = &spec.lines;
        if lines.is_empty() || lines.end > snapshot.line_count() {
            return Err(ProjectionError::InvalidLines);
        }
        let (base, raw) = snapshot
            .read_lines(lines.clone())
            .ok_or(ProjectionError::InvalidSnapshot)?;
        if base.checked_add(raw.len()).is_none()
            || (lines.start == 0 && base != 0)
            || base < lines.start
            || snapshot.document_key() != document
            || snapshot.revision() != revision
            || raw.bytes().filter(|&b| b == b'\n').count() != lines.len() - 1
            || raw
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
        {
            return Err(ProjectionError::InvalidSnapshot);
        }
        let mut cr = Vec::new();
        for (offset, _) in raw.match_indices('\r') {
            if raw.as_bytes().get(offset + 1) != Some(&b'\n') {
                return Err(ProjectionError::InvalidSnapshot);
            }
            cr.push(offset);
        }
        let map = Mapping {
            lines: lines.clone(),
            base,
            raw,
            cr,
        };
        let local = |b| map.local(b).map_err(|_| ProjectionError::InvalidSelection);
        let selection = TextSelection::new(
            local(spec.selection.anchor())?,
            local(spec.selection.focus())?,
        );
        let mut edit = TextEdit::multiline(map.raw.clone());
        edit.set_undo_limit(0);
        edit.set_selection(selection.anchor(), selection.focus());
        if selection != edit.selection() {
            return Err(ProjectionError::InvalidSelection);
        }
        Ok(Self {
            map,
            edit,
            document,
            revision,
        })
    }
}

pub(super) fn check_boundary(text: &str, byte: usize) -> Result<(), EditRejection> {
    if byte > text.len() {
        return Err(EditRejection::InvalidRange);
    }
    if !text.is_char_boundary(byte) {
        return Err(EditRejection::InvalidUtf8Boundary);
    }
    if byte > 0 && text.as_bytes()[byte - 1] == b'\r' && text.as_bytes().get(byte) == Some(&b'\n') {
        return Err(EditRejection::InvalidLineEndingBoundary);
    }
    Ok(())
}
