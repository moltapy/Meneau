use super::projection::{Mapping, Projection, check_boundary};
use super::*;
use crate::runtime::SlotId;
use std::collections::HashSet;

/// Stable identity of an application-owned document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DocumentKey(pub u64);
/// Identity of one editor mount. Allocate a new key when reusing a tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ViewKey(pub u64);

/// A proposal against a specific immutable revision.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
#[non_exhaustive]
pub struct EditRequest {
    /// Document to edit.
    pub document: DocumentKey,
    /// Originating mount.
    pub view: ViewKey,
    /// Revision to check immediately before committing.
    pub expected_revision: u64,
    /// Owner-side operation.
    pub intent: EditIntent,
    /// Optional post-edit selection relative to the LF-normalized replacement
    /// text (`0..=text.len()`) for [`EditIntent::ReplaceRange`].
    ///
    /// Preserves caret placement for compound editor actions such as
    /// auto-closing brackets (`(` -> `()` with caret at byte `1`), auto-indent,
    /// and line moves. Use [`EditRequest::resolve_selection`] to map this into
    /// absolute raw document offsets (accounting for CRLF expansion).
    pub suggested_selection: Option<TextSelection>,
}
impl EditRequest {
    /// Creates an edit request without a post-edit selection override.
    pub fn new(
        document: DocumentKey,
        view: ViewKey,
        expected_revision: u64,
        intent: EditIntent,
    ) -> Self {
        Self {
            document,
            view,
            expected_revision,
            intent,
            suggested_selection: None,
        }
    }

    /// Attaches an LF-normalized selection relative to the replacement text.
    pub fn with_suggested_selection(mut self, selection: TextSelection) -> Self {
        self.suggested_selection = Some(selection);
        self
    }

    /// Maps [`Self::suggested_selection`] into absolute raw document byte
    /// offsets given the replacement's starting byte (`applied_start`) and the
    /// raw bytes actually inserted into the document (`inserted_raw`, which may
    /// use LF or CRLF line endings).
    ///
    /// Returns a collapsed caret at `applied_start + inserted_raw.len()` when
    /// this request is not a [`EditIntent::ReplaceRange`], when no suggested
    /// selection was attached, or when either endpoint is out of range, splits
    /// a UTF-8 scalar, or overflows `usize`.
    pub fn resolve_selection(&self, applied_start: usize, inserted_raw: &str) -> TextSelection {
        let fallback_end = applied_start.saturating_add(inserted_raw.len());
        if !matches!(self.intent, EditIntent::ReplaceRange { .. }) {
            return TextSelection::caret(fallback_end);
        }
        let Some(suggested) = self.suggested_selection else {
            return TextSelection::caret(fallback_end);
        };
        let map_lf_to_raw = |lf_offset: usize| -> Option<usize> {
            let mut lf_pos = 0usize;
            let mut raw_pos = 0usize;
            let bytes = inserted_raw.as_bytes();
            while raw_pos < bytes.len() && lf_pos < lf_offset {
                if bytes[raw_pos] == b'\r' && bytes.get(raw_pos + 1) == Some(&b'\n') {
                    raw_pos += 2;
                    lf_pos += 1;
                } else {
                    raw_pos += 1;
                    lf_pos += 1;
                }
            }
            if lf_pos == lf_offset && inserted_raw.is_char_boundary(raw_pos) {
                applied_start.checked_add(raw_pos)
            } else {
                None
            }
        };
        match (
            map_lf_to_raw(suggested.anchor()),
            map_lf_to_raw(suggested.focus()),
        ) {
            (Some(anchor), Some(focus)) => TextSelection::new(anchor, focus),
            _ => TextSelection::caret(fallback_end),
        }
    }

    /// Resolves the post-edit selection like [`Self::resolve_selection`] and
    /// snaps both endpoints to valid Unicode grapheme and CRLF boundaries
    /// inside the full post-edit backing document (`post_document`).
    ///
    /// Prefer this over [`Self::resolve_selection`] whenever an edit may merge
    /// adjacent characters across the replacement boundary into a single
    /// grapheme cluster (for example deleting a line break between `e` and a
    /// combining accent, or inserting a ZWJ joiner).
    pub fn resolve_selection_in_document(
        &self,
        applied_start: usize,
        inserted_raw: &str,
        post_document: &str,
    ) -> TextSelection {
        let raw = self.resolve_selection(applied_start, inserted_raw);
        TextSelection::new(
            snap_document_boundary(post_document, raw.anchor()),
            snap_document_boundary(post_document, raw.focus()),
        )
    }

