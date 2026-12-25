use super::TextInput;
use crate::{
    core::Clipboard,
    editor::{
        ControlledEditor, DocumentSnapshot, EditIntent, EditRejection, Motion, MountId,
        PendingEdit, RawByteOffset, RawSelection,
    },
    window::{
        SystemClipboard,
        winit::{
            event::{Ime, WindowEvent},
            keyboard::{Key, ModifiersState as Mods, NamedKey as K},
        },
    },
};

/// Result of delivering native input to a controlled editor.
#[derive(Debug)]
#[non_exhaustive]
pub enum EditorResponse {
    /// Continue ordinary shortcut or widget routing.
    Ignored,
    /// Reproject selection or composition. Document contents have not changed.
    Refresh,
    /// Ask the application to validate and commit this edit.
    Edit(PendingEdit),
}
impl TextInput {
    /// Route the active kernel editor, including IME lifetime checks. Forward
    /// focus changes to the outgoing editor as well, before discarding it.
    pub fn route_controlled(
        self,
        k: &mut crate::kernel::Kernel,
        view: &mut ControlledEditor,
        doc: &impl DocumentSnapshot,
        event: &WindowEvent,
        mods: Mods,
    ) -> Result<EditorResponse, EditRejection> {
        let mount = view.mount();
        let active = k
            .focus()
            .and_then(|id| k.node(id))
            .is_some_and(|n| n.mount == mount);
        let cancel = matches!(
            event,
            WindowEvent::Focused(false) | WindowEvent::Ime(Ime::Disabled)
        );
        let composing = view.composition().is_some();
        if !active && !cancel {
            if composing {
                view.cancel();
                return Ok(EditorResponse::Refresh);
            }
            return Ok(EditorResponse::Ignored);
        }
        let response = self.handle_controlled(view, doc, mount, event, mods);
        if composing && view.composition().is_none() {
            k.finish_ime(mount);
        } else if !composing && view.composition().is_some() && !k.begin_ime(mount) {
            view.cancel();
            return Err(EditRejection::RejectedByOwner);
        }
        response
    }
    /// Route input for a focused mounted editor. Pass blur and IME cancellation
    /// before retiring a mount. The caller owns clipboard policy for custom commands.
    pub fn handle_controlled(
        self,
        view: &mut ControlledEditor,
        doc: &impl DocumentSnapshot,
        mount: MountId,
        event: &WindowEvent,
        mods: Mods,
    ) -> Result<EditorResponse, EditRejection> {
        use EditorResponse::*;
        if mount != view.mount() {
            return Err(EditRejection::RejectedByOwner);
        }
        if matches!(
            event,
            WindowEvent::Focused(false) | WindowEvent::Ime(Ime::Disabled)
        ) {
            view.cancel();
            return Ok(Refresh);
        }
        view.check(doc)?;
        let insert = |v: &mut ControlledEditor, text: &str, ime: bool| {
            let mut text = text.replace("\r\n", "\n").replace('\r', "\n");
            if !self.multiline {
                text = text.replace('\n', " ");
            }
            let range = v.selection().range();
            if (doc.byte_len().0 - (range.end.0 - range.start.0)).saturating_add(text.len())
                > self.limit
            {
                if ime {
                    v.cancel();
                }
                return Err(EditRejection::RejectedByOwner);
            }
            if ime {
                v.commit_ime(doc, mount, text)
            } else {
                v.replace(doc, text)
            }
            .map(Edit)
        };
        let key = match event {
            WindowEvent::Ime(Ime::Enabled) => {
                view.enable_ime(mount)?;
                return Ok(Refresh);
            }
            WindowEvent::Ime(Ime::Preedit(text, cursor)) => {
                view.preedit(mount, text.clone(), cursor.map(|(a, b)| a..b))?;
                return Ok(Refresh);
            }
            WindowEvent::Ime(Ime::Commit(text)) => return insert(view, text, true),
            WindowEvent::KeyboardInput { event, .. }
                if event.state.is_pressed() && view.composition().is_none() =>
            {
                event
            }
            _ => return Ok(Ignored),
        };
        let primary = if cfg!(target_os = "macos") {
            mods.super_key()
        } else {
            mods.control_key() && !mods.alt_key()
        };
        match &key.logical_key {
            Key::Character(s) if primary => match s.to_ascii_lowercase().as_str() {
                "a" => view.select(
                    doc,
                    RawSelection {
                        anchor: RawByteOffset(0),
                        focus: doc.byte_len(),
                    },
                )?,
                "z" if !mods.shift_key() => return view.request(doc, EditIntent::Undo).map(Edit),
                "y" | "z" => return view.request(doc, EditIntent::Redo).map(Edit),
                "x" | "c" => {
                    let range = view.selection().range();
                    if range.is_empty() {
                        return Ok(Ignored);
                    }
                    let cut = if s.eq_ignore_ascii_case("x") {
                        Some(view.replace(doc, "")?)
                    } else {
                        None
                    };
                    let text = doc.read(range).ok_or(EditRejection::InvalidBoundary)?.text;
                    SystemClipboard::new()
                        .write_text_result(text)
                        .map_err(|_| EditRejection::RejectedByOwner)?;
                    if let Some(p) = cut {
                        return Ok(Edit(p));
                    }
                }
                "v" => {
                    let text = SystemClipboard::new()
                        .read_text()
                        .ok_or(EditRejection::RejectedByOwner)?;
                    return insert(view, &text, false);
                }
                _ => return Ok(Ignored),
            },
            Key::Character(s) => {
                let text = key.text.as_deref().unwrap_or(s);
                if text.is_empty() || text.chars().any(char::is_control) {
                    return Ok(Ignored);
                }
                return insert(view, text, false);
            }
            Key::Named(k) => {
                let motion = match k {
                    K::Space if !primary => return insert(view, " ", false),
                    K::Enter if self.multiline => return insert(view, "\n", false),
                    K::Delete | K::Backspace => {
                        return Ok(view.delete(doc, *k == K::Delete)?.map_or(Refresh, Edit));
                    }
                    K::ArrowLeft => Motion::Left,
                    K::ArrowRight => Motion::Right,
                    K::ArrowUp if self.multiline => Motion::Up,
                    K::ArrowDown if self.multiline => Motion::Down,
                    K::Home if primary => Motion::First,
                    K::End if primary => Motion::Last,
                    K::Home => Motion::Home,
                    K::End => Motion::End,
                    _ => return Ok(Ignored),
                };
                view.navigate(doc, motion, mods.shift_key())?;
            }
            _ => return Ok(Ignored),
        }
        Ok(Refresh)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{DocumentId, EditorViewId, TextBuffer};
    #[test]
    fn native_chinese_commit_is_a_proposal_and_blur_cancels() {
        let mut doc = TextBuffer::default();
        let m = MountId(5);
        let mut v =
            ControlledEditor::new(&doc, EditorViewId(8), m, RawSelection::default()).unwrap();
        let input = TextInput::multi_line();
        let send = |v: &mut ControlledEditor, event| {
            input.handle_controlled(v, &doc, m, &event, Mods::empty())
        };
        let start = || WindowEvent::Ime(Ime::Preedit("zhong".into(), Some((5, 5))));
        let commit = || WindowEvent::Ime(Ime::Commit("中".into()));
        send(&mut v, start()).unwrap();
        send(&mut v, WindowEvent::Focused(false)).unwrap();
        assert!(send(&mut v, commit()).is_err());
        send(&mut v, start()).unwrap();
        send(&mut v, WindowEvent::Ime(Ime::Preedit(String::new(), None))).unwrap();
        let EditorResponse::Edit(edit) = send(&mut v, commit()).unwrap() else {
            panic!()
        };
        assert_eq!(doc.text(), "");
        let c = doc.apply_pending(&v, edit).unwrap();
        v.observe(&doc, &c).unwrap();
        assert_eq!(doc.text(), "中");
        assert_eq!(doc.document_id(), DocumentId(0));
    }
}
