use crate::*;
/// Application document revision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Revision(pub u64);
/// Directional selection in the authoritative document.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RawSelection {
    /// Stationary end.
    pub anchor: RawByteOffset,
    /// Moving end.
    pub focus: RawByteOffset,
}
impl RawSelection {
    /// Collapsed selection at a boundary.
    pub fn caret(at: RawByteOffset) -> Self {
        Self {
            anchor: at,
            focus: at,
        }
    }
    /// Ordered interval to be replaced.
    pub fn range(self) -> Range<RawByteOffset> {
        self.anchor.min(self.focus)..self.anchor.max(self.focus)
    }
}
/// All mutations go through the owner, including history.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum EditIntent {
    /// Absolute raw range and replacement text.
    ReplaceRange(Range<RawByteOffset>, String),
    /// Undo the last accepted transaction.
    Undo,
    /// Replay an undone transaction.
    Redo,
}
/// One checked application request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditRequest {
    /// Document owner.
    pub document: DocumentId,
    /// Originating view.
    pub view: EditorViewId,
    /// Revision that produced this request.
    pub expected_revision: Revision,
    /// Requested mutation.
    pub intent: EditIntent,
}
/// Explicit rejection for stale, illegal or unauthorized operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum EditRejection {
    /// Expected and current revisions.
    StaleRevision(Revision, Revision),
    /// Wrong target.
    DocumentMismatch,
    /// Owner forbids writing.
    ReadOnly,
    /// Invalid character boundary or reversed range.
    InvalidBoundary,
    /// History or application policy did not permit this request.
    RejectedByOwner,
}
impl EditRequest {
    /// Verify identity, revision and the two cursor positions before changing storage.
    pub fn validate(&self, s: &impl DocumentSnapshot) -> Result<(), EditRejection> {
        if self.document != s.document_id() {
            return Err(EditRejection::DocumentMismatch);
        }
        if self.expected_revision != s.revision() {
            return Err(EditRejection::StaleRevision(
                self.expected_revision,
                s.revision(),
            ));
        }
        if let EditIntent::ReplaceRange(r, _) = &self.intent
            && (r.start > r.end
                || r.end > s.byte_len()
                || s.read(r.start..r.start).is_none()
                || s.read(r.end..r.end).is_none())
        {
            return Err(EditRejection::InvalidBoundary);
        }
        Ok(())
    }
}
/// Raw change expressed against the previous revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextDelta {
    /// Deleted range.
    pub replaced: Range<RawByteOffset>,
    /// Replacement length in raw UTF-8.
    pub inserted_bytes: usize,
}
/// A committed application transaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditCommit {
    /// Confirmed document.
    pub document: DocumentId,
    /// Revision before the edit.
    pub old_revision: Revision,
    /// Revision after the edit.
    pub new_revision: Revision,
    /// Position transform inputs.
    pub delta: TextDelta,
    /// New logical lines to invalidate.
    pub affected_lines: Range<usize>,
    /// Only the origin adopts the suggested selection.
    pub origin_view: EditorViewId,
    /// Accepted cursor or selection.
    pub origin_selection: RawSelection,
}
/// Right-biased cursor transformation for other views of the same document.
pub struct PositionTransform;
impl PositionTransform {
    /// A cursor in the deleted range follows the inserted material.
    pub fn map(p: RawByteOffset, d: &TextDelta) -> RawByteOffset {
        if p < d.replaced.start {
            return p;
        }
        RawByteOffset(
            d.replaced
                .start
                .0
                .saturating_add(d.inserted_bytes)
                .saturating_add(p.0.saturating_sub(d.replaced.end.0)),
        )
    }
    /// Preserve selection orientation.
    pub fn map_selection(sel: RawSelection, d: &TextDelta) -> RawSelection {
        RawSelection {
            anchor: Self::map(sel.anchor, d),
            focus: Self::map(sel.focus, d),
        }
    }
}
/// A single preedit lifetime. The host drops it on blur, cancellation or unmount.
#[derive(Clone, Debug)]
pub struct ImeCompositionSession {
    /// Live input mount.
    pub mount: MountId,
    /// Target document.
    pub document: DocumentId,
    /// Target view.
    pub view: EditorViewId,
    /// Last synchronized revision.
    pub base_revision: Revision,
    /// Range replaced only when the IME commits.
    pub selection: RawSelection,
    /// Overlay text. Never part of the authority before commit.
    pub preedit: String,
    /// UTF-8 cursor range inside the overlay.
    pub cursor: Option<Range<usize>>,
}
impl ImeCompositionSession {
    /// Migrate on disjoint edits. An overlap or gap consumes the session.
    pub fn rebase(session: &mut Option<Self>, commit: &EditCommit) -> bool {
        let Some(s) = session.as_mut() else {
            return false;
        };
        if s.document != commit.document {
            return true;
        }
        let edit = &commit.delta.replaced;
        let selected = s.selection.range();
        if s.base_revision != commit.old_revision
            || commit.new_revision <= commit.old_revision
            || (edit.start <= selected.end
                && (edit.end > selected.start || edit.is_empty() && edit.start >= selected.start))
        {
            *session = None;
            return false;
        }
        s.selection = PositionTransform::map_selection(s.selection, &commit.delta);
        s.base_revision = commit.new_revision;
        true
    }
    /// Consume the overlay before constructing the owner's edit request.
    pub fn commit(self, mount: MountId, text: String) -> Option<EditRequest> {
        (mount == self.mount).then(|| EditRequest {
            document: self.document,
            view: self.view,
            expected_revision: self.base_revision,
            intent: EditIntent::ReplaceRange(self.selection.range(), text),
        })
    }
    /// Translate a platform surrounding-text deletion. The owner validates boundaries.
    pub fn delete_surrounding(
        &self,
        before_bytes: usize,
        after_bytes: usize,
    ) -> Option<EditRequest> {
        let start = self.selection.focus.0.checked_sub(before_bytes)?;
        let end = self.selection.focus.0.checked_add(after_bytes)?;
        Some(EditRequest {
            document: self.document,
            view: self.view,
            expected_revision: self.base_revision,
            intent: EditIntent::ReplaceRange(
                RawByteOffset(start)..RawByteOffset(end),
                String::new(),
            ),
        })
    }
}