    /// Validate a request at the commit boundary of a contiguous backing
    /// store. The owner must also check writability, history and liveness.
    pub fn validate(
        &self,
        document: DocumentKey,
        view: ViewKey,
        revision: u64,
        raw: &str,
    ) -> Result<(), EditRejection> {
        if self.document != document {
            return Err(EditRejection::WrongDocument);
        }
        if self.view != view {
            return Err(EditRejection::WrongView);
        }
        if self.expected_revision != revision {
            return Err(EditRejection::StaleRevision);
        }
        if let EditIntent::ReplaceRange { range, .. } = &self.intent {
            if range.start > range.end {
                return Err(EditRejection::InvalidRange);
            }
            check_boundary(raw, range.start)?;
            check_boundary(raw, range.end)?;
        }
        Ok(())
    }
}

/// Operations on the authoritative document.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum EditIntent {
    /// Replace an absolute range.
    ReplaceRange {
        /// Raw half-open UTF-8 byte range.
        range: Range<usize>,
        /// Replacement text. The owner selects the line-ending policy.
        text: SharedString,
    },
    /// Undo using the owner's history.
    Undo,
    /// Redo using the owner's history.
    Redo,
}

/// Reply from the authoritative store.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum EditOutcome {
    /// A new snapshot must now be published via [ControlledTextArea::update].
    Applied {
        /// Revision after committing.
        revision: u64,
        /// Absolute selection for the originating view.
        selection: TextSelection,
    },
    /// No changes to the authoritative document.
    Rejected {
        /// Current revision if available.
        current_revision: Option<u64>,
        /// Cause of rejection.
        reason: EditRejection,
    },
}

/// Reason an edit was not accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum EditRejection {
    /// Identity mismatch.
    #[error("wrong document")]
    WrongDocument,
    /// Another view or generation.
    #[error("wrong view")]
    WrongView,
    /// Revision changed since the request was prepared.
    #[error("stale revision")]
    StaleRevision,
    /// Reversed or out-of-bounds range.
    #[error("invalid byte range")]
    InvalidRange,
    /// A UTF-8 scalar was split.
    #[error("invalid UTF-8 boundary")]
    InvalidUtf8Boundary,
    /// A CRLF sequence was split.
    #[error("invalid line ending boundary")]
    InvalidLineEndingBoundary,
    /// Owner disabled editing.
    #[error("read only")]
    ReadOnly,
    /// Nothing to undo or redo.
    #[error("history unavailable")]
    HistoryUnavailable,
    /// Invalid or repeated acknowledgement.
    #[error("conflicting edit")]
    Conflict,
    /// Editor or document closed.
    #[error("editor closed")]
    Closed,
}

/// Single-use acknowledgement identity tied to the generational arena slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EditTicket {
    mount: SlotId,
    revision: u64,
    sequence: u64,
}
/// Subscription payload for a pending edit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingEdit {
    /// Return unchanged when resolving the request.
    pub ticket: EditTicket,
    /// Validate at the authoritative commit boundary.
    pub request: EditRequest,
}

// The platform only carries the text of Commit. Preserve the source identity
// separately from the visual preedit, which winit clears before committing.
struct Composition {
    id: u64,
    mount: SlotId,
    document: DocumentKey,
    view: ViewKey,
    revision: u64,
    range: Range<usize>,
    phase: CompositionPhase,
}

#[derive(PartialEq)]
enum CompositionPhase {
    Preediting,
    WaitingForCommit,
    Cancelled,
    StaleCommit,
}

enum Publication {
    Update,
    Applied(EditTicket),
    Resync,
}

pub(super) struct Binding {
    composition_id: u64,
    composition: Option<Composition>,
    document: DocumentKey,
    view: ViewKey,
    map: Mapping,
    sequence: u64,
    pending: HashSet<u64>,
    awaiting: Option<(u64, TextSelection)>,
}

