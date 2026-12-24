use super::{TestError, TestSession, TestWindowId};
use meneau_core::{ElementId, InputEvent};
use meneau_ui::runtime::{
    DriveReceipt, FocusId, ImeUpdate, Locator, ResolvedNode, SemanticAction, SemanticDriver,
    SemanticSnapshot,
};
impl TestSession {
    /// Dispatches logical pointer, scroll or keyboard input.
    pub fn dispatch(&mut self, id: TestWindowId, event: InputEvent) -> Result<(), TestError> {
        self.windows
            .get_mut(&id)
            .ok_or(TestError::WindowClosed)?
            .context
            .dispatch_input(event, &mut self.core.app);
        self.drain_desktop_commands()?;
        Ok(())
    }
    /// Delivers an input-method event to the current composition target.
    pub fn ime(&mut self, id: TestWindowId, update: ImeUpdate) -> Result<(), TestError> {
        self.windows
            .get_mut(&id)
            .ok_or(TestError::WindowClosed)?
            .context
            .dispatch_ime(update, &mut self.core.app);
        self.drain_desktop_commands()?;
        Ok(())
    }
    /// Chooses the next keyboard and IME target.
    pub fn focus(&mut self, id: TestWindowId, focus: FocusId) -> Result<(), TestError> {
        self.windows
            .get_mut(&id)
            .ok_or(TestError::WindowClosed)?
            .context
            .focus(focus);
        Ok(())
    }
    /// Queries the committed semantic tree.
    pub fn query_semantic_tree(&self, id: TestWindowId) -> Result<SemanticSnapshot, TestError> {
        Ok(self.window(id)?.context.query_semantic_tree()?)
    }
    /// Returns the original key associated with a live accessibility node.
    pub fn semantic_key(&self, id: TestWindowId, node: ElementId) -> Option<&str> {
        self.windows.get(&id)?.context.semantic_key(node)
    }
    /// Finds exactly one matching semantic node.
    pub fn resolve(&self, id: TestWindowId, locator: &Locator) -> Result<ResolvedNode, TestError> {
        Ok(self.window(id)?.context.resolve(locator)?)
    }
    /// Clicks the uniquely actionable node with this stable key.
    pub fn click(&mut self, id: TestWindowId, key: &str) -> Result<DriveReceipt, TestError> {
        self.drive(id, SemanticAction::Click(Locator::Key(key.into())))
    }
    /// Performs an IME composition and commit at an editable node.
    pub fn type_ime(
        &mut self,
        id: TestWindowId,
        key: &str,
        text: &str,
    ) -> Result<DriveReceipt, TestError> {
        self.drive(
            id,
            SemanticAction::TypeIme {
                target: Locator::Key(key.into()),
                text: text.into(),
            },
        )
    }
    /// Sends a chord to the focused node.
    pub fn key_chord(
        &mut self,
        id: TestWindowId,
        chord: crate::KeyChord,
    ) -> Result<DriveReceipt, TestError> {
        self.drive(id, SemanticAction::KeyChord(chord))
    }
    /// Scrolls the named region in logical coordinates.
    pub fn scroll(
        &mut self,
        id: TestWindowId,
        key: &str,
        delta: crate::ScrollDelta,
    ) -> Result<DriveReceipt, TestError> {
        self.drive(
            id,
            SemanticAction::Scroll {
                target: Locator::Key(key.into()),
                delta,
            },
        )
    }
    /// Checks the value, or the accessible label for nodes without a value.
    pub fn assert_text(
        &self,
        id: TestWindowId,
        key: &str,
        expected: &str,
    ) -> Result<(), TestError> {
        let node = self.resolve(id, &Locator::Key(key.into()))?;
        let actual = node.value.or(node.name);
        if actual.as_deref() == Some(expected) {
            Ok(())
        } else {
            Err(TestError::CheckFailed(format!(
                "{key:?} expected {expected:?}, got {actual:?}"
            )))
        }
    }
    /// Checks a predicate against the last report without generating another frame.
    pub fn assert_frame_report(
        &self,
        id: TestWindowId,
        check: impl FnOnce(&crate::FrameReport) -> bool,
    ) -> Result<(), TestError> {
        let report = self.frame_report(id)?;
        if check(report) {
            Ok(())
        } else {
            Err(TestError::CheckFailed(format!("{report:?}")))
        }
    }

    /// Sends real semantic input and presents the resulting frame before returning.
    pub fn drive(
        &mut self,
        id: TestWindowId,
        action: SemanticAction,
    ) -> Result<DriveReceipt, TestError> {
        let receipt = self
            .windows
            .get_mut(&id)
            .ok_or(TestError::WindowClosed)?
            .context
            .drive(action, &mut self.core.app)?;
        self.tick();
        self.take_dialog_error()?;
        let needs_redraw = self
            .windows
            .get(&id)
            .is_some_and(|w| self.core.app.window_needs_redraw(w.scope));
        if self.windows.contains_key(&id) && (receipt.needs_frame || needs_redraw) {
            self.pump(id)?;
        }
        Ok(receipt)
    }
}
