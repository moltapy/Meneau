//! One view over an external document. No text or history is mirrored here.
use crate::*;
use std::sync::Arc;

/// A proposed owner transaction, stamped with the originating selection and mount.
#[derive(Debug)]
pub struct PendingEdit {
    request: EditRequest,
    selection: RawSelection,
    mount: MountId,
    lifetime: Arc<()>,
    generation: u64,
}
impl PendingEdit {
    /// Inspect without acknowledging the edit.
    pub fn request(&self) -> &EditRequest {
        &self.request
    }
    /// Validate again at the mutation boundary, including asynchronous delivery.
    pub fn resolve(
        self,
        view: &ControlledEditor,
        doc: &impl DocumentSnapshot,
    ) -> Result<EditRequest, EditRejection> {
        self.request.validate(doc)?;
        view.check(doc)?;
        if view.read_only {
            return Err(EditRejection::ReadOnly);
        }
        if self.request.view != view.view
            || !Arc::ptr_eq(&self.lifetime, &view.lifetime)
            || self.mount != view.mount
            || self.selection != view.selection
            || self.generation != view.generation
        {
            return Err(EditRejection::RejectedByOwner);
        }
        Ok(self.request)
    }
}

/// Selection and IME for one mounted view of an application-owned document.
/// Each remount requires a fresh mount ID. Forward commits to all sibling views.
pub struct ControlledEditor {
    document: DocumentId,
    view: EditorViewId,
    mount: MountId,
    revision: Revision,
    selection: RawSelection,
    ime: Option<ImeCompositionSession>,
    cancelled: bool,
    read_only: bool,
    lifetime: Arc<()>,
    generation: u64,
}