impl TextAreaModel {
    pub(super) fn absolute(&self, local: usize) -> usize {
        self.controlled
            .as_ref()
            .map_or(local, |c| c.map.absolute(local))
    }
    pub(super) fn checked_absolute(&self, local: usize) -> Result<usize, EditRejection> {
        let text = self.committed.as_str();
        self.controlled.as_ref().map_or_else(
            || {
                if local > text.len() {
                    Err(EditRejection::InvalidRange)
                } else if !text.is_char_boundary(local) {
                    Err(EditRejection::InvalidUtf8Boundary)
                } else {
                    Ok(local)
                }
            },
            |c| c.map.checked_absolute(text, local),
        )
    }
    pub(super) fn local_from_absolute(&self, absolute: usize) -> Result<usize, EditRejection> {
        self.controlled.as_ref().map_or_else(
            || {
                let text = self.committed.as_str();
                if absolute <= text.len() && text.is_char_boundary(absolute) {
                    Ok(absolute)
                } else {
                    Err(EditRejection::InvalidRange)
                }
            },
            |c| c.map.local(absolute),
        )
    }
    pub(super) fn controlled_lines(&self) -> Option<Range<usize>> {
        self.controlled.as_ref().map(|c| c.map.lines())
    }
    pub(super) fn begin_composition(&mut self, mount: SlotId, range: Range<usize>) {
        if let Some(b) = &mut self.controlled {
            b.composition_id = b.composition_id.wrapping_add(1);
            b.composition = Some(Composition {
                id: b.composition_id,
                mount,
                document: b.document,
                view: b.view,
                revision: self.revision,
                range,
                phase: CompositionPhase::Preediting,
            });
        }
    }

    pub(super) fn clear_composition(&mut self) {
        if let Some(b) = &mut self.controlled {
            b.composition = None;
        }
    }

    pub(super) fn end_preedit(&mut self, empty_preedit: bool) {
        use CompositionPhase::*;
        if let Some(session) = self
            .controlled
            .as_mut()
            .and_then(|b| b.composition.as_mut())
        {
            session.phase = match (&session.phase, empty_preedit) {
                (Preediting, true) | (WaitingForCommit, true) => WaitingForCommit,
                (Preediting, false) | (Cancelled, false) => Cancelled,
                _ => StaleCommit,
            };
        }
    }

    pub(super) fn accept_commit(&mut self, text: &str, cx: &mut EntityContext<'_, Self>) -> bool {
        let Some(b) = &mut self.controlled else {
            return true;
        };
        let Some(session) = b.composition.take() else {
            return true;
        };
        // No empty preedit was received before cancellation. The platform's
        // next bare commit is a direct insertion, unrelated to that session.
        if session.phase == CompositionPhase::Cancelled {
            return true;
        }
        let reason = if session.mount != cx.entity_id() || session.view != b.view {
            EditRejection::WrongView
        } else if session.document != b.document {
            EditRejection::WrongDocument
        } else if session.revision != self.revision {
            EditRejection::StaleRevision
        } else if session.id != b.composition_id || session.phase == CompositionPhase::StaleCommit {
            EditRejection::Conflict
        } else {
            return true;
        };
        cx.emit(TextAreaEvent::EditRejected {
            request: EditRequest::new(
                session.document,
                session.view,
                session.revision,
                EditIntent::ReplaceRange {
                    range: session.range,
                    text: text.into(),
                },
            ),
            reason,
        });
        false
    }

    pub(super) fn propose_input(&mut self, intent: EditIntent, cx: &mut EntityContext<'_, Self>) {
        self.propose_input_with_selection(intent, None, cx);
    }

    pub(super) fn propose_input_with_selection(
        &mut self,
        intent: EditIntent,
        suggested_selection: Option<TextSelection>,
        cx: &mut EntityContext<'_, Self>,
    ) {
        if let Err(reason) = self.propose(intent.clone(), suggested_selection, cx)
            && let Some(b) = &self.controlled
        {
            cx.emit(TextAreaEvent::EditRejected {
                request: EditRequest {
                    document: b.document,
                    view: b.view,
                    expected_revision: self.revision,
                    intent,
                    suggested_selection,
                },
                reason,
            });
        }
    }

    fn propose(
        &mut self,
        intent: EditIntent,
        suggested_selection: Option<TextSelection>,
        cx: &mut EntityContext<'_, Self>,
    ) -> Result<(), EditRejection> {
        let binding = self.controlled.as_mut().ok_or(EditRejection::Closed)?;
        if binding.awaiting.is_some() {
            return Err(EditRejection::Conflict);
        }
        binding.sequence = binding
            .sequence
            .checked_add(1)
            .ok_or(EditRejection::Conflict)?;
        binding.pending.insert(binding.sequence);
        cx.emit(TextAreaEvent::EditRequested(PendingEdit {
            ticket: EditTicket {
                mount: cx.entity_id(),
                revision: self.revision,
                sequence: binding.sequence,
            },
            request: EditRequest {
                document: binding.document,
                view: binding.view,
                expected_revision: self.revision,
                intent,
                suggested_selection,
            },
        }));
        Ok(())
    }
}

