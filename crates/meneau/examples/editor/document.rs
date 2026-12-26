//! The example application owns storage, versioning, policy and undo history.
use meneau::editor::*;
use std::ops::Range;
struct Change {
    range: Range<RawByteOffset>,
    replacement: String,
}

pub struct Document {
    pub text: String,
    lines: Vec<usize>,
    rev: Revision,
    undo: Vec<Change>,
    redo: Vec<Change>,
}
impl DocumentSnapshot for Document {
    fn document_id(&self) -> DocumentId {
        DocumentId(1)
    }
    fn revision(&self) -> Revision {
        self.rev
    }
    fn byte_len(&self) -> RawByteOffset {
        RawByteOffset(self.text.len())
    }
    fn line_count(&self) -> usize {
        self.lines.len()
    }
    fn line_start(&self, line: usize) -> Option<RawByteOffset> {
        self.lines.get(line).copied().map(RawByteOffset)
    }
    fn offset_to_line(&self, p: RawByteOffset) -> Option<usize> {
        if !is_boundary(&self.text, p) {
            return None;
        }
        self.lines.partition_point(|&i| i <= p.0).checked_sub(1)
    }
    fn read(&self, r: Range<RawByteOffset>) -> Option<TextSlice<'_>> {
        if !is_boundary(&self.text, r.start) || !is_boundary(&self.text, r.end) {
            return None;
        }
        Some(TextSlice {
            start: r.start,
            text: self.text.get(r.start.0..r.end.0)?,
        })
    }
}
impl Document {
    pub fn new(text: String) -> Self {
        let lines = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        Self {
            text,
            lines,
            rev: Revision(0),
            undo: vec![],
            redo: vec![],
        }
    }
    pub fn apply(&mut self, request: EditRequest) -> Result<EditCommit, EditRejection> {
        request.validate(self)?;
        let next = self
            .rev
            .0
            .checked_add(1)
            .ok_or(EditRejection::RejectedByOwner)?;
        let (op, undo, redo) = match request.intent {
            EditIntent::ReplaceRange(range, replacement) => {
                (Change { range, replacement }, false, false)
            }
            EditIntent::Undo => (
                self.undo.pop().ok_or(EditRejection::RejectedByOwner)?,
                true,
                false,
            ),
            EditIntent::Redo => (
                self.redo.pop().ok_or(EditRejection::RejectedByOwner)?,
                false,
                true,
            ),
            _ => return Err(EditRejection::RejectedByOwner),
        };
        let start = op.range.start.0;
        let end = op.range.end.0;
        let inserted_bytes = op.replacement.len();
        let inverse = Change {
            range: op.range.start..RawByteOffset(start + inserted_bytes),
            replacement: self.text[start..end].to_owned(),
        };
        let first = self.lines.partition_point(|&i| i <= start);
        let last = self.lines.partition_point(|&i| i <= end);
        let added: Vec<_> = op
            .replacement
            .match_indices('\n')
            .map(|(i, _)| start + i + 1)
            .collect();
        let affected_lines = first - 1..first + added.len();
        if inserted_bytes != end - start {
            for pos in &mut self.lines[last..] {
                *pos = *pos - (end - start) + inserted_bytes;
            }
        }
        if first != last || !added.is_empty() {
            self.lines.splice(first..last, added);
        }
        self.text.replace_range(start..end, &op.replacement);
        if undo {
            self.redo.push(inverse)
        } else {
            if !redo {
                self.redo.clear()
            }
            self.undo.push(inverse)
        }
        let delta = TextDelta {
            replaced: op.range,
            inserted_bytes,
        };
        let old_revision = self.rev;
        self.rev = Revision(next);
        let caret = self.snap_forward(RawByteOffset(start + inserted_bytes));
        Ok(EditCommit {
            document: self.document_id(),
            origin_view: request.view,
            old_revision,
            new_revision: self.rev,
            delta,
            affected_lines,
            origin_selection: RawSelection::caret(caret),
        })
    }
    pub fn snap_forward(&self, offset: RawByteOffset) -> RawByteOffset {
        let mut p = offset.0.min(self.text.len());
        while p < self.text.len() && !is_boundary(&self.text, RawByteOffset(p)) {
            p += 1
        }
        RawByteOffset(p)
    }
    pub fn window(&self, line: usize, first: usize, bytes: usize) -> Option<TextSlice<'_>> {
        let start = self.line_start(line)?.0;
        let end = self.line_start(line + 1).unwrap_or(self.byte_len()).0;
        if first == 0 && end - start <= bytes {
            let slice = self.read_lines(line..line + 1)?;
            return Some(TextSlice {
                start: slice.start,
                text: slice.text.trim_end_matches(['\r', '\n']),
            });
        }
        let a = self
            .snap_forward(RawByteOffset(start.saturating_add(first).min(end)))
            .0;
        let mut b = a.saturating_add(bytes).min(end);
        while b > a && !is_boundary(&self.text, RawByteOffset(b)) {
            b -= 1
        }
        let slice =
            self.read_line_window(line, LineByteOffset(a - start)..LineByteOffset(b - start))?;
        Some(TextSlice {
            start: slice.start,
            text: slice.text.trim_end_matches(['\r', '\n']),
        })
    }
}
