use meneau_core::{Scene, SceneCommand};
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    sync::Arc,
};

const BLOCK: usize = 64;

/// Per-command signatures grouped into shared blocks for paint-only edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneSummary {
    /// Draw and state commands.
    pub count: usize,
    /// Text resources.
    pub texts: usize,
    /// Image resources.
    pub images: usize,
    /// Gradient resources.
    pub gradients: usize,
    blocks: Arc<Vec<Arc<Vec<Signature>>>>,
}

/// A position in the display list with a changed command or resource.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandChange {
    /// Zero-based command position.
    pub index: usize,
    /// Previous signature, absent for an insertion.
    pub before: Option<Signature>,
    /// Next signature, absent for a removal.
    pub after: Option<Signature>,
}

/// Compact draw identity, including the visible color when applicable.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Signature {
    operation: &'static str,
    color: Option<meneau_core::Color>,
    digest: u64,
}
impl std::fmt::Debug for Signature {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.operation)?;
        if let Some(c) = self.color {
            write!(f, " #{:08x}", u32::from_be_bytes(c.rgba8()))?;
        }
        write!(f, " [{:08x}]", self.digest as u32)
    }
}

fn signature(scene: &Scene, command: &SceneCommand) -> Signature {
    let mut hash = DefaultHasher::new();
    std::mem::discriminant(command).hash(&mut hash);
    // Resolve resource IDs before comparison. Their namespaces differ on
    // structurally equal rebuilds and must never produce spurious changes.
    match *command {
        SceneCommand::ImageRect {
            rect,
            radius,
            image,
            uv_origin,
            uv_x,
            uv_y,
        } => {
            format!("{rect:?}{radius:?}{uv_origin:?}{uv_x:?}{uv_y:?}").hash(&mut hash);
            if let Some(data) = scene.image(image) {
                data.width().hash(&mut hash);
                data.height().hash(&mut hash);
                data.content_hash().hash(&mut hash);
            }
        }
        SceneCommand::GradientRect {
            rect,
            radius,
            gradient,
        } => {
            format!("{rect:?}{radius:?}{:?}", scene.gradient(gradient)).hash(&mut hash);
        }
        SceneCommand::Text { text } => format!("{:?}", scene.text(text)).hash(&mut hash),
        _ => format!("{command:?}").hash(&mut hash),
    }
    use SceneCommand::*;
    let (operation, color) = match *command {
        FillRect { color, .. } => ("Fill", Some(color)),
        FillCornersRect { color, .. } => ("FillCorners", Some(color)),
        StrokeRect { color, .. } => ("Stroke", Some(color)),
        StrokeEdgesRect { color, .. } => ("StrokeEdges", Some(color)),
        ShadowRect { color, .. } => ("Shadow", Some(color)),
        Text { text } => ("Text", scene.text(text).map(|run| run.color)),
        GradientRect { .. } => ("Gradient", None),
        ImageRect { .. } => ("Image", None),
        PushBlend { .. } => ("PushBlend", None),
        PopBlend => ("PopBlend", None),
        PushClip { .. } => ("PushClip", None),
        PushRoundedClip { .. } => ("PushRoundedClip", None),
        PopClip => ("PopClip", None),
        PushOpacity { .. } => ("PushOpacity", None),
        PopOpacity => ("PopOpacity", None),
        _ => ("Unknown", None),
    };
    Signature {
        operation,
        color,
        digest: hash.finish(),
    }
}

impl SceneSummary {
    /// Summarizes each command without materializing a contiguous scene.
    pub fn capture(scene: &Scene) -> Self {
        let mut blocks: Vec<Arc<Vec<Signature>>> = Vec::new();
        for (i, cmd) in scene.iter_commands().enumerate() {
            if i % BLOCK == 0 {
                blocks.push(Arc::new(Vec::with_capacity(BLOCK)));
            }
            Arc::make_mut(&mut blocks[i / BLOCK]).push(signature(scene, cmd));
        }
        Self {
            count: scene.len(),
            texts: scene.texts().len(),
            images: scene.images().len(),
            gradients: scene.gradients().len(),
            blocks: Arc::new(blocks),
        }
    }

    /// Applies only the affected draw positions to a copy-on-write summary.
    pub fn patched(&self, scene: &Scene, patch: &meneau_core::ScenePatch) -> Self {
        self.updated(
            scene,
            patch.edits().iter().map(|edit| edit.slot.index() as usize),
        )
    }

    pub(crate) fn updated(&self, scene: &Scene, indices: impl Iterator<Item = usize>) -> Self {
        if scene.len() != self.count {
            return Self::capture(scene);
        }
        let mut result = self.clone();
        let mut indices: Vec<_> = indices.collect();
        indices.sort_unstable();
        indices.dedup();
        let mut iter = scene.iter_commands();
        let mut start = 0;
        for i in indices {
            let Some(command) = iter.nth(i - start) else {
                return Self::capture(scene);
            };
            start = i + 1;
            let next = signature(scene, command);
            if self.get(i) != Some(next) {
                Arc::make_mut(&mut Arc::make_mut(&mut result.blocks)[i / BLOCK])[i % BLOCK] = next;
            }
        }
        result
    }

    fn get(&self, i: usize) -> Option<Signature> {
        self.blocks.get(i / BLOCK)?.get(i % BLOCK).copied()
    }
}

pub(super) fn compare(a: &SceneSummary, b: &SceneSummary) -> Vec<CommandChange> {
    let mut changes = Vec::new();
    for block in 0..a.blocks.len().max(b.blocks.len()) {
        if a.blocks
            .get(block)
            .zip(b.blocks.get(block))
            .is_some_and(|(l, r)| Arc::ptr_eq(l, r))
        {
            continue;
        }
        for index in block * BLOCK..((block + 1) * BLOCK).min(a.count.max(b.count)) {
            let (before, after) = (a.get(index), b.get(index));
            if before != after {
                changes.push(CommandChange {
                    index,
                    before,
                    after,
                });
            }
        }
    }
    changes
}