/// Mount for a bounded projection. Subscribe to [TextAreaEvent] on its model,
/// validate each [EditRequest] against the live owner and acknowledge once.
///
/// Platform commits have no session tag. An empty preedit binds the following
/// commit to the preceding composition even across a snapshot change. Cancelling
/// a visible preedit without that marker allows a bare commit as new input.
/// A new nonempty preedit or IME activation begins a fresh session.
#[derive(Clone)]
#[must_use]
pub struct ControlledTextArea {
    model: Entity<TextAreaModel>,
}
impl ControlledTextArea {
    /// Mount a validated projection. Keys cannot change during its lifetime.
    pub fn new(
        snapshot: &dyn TextSnapshot,
        projection: ProjectionSpec,
        cx: &mut AppContext,
    ) -> Result<Self, ProjectionError> {
        let p = Projection::read(snapshot, &projection)?;
        let model = cx.new_entity(|cx| {
            let mut m = TextAreaModel::new(p.edit.text(), cx);
            m.revision = p.revision;
            m.edit = p.edit;
            m.last_selection = m.edit.selection();
            m.cursor_pos_signal.set(m.cursor_line_col(), cx.app());
            m.controlled = Some(Binding {
                composition_id: 0,
                composition: None,
                document: p.document,
                view: projection.view,
                map: p.map,
                sequence: 0,
                pending: HashSet::new(),
                awaiting: None,
            });
            m
        });
        Ok(Self { model })
    }

    /// Binds a mount-scoped view action observing typed [`TextAreaEvent`] emissions
    /// (including [`TextAreaEvent::EditRequested`] and [`TextAreaEvent::EditRejected`]).
    ///
    /// The returned [`BoundControlledTextArea`] renders directly as a
    /// [`UiElement`](crate::runtime::UiElement) or exposes its [`TextArea`] builder
    /// via [`BoundControlledTextArea::element`].
    pub fn on_event(
        &self,
        action: crate::runtime::transaction::UiAction<TextAreaEvent>,
    ) -> BoundControlledTextArea {
        BoundControlledTextArea {
            area: self.element().on_event(action),
        }
    }
    /// Publish a snapshot after a successful edit, a scroll or an external update.
    pub fn update(
        &self,
        snapshot: &dyn TextSnapshot,
        projection: ProjectionSpec,
        cx: &mut AppContext,
    ) -> Result<(), ProjectionError> {
        self.publish(snapshot, projection, Publication::Update, cx)
    }

    /// Acknowledge an applied ticket and install its new revision and selection
    /// in one update. A failed validation leaves the ticket available to retry.
    pub fn resolve_and_update(
        &self,
        ticket: EditTicket,
        snapshot: &dyn TextSnapshot,
        projection: ProjectionSpec,
        cx: &mut AppContext,
    ) -> Result<(), ProjectionError> {
        self.publish(snapshot, projection, Publication::Applied(ticket), cx)
    }

    /// Publish an authoritative revision after the owner coalesced updates.
    /// Only a revision newer than the outstanding acknowledgement can
    /// supersede its selection. Normal identity and monotonicity checks apply.
    pub fn resync(
        &self,
        snapshot: &dyn TextSnapshot,
        projection: ProjectionSpec,
        cx: &mut AppContext,
    ) -> Result<(), ProjectionError> {
        self.publish(snapshot, projection, Publication::Resync, cx)
    }