fn valid(doc: &impl DocumentSnapshot, s: RawSelection) -> bool {
    [s.anchor, s.focus]
        .into_iter()
        .all(|p| p <= doc.byte_len() && doc.read(p..p).is_some())
}
fn adjacent(doc: &impl DocumentSnapshot, p: RawByteOffset, forward: bool) -> Option<RawByteOffset> {
    let mut i = p.0;
    loop {
        i = if forward {
            i.checked_add(1)?
        } else {
            i.checked_sub(1)?
        };
        let at = RawByteOffset(i);
        if at > doc.byte_len() {
            return None;
        }
        if doc.read(at..at).is_some() {
            return Some(at);
        }
    }
}
impl ControlledEditor {
    /// Bind an independent selection to an existing snapshot.
    pub fn new(
        doc: &impl DocumentSnapshot,
        view: EditorViewId,
        mount: MountId,
        selection: RawSelection,
    ) -> Result<Self, EditRejection> {
        if !valid(doc, selection) {
            return Err(EditRejection::InvalidBoundary);
        }
        Ok(Self {
            document: doc.document_id(),
            view,
            mount,
            revision: doc.revision(),
            selection,
            ime: None,
            cancelled: false,
            read_only: false,
            lifetime: Arc::new(()),
            generation: 0,
        })
    }
    /// Verify the supplied snapshot before rendering or dispatch.
    pub fn check(&self, doc: &impl DocumentSnapshot) -> Result<(), EditRejection> {
        if self.document != doc.document_id() {
            return Err(EditRejection::DocumentMismatch);
        }
        if self.revision != doc.revision() {
            return Err(EditRejection::StaleRevision(self.revision, doc.revision()));
        }
        Ok(())
    }
    /// Mounted input lifetime.
    pub fn mount(&self) -> MountId {
        self.mount
    }
    /// Absolute directional selection.
    pub fn selection(&self) -> RawSelection {
        self.selection
    }
    /// Active overlay, never included in saved text or history.
    pub fn composition(&self) -> Option<&ImeCompositionSession> {
        self.ime.as_ref()
    }
    /// Prevent new and in-flight writes while retaining selection and copying.
    pub fn set_read_only(&mut self, value: bool) {
        if self.read_only != value {
            self.cancel();
            self.read_only = value;
        }
    }
    /// Cancel pending input on blur or unmount. Ignore late commits until a new preedit.
    pub fn cancel(&mut self) {
        self.generation = self
            .generation
            .checked_add(1)
            .expect("editor lifetime exhausted");
        self.ime = None;
        self.cancelled = true;
    }
    /// Change only the local selection, including reverse drag and accessibility selection.
    pub fn select(
        &mut self,
        doc: &impl DocumentSnapshot,
        s: RawSelection,
    ) -> Result<(), EditRejection> {
        self.check(doc)?;
        if !valid(doc, s) {
            return Err(EditRejection::InvalidBoundary);
        }
        if self.selection != s || self.ime.is_some() {
            let composing = self.ime.is_some() || self.cancelled;
            self.cancel();
            self.cancelled = composing;
            self.selection = s;
        }
        Ok(())
    }
    /// Prepare a mutation without modifying the snapshot or moving the caret.
    pub fn request(
        &self,
        doc: &impl DocumentSnapshot,
        intent: EditIntent,
    ) -> Result<PendingEdit, EditRejection> {
        self.check(doc)?;
        if self.read_only {
            return Err(EditRejection::ReadOnly);
        }
        if self.ime.is_some() {
            return Err(EditRejection::RejectedByOwner);
        }
        let request = EditRequest {
            document: self.document,
            view: self.view,
            expected_revision: self.revision,
            intent,
        };
        request.validate(doc)?;
        Ok(PendingEdit {
            request,
            selection: self.selection,
            mount: self.mount,
            lifetime: self.lifetime.clone(),
            generation: self.generation,
        })
    }
    /// Type, paste or replace the current selection through the document owner.
    pub fn replace(
        &self,
        doc: &impl DocumentSnapshot,
        text: impl Into<String>,
    ) -> Result<PendingEdit, EditRejection> {
        self.request(
            doc,
            EditIntent::ReplaceRange(self.selection.range(), text.into()),
        )
    }
    /// Delete the selection or one whole grapheme, including across CRLF.
    pub fn delete(
        &self,
        doc: &impl DocumentSnapshot,
        forward: bool,
    ) -> Result<Option<PendingEdit>, EditRejection> {
        self.check(doc)?;
        let mut range = self.selection.range();
        if range.is_empty() {
            let Some(other) = adjacent(doc, range.start, forward) else {
                return Ok(None);
            };
            if forward {
                range.end = other
            } else {
                range.start = other
            }
        }
        self.request(doc, EditIntent::ReplaceRange(range, String::new()))
            .map(Some)
    }
    /// Move the active end using logical lines and extended graphemes.
    pub fn navigate(
        &mut self,
        doc: &impl DocumentSnapshot,
        motion: Motion,
        extend: bool,
    ) -> Result<(), EditRejection> {
        self.check(doc)?;
        let s = self.selection;
        let p = s.focus;
        let row = doc
            .offset_to_line(p)
            .ok_or(EditRejection::InvalidBoundary)?;
        let start = doc.line_start(row).ok_or(EditRejection::InvalidBoundary)?;
        let end = |row| match doc.line_start(row + 1) {
            Some(next) => adjacent(doc, next, false).ok_or(EditRejection::InvalidBoundary),
            None => Ok(doc.byte_len()),
        };
        let focus = match motion {
            Motion::First => RawByteOffset(0),
            Motion::Last => doc.byte_len(),
            Motion::Home => start,
            Motion::End => end(row)?,
            Motion::Left | Motion::Right => {
                let right = matches!(motion, Motion::Right);
                if !extend && s.anchor != p {
                    if right {
                        s.range().end
                    } else {
                        s.range().start
                    }
                } else {
                    adjacent(doc, p, right).unwrap_or(p)
                }
            }
            Motion::Up | Motion::Down => {
                let dest = if matches!(motion, Motion::Up) {
                    row.saturating_sub(1)
                } else {
                    (row + 1).min(doc.line_count().saturating_sub(1))
                };
                let mut target = doc.line_start(dest).ok_or(EditRejection::InvalidBoundary)?;
                let limit = end(dest)?;
                let mut at = start;
                while at < p && target < limit {
                    at = adjacent(doc, at, true).ok_or(EditRejection::InvalidBoundary)?;
                    target = adjacent(doc, target, true).ok_or(EditRejection::InvalidBoundary)?;
                }
                target
            }
        };
        self.select(
            doc,
            RawSelection {
                anchor: if extend { s.anchor } else { focus },
                focus,
            },
        )
    }
    /// Re-enable direct IME commits when the platform establishes a new input session.
    pub fn enable_ime(&mut self, mount: MountId) -> Result<(), EditRejection> {
        if mount != self.mount {
            return Err(EditRejection::RejectedByOwner);
        }
        self.cancelled = false;
        Ok(())
    }
    /// Start or update composition. Empty preedit can precede a native commit.
    pub fn preedit(
        &mut self,
        mount: MountId,
        text: String,
        cursor: Option<Range<usize>>,
    ) -> Result<(), EditRejection> {
        if self.read_only {
            return Err(EditRejection::ReadOnly);
        }
        if mount != self.mount {
            return Err(EditRejection::RejectedByOwner);
        }
        if cursor
            .as_ref()
            .is_some_and(|r| text.get(r.clone()).is_none())
        {
            return Err(EditRejection::InvalidBoundary);
        }
        if text.is_empty() {
            self.ime = None;
            return Ok(());
        }
        if self.ime.is_none() {
            self.cancel();
        }
        self.cancelled = false;
        self.ime = Some(ImeCompositionSession {
            mount,
            document: self.document,
            view: self.view,
            selection: self.selection,
            base_revision: self.revision,
            preedit: text,
            cursor,
        });
        Ok(())
    }
    /// Deliver an IME result only to the active lifetime.
    pub fn commit_ime(
        &mut self,
        doc: &impl DocumentSnapshot,
        mount: MountId,
        text: String,
    ) -> Result<PendingEdit, EditRejection> {
        self.check(doc)?;
        if mount != self.mount || self.cancelled {
            return Err(EditRejection::RejectedByOwner);
        }
        self.ime = None;
        self.replace(doc, text)
    }
    /// Accept a contiguous owner commit. Return true when the platform must
    /// reset an overlapping composition. A revision gap requires a fresh view.
    pub fn observe(
        &mut self,
        doc: &impl DocumentSnapshot,
        c: &EditCommit,
    ) -> Result<bool, EditRejection> {
        if self.document != c.document || self.document != doc.document_id() {
            return Err(EditRejection::DocumentMismatch);
        }
        if self.revision != c.old_revision {
            return Err(EditRejection::StaleRevision(self.revision, c.old_revision));
        }
        if doc.revision() != c.new_revision
            || c.new_revision <= c.old_revision
            || c.delta.replaced.start > c.delta.replaced.end
        {
            return Err(EditRejection::RejectedByOwner);
        }
        let selection = if self.view == c.origin_view {
            c.origin_selection
        } else {
            let mapped = PositionTransform::map_selection(self.selection, &c.delta);
            let snap = |p| {
                if doc.read(p..p).is_some() {
                    p
                } else {
                    adjacent(doc, p, true).unwrap_or(p)
                }
            };
            RawSelection {
                anchor: snap(mapped.anchor),
                focus: snap(mapped.focus),
            }
        };
        if !valid(doc, selection) {
            return Err(EditRejection::InvalidBoundary);
        }
        let reset = self.ime.is_some()
            && (!ImeCompositionSession::rebase(&mut self.ime, c)
                || self.ime.as_ref().is_some_and(|i| i.selection != selection));
        if reset {
            self.cancel();
        }
        self.selection = selection;
        self.revision = c.new_revision;
        Ok(reset)
    }
}
