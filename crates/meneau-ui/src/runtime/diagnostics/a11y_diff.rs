use super::SemanticSnapshot;
use meneau_core::A11yNode;
use std::sync::Arc;

/// A semantic change at a preorder tree position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticChange {
    /// Preorder position, starting at the root.
    pub index: usize,
    /// Previous description without transient dispatch IDs.
    pub before: Option<String>,
    /// Current description without transient dispatch IDs.
    pub after: Option<String>,
}

fn describe(n: &A11yNode) -> String {
    format!(
        "{:?} key={:?} label={:?} value={:?} range={:?} description={:?} bounds={:?} focusable={} clickable={} editable={} focused={} disabled={} selected={} checked={:?} expanded={:?} scroll={:?} live={:?} modal={} children={}",
        n.role,
        n.key,
        n.label,
        n.value,
        n.value_range,
        n.description,
        n.rect,
        n.focusable,
        n.clickable,
        n.editable,
        n.focused,
        n.disabled,
        n.selected,
        n.checked,
        n.expanded,
        n.scroll,
        n.live,
        n.modal,
        n.children.len()
    )
}

pub(super) fn compare(a: &SemanticSnapshot, b: &SemanticSnapshot) -> Vec<SemanticChange> {
    if Arc::ptr_eq(a, b) {
        return Vec::new();
    }
    let (mut l, mut r) = (a.iter(), b.iter());
    let mut changes = Vec::new();
    for index in 0.. {
        let (before, after) = (l.next().map(describe), r.next().map(describe));
        if before.is_none() && after.is_none() {
            break;
        }
        if before != after {
            changes.push(SemanticChange {
                index,
                before,
                after,
            });
        }
    }
    changes
}