    fn publish(
        &self,
        snapshot: &dyn TextSnapshot,
        projection: ProjectionSpec,
        publication: Publication,
        cx: &mut AppContext,
    ) -> Result<(), ProjectionError> {
        let p = Projection::read(snapshot, &projection)?;
        self.model
            .update(cx, |m, cx| {
                let binding = m.controlled.as_mut().ok_or(ProjectionError::Closed)?;
                if binding.document != p.document {
                    return Err(ProjectionError::WrongDocument);
                }
                if binding.view != projection.view {
                    return Err(ProjectionError::WrongView);
                }
                if let Publication::Applied(ticket) = publication {
                    if ticket.mount != cx.entity_id() {
                        return Err(ProjectionError::WrongView);
                    }
                    if ticket.revision != m.revision
                        || p.revision <= m.revision
                        || !binding.pending.contains(&ticket.sequence)
                    {
                        return Err(ProjectionError::Conflict);
                    }
                }
                if p.revision < m.revision
                    || (p.revision == m.revision && !binding.map.agrees_with(&p.map))
                    || binding.awaiting.is_some_and(|expected| {
                        expected != (p.revision, projection.selection)
                            && !(matches!(publication, Publication::Resync)
                                && p.revision > expected.0)
                    })
                {
                    return Err(ProjectionError::Conflict);
                }
                if p.revision == m.revision
                    && binding.map == p.map
                    && m.last_selection == p.edit.selection()
                {
                    return Ok(());
                }
                if p.revision != m.revision {
                    binding.pending.clear();
                    binding.awaiting = None;
                }
                binding.map = p.map;
                m.cancel_preedit(cx);
                m.revision = p.revision;
                m.edit = p.edit;
                m.committed = m.edit.text().into();
                m.last_selection = m.edit.selection();
                m.goal_x = None;
                m.rebuild_line_index();
                m.sync_signals(cx, false);
                Ok(())
            })
            .ok_or(ProjectionError::Closed)?
    }
    /// Model for event subscriptions.
    pub fn model(&self) -> &Entity<TextAreaModel> {
        &self.model
    }
    /// Current selection in absolute raw document UTF-8 byte offsets.
    pub fn document_selection(&self, cx: &AppContext) -> Option<TextSelection> {
        self.model.read(cx).map(TextAreaModel::document_selection)
    }
    /// Translates an absolute raw document UTF-8 byte offset inside the mounted
    /// projection into a local LF-normalized byte offset.
    pub fn document_to_local_byte(
        &self,
        byte: usize,
        cx: &AppContext,
    ) -> Result<usize, EditRejection> {
        let model = self.model.read(cx).ok_or(EditRejection::Closed)?;
        model.document_to_local_byte(byte)
    }
    /// Translates a local LF-normalized byte offset inside the mounted
    /// projection into an absolute raw document UTF-8 byte offset.
    pub fn local_to_document_byte(
        &self,
        byte: usize,
        cx: &AppContext,
    ) -> Result<usize, EditRejection> {
        let model = self.model.read(cx).ok_or(EditRejection::Closed)?;
        model.local_to_document_byte(byte)
    }
    /// Zero-based half-open line range currently mounted in this projection.
    pub fn projection_lines(&self, cx: &AppContext) -> Option<Range<usize>> {
        self.model
            .read(cx)
            .and_then(TextAreaModel::controlled_lines)
    }
    /// Interactive text area for this view.
    pub fn element(&self) -> TextArea {
        text_area(&self.model)
    }
    /// Request an edit using raw document offsets inside the mounted projection.
    pub fn replace(
        &self,
        range: Range<usize>,
        text: &str,
        cx: &mut AppContext,
    ) -> Result<(), EditRejection> {
        self.request(
            EditIntent::ReplaceRange {
                range,
                text: text.into(),
            },
            cx,
        )
    }
    /// Request replacement or application-owned history navigation.
    pub fn request(&self, intent: EditIntent, cx: &mut AppContext) -> Result<(), EditRejection> {
        self.model
            .update(cx, |m, cx| {
                let binding = m.controlled.as_ref().ok_or(EditRejection::Closed)?;
                if let EditIntent::ReplaceRange { range, .. } = &intent {
                    if range.start > range.end {
                        return Err(EditRejection::InvalidRange);
                    }
                    binding.map.local(range.start)?;
                    binding.map.local(range.end)?;
                }
                m.propose(intent, None, cx)?;
                m.cancel_preedit(cx);
                Ok(())
            })
            .ok_or(EditRejection::Closed)?
    }
    /// Convert a local UTF-16 code-unit offset in the normalized projection
    /// into an absolute UTF-8 byte offset, rejecting split surrogate pairs.
    pub fn utf16_to_document(
        &self,
        offset: usize,
        cx: &AppContext,
    ) -> Result<usize, EditRejection> {
        let m = self.model.read(cx).ok_or(EditRejection::Closed)?;
        let local =
            TextEdit::checked_utf16_to_byte(m.text(), offset).ok_or(EditRejection::InvalidRange)?;
        Ok(m.absolute(local))
    }
    /// Consume an acknowledgement once. Applied replies lock out further
    /// proposals until a matching snapshot and selection are published.
    /// During this gap user edits emit [TextAreaEvent::EditRejected].
    /// Prefer [Self::resolve_and_update] when the snapshot is available.
    pub fn resolve(
        &self,
        ticket: EditTicket,
        outcome: EditOutcome,
        cx: &mut AppContext,
    ) -> Result<(), EditRejection> {
        if ticket.mount != self.model.id() {
            return Err(EditRejection::WrongView);
        }
        self.model
            .update(cx, |m, _| {
                let binding = m.controlled.as_mut().ok_or(EditRejection::Closed)?;
                if ticket.revision != m.revision {
                    return Err(EditRejection::StaleRevision);
                }
                if !binding.pending.contains(&ticket.sequence) {
                    return Err(EditRejection::Conflict);
                }
                match outcome {
                    EditOutcome::Applied {
                        revision,
                        selection,
                    } => {
                        if revision <= m.revision {
                            return Err(EditRejection::StaleRevision);
                        }
                        binding.awaiting = Some((revision, selection));
                        binding.pending.clear();
                    }
                    EditOutcome::Rejected { .. } => {
                        binding.pending.remove(&ticket.sequence);
                    }
                }
                Ok(())
            })
            .ok_or(EditRejection::Closed)?
    }
}

