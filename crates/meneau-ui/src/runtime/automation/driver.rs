use super::*;
use meneau_core::{
    ClickCount, InputEvent, KeyState, Point, PointerButton, PointerContact, PointerEvent, PointerId,
};

impl SemanticDriver for WindowContext {
    fn query_semantic_tree(&self) -> Result<SemanticSnapshot, DriveError> {
        self.accessibility()
            .cloned()
            .map(Into::into)
            .ok_or(DriveError::StaleNode)
    }
    fn resolve(&self, locator: &Locator) -> Result<ResolvedNode, DriveError> {
        let tree = self.accessibility().ok_or(DriveError::StaleNode)?;
        let mut matches = tree.iter().filter(|n| match locator {
            Locator::Key(k) => n.key.is_some() && self.semantic_key(n.id) == Some(k.as_str()),
            Locator::Role { role, name } => {
                n.role == *role
                    && name
                        .as_ref()
                        .is_none_or(|label| n.label.as_ref() == Some(label))
            }
        });
        let node = matches.next().ok_or(DriveError::NotFound)?;
        if matches.next().is_some() {
            return Err(DriveError::Ambiguous);
        }
        Ok(ResolvedNode {
            generation: node.id.get(),
            key: self.semantic_key(node.id).map(str::to_owned),
            bounds: node.rect,
            role: node.role,
            name: node.label.clone(),
            value: node.value.clone(),
            disabled: node.disabled,
        })
    }
    fn drive(
        &mut self,
        action: SemanticAction,
        cx: &mut AppContext,
    ) -> Result<DriveReceipt, DriveError> {
        use SemanticAction::*;
        let locator = match &action {
            Click(l) | TypeIme { target: l, .. } | Scroll { target: l, .. } => l,
            KeyChord(chord) => {
                let generation = self
                    .accessibility()
                    .ok_or(DriveError::StaleNode)?
                    .focus
                    .get();
                let old = self.modifiers();
                let event = |state| InputEvent::Key {
                    key: chord.key,
                    state,
                    modifiers: chord.modifiers,
                    repeat: false,
                };
                let down = self.dispatch_input(event(KeyState::Pressed), cx);
                let up = self.dispatch_input(event(KeyState::Released), cx);
                self.dispatch_input(InputEvent::ModifiersChanged(old), cx);
                return accepted(generation, down || up);
            }
        };
        let target = self.resolve(locator)?;
        if target.disabled {
            return Err(DriveError::NotActionable);
        }
        let r = target.bounds;
        let position = Point::new(r.x + r.width * 0.5, r.y + r.height * 0.5);
        let focus = self.semantic_target(target.generation, position, &action)?;
        let pointer_id = PointerId::default();
        let contact = PointerContact::default();
        let handled = match action {
            Click(_) => {
                let button = PointerButton::Left;
                let click_count = ClickCount::SINGLE;
                let down = self.dispatch_input(
                    InputEvent::Pointer(PointerEvent::Pressed {
                        pointer_id,
                        position,
                        button,
                        click_count,
                        contact,
                    }),
                    cx,
                );
                let up = self.dispatch_input(
                    InputEvent::Pointer(PointerEvent::Released {
                        pointer_id,
                        position,
                        button,
                        click_count,
                        contact,
                    }),
                    cx,
                );
                down || up
            }
            TypeIme { text, .. } => {
                if text.is_empty() {
                    return Err(DriveError::NotActionable);
                }
                let id = focus.ok_or(DriveError::NotActionable)?;
                self.focus(id);
                if !self.is_focused(id) {
                    return Err(DriveError::NotActionable);
                }
                self.dispatch_ime(ImeUpdate::Enabled, cx);
                self.dispatch_ime(
                    ImeUpdate::Preedit {
                        text: text.clone(),
                        cursor: Some((text.len(), text.len())),
                    },
                    cx,
                ) && self.dispatch_ime(ImeUpdate::Commit(text), cx)
            }
            Scroll { delta, .. } => {
                self.dispatch_input(
                    InputEvent::Pointer(PointerEvent::Moved {
                        pointer_id,
                        position,
                        contact,
                    }),
                    cx,
                );
                self.dispatch_input(InputEvent::Scroll(delta), cx)
            }
            KeyChord(_) => false,
        };
        accepted(target.generation, handled)
    }
}
fn accepted(generation: u64, handled: bool) -> Result<DriveReceipt, DriveError> {
    handled
        .then_some(DriveReceipt {
            generation,
            needs_frame: true,
        })
        .ok_or(DriveError::NotActionable)
}
