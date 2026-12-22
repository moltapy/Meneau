use super::{InspectorFrame, InspectorHistory};
use meneau_core::InputKey;

/// Non-owning inspector selection. Missing frames always resolve to live.
#[derive(Debug, Default)]
pub struct Timeline {
    cursor: Option<u64>,
    baseline: Option<u64>,
}
impl Timeline {
    /// Apply one navigation key without dispatching any application input.
    /// Returns true when Escape was pressed outside comparison mode.
    pub fn navigate(&mut self, key: InputKey, history: &InspectorHistory) -> bool {
        self.reconcile(history);
        let current = self.selected(history).map(|f| f.frame_id);
        match key {
            InputKey::ArrowLeft => {
                self.cursor = history
                    .iter()
                    .rev()
                    .find(|f| Some(f.frame_id) < current)
                    .map(|f| f.frame_id)
                    .or(current)
            }
            InputKey::ArrowRight => {
                self.cursor = history
                    .iter()
                    .find(|f| Some(f.frame_id) > current)
                    .map(|f| f.frame_id)
            }
            InputKey::Home => self.cursor = history.iter().next().map(|f| f.frame_id),
            InputKey::End => self.cursor = None,
            InputKey::Enter => self.baseline = current,
            InputKey::Escape => return self.baseline.take().is_none(),
            _ => {}
        }
        false
    }
    /// Remove dangling selections as records are evicted.
    pub fn reconcile(&mut self, history: &InspectorHistory) {
        self.cursor = self.cursor.filter(|id| history.get(*id).is_some());
        self.baseline = self.baseline.filter(|id| history.get(*id).is_some());
    }
    /// Frame currently represented by the overlay.
    pub fn selected<'a>(&self, history: &'a InspectorHistory) -> Option<&'a InspectorFrame> {
        self.cursor
            .and_then(|id| history.get(id))
            .or_else(|| history.latest())
    }
    /// Pinned frame, when comparing.
    pub fn baseline(&self) -> Option<u64> {
        self.baseline
    }
}