/// Action-bound [`ControlledTextArea`] view element returned by [`ControlledTextArea::on_event`].
#[must_use]
pub struct BoundControlledTextArea {
    area: TextArea,
}

impl BoundControlledTextArea {
    /// Sets a stable identity for hit testing and semantic automation.
    pub fn key(mut self, key: impl Into<crate::runtime::InteractKey>) -> Self {
        self.area = self.area.key(key);
        self
    }

    /// Replaces the mount-scoped view action observing typed [`TextAreaEvent`] emissions.
    pub fn on_event(
        mut self,
        action: crate::runtime::transaction::UiAction<TextAreaEvent>,
    ) -> Self {
        self.area = self.area.on_event(action);
        self
    }

    /// Unwraps the underlying [`TextArea`] builder with the event action bound.
    pub fn element(self) -> TextArea {
        self.area
    }
}

impl crate::runtime::element::UiElement for BoundControlledTextArea {
    type RequestLayoutState = TextAreaLayoutState;
    type PrepaintState = TextAreaPrepaintState;

    fn request_layout(
        &mut self,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> (meneau_core::Element, Self::RequestLayoutState) {
        self.area.request_layout(window, cx)
    }

    fn prepaint(
        &mut self,
        bounds: Rect,
        node: &meneau_core::LayoutNode,
        layout: &mut Self::RequestLayoutState,
        window: &mut WindowContext,
        cx: &mut AppContext,
    ) -> Self::PrepaintState {
        self.area.prepaint(bounds, node, layout, window, cx)
    }

    fn paint(
        &mut self,
        bounds: Rect,
        node: &meneau_core::LayoutNode,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut WindowContext,
        cx: &mut AppContext,
        scene: &mut meneau_core::Scene,
    ) {
        self.area
            .paint(bounds, node, layout, prepaint, window, cx, scene);
    }
}

/// Snaps a raw document byte offset to a valid UTF-8, CRLF, and grapheme
/// cluster boundary within `post_document` in O(line_len) time.
fn snap_document_boundary(post_document: &str, offset: usize) -> usize {
    let bytes = post_document.as_bytes();
    let mut pos = offset.min(bytes.len());
    while pos > 0 && !post_document.is_char_boundary(pos) {
        pos -= 1;
    }
    // Never land between '\r' and '\n'.
    if pos > 0 && bytes[pos - 1] == b'\r' && bytes.get(pos) == Some(&b'\n') {
        pos -= 1;
    }
    // Locate the enclosing line without CR/LF so grapheme snapping runs in
    // O(line_len) instead of scanning the whole document.
    let line_start = bytes[..pos]
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |i| i + 1);
    let mut line_end = bytes[pos..]
        .iter()
        .position(|&b| b == b'\n')
        .map_or(bytes.len(), |i| pos + i);
    if line_end > line_start && bytes[line_end - 1] == b'\r' {
        line_end -= 1;
    }
    if pos >= line_end {
        return pos;
    }
    let line = &post_document[line_start..line_end];
    let local = pos - line_start;
    let mut edit = TextEdit::multiline(line);
    edit.set_selection(local, local);
    line_start + edit.selection().focus()
}
