use super::{Arc, Scene, SceneCommand, copies, patch::*};
use crate::{Damage, Rect};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicU64, Ordering},
};

/// A balanced immutable sequence. Branches own only child pointers and a
/// split index, so replacing a leaf cannot duplicate its siblings' payload.
#[derive(Debug, Clone)]
pub(super) enum Fragment {
    Empty,
    Leaf(SceneCommand),
    Branch {
        split: usize,
        left: Arc<Self>,
        right: Arc<Self>,
    },
}

impl Fragment {
    fn build(cmds: &mut impl Iterator<Item = SceneCommand>, len: usize) -> Arc<Self> {
        Arc::new(match len {
            0 => Self::Empty,
            1 => cmds.next().map_or(Self::Empty, Self::Leaf),
            _ => {
                let split = len / 2;
                Self::Branch {
                    split,
                    left: Self::build(cmds, split),
                    right: Self::build(cmds, len - split),
                }
            }
        })
    }

    fn get(&self, index: usize) -> Option<&SceneCommand> {
        match self {
            Self::Empty => None,
            Self::Leaf(c) => (index == 0).then_some(c),
            Self::Branch { left, split, .. } if index < *split => left.get(index),
            Self::Branch { right, split, .. } => right.get(index - split),
        }
    }

    fn edit(
        self: &Arc<Self>,
        offset: usize,
        edits: &[PaintEdit],
    ) -> Result<Arc<Self>, ScenePatchError> {
        if edits.is_empty() {
            return Ok(self.clone());
        }
        Ok(Arc::new(match self.as_ref() {
            Self::Branch { split, left, right } => {
                let mid = offset + split;
                let pivot = edits.partition_point(|e| (e.slot.index as usize) < mid);
                Self::Branch {
                    split: *split,
                    left: left.edit(offset, &edits[..pivot])?,
                    right: right.edit(mid, &edits[pivot..])?,
                }
            }
            Self::Leaf(c) if edits.len() == 1 && edits[0].slot.index as usize == offset => {
                Self::Leaf(c.painted(edits[0].value)?)
            }
            _ => return Err(ScenePatchError::InvalidFragment),
        }))
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(super) struct Identity {
    namespace: u64,
    generation: u32,
    version: u64,
}

#[derive(Debug)]
pub(super) enum SceneStorage {
    Building(Vec<SceneCommand>),
    Committed {
        root: Arc<Fragment>,
        len: usize,
        identity: Option<Identity>,
    },
}

impl SceneStorage {
    pub(super) fn len(&self) -> usize {
        match self {
            Self::Building(v) => v.len(),
            Self::Committed { len, .. } => *len,
        }
    }

    pub(super) fn snapshot(&self) -> Self {
        match self {
            Self::Building(v) => {
                copies(|c| {
                    c.full_scene_clones += 1;
                    c.scene_bytes_copied += std::mem::size_of_val(v.as_slice()) as u64;
                });
                Self::Building(v.clone())
            }
            Self::Committed {
                root,
                len,
                identity,
            } => Self::Committed {
                root: root.clone(),
                len: *len,
                identity: *identity,
            },
        }
    }

    pub(super) fn push(&mut self, command: SceneCommand) {
        if let Self::Building(v) = self {
            v.push(command);
            return;
        }
        copies(|c| c.scene_bytes_copied += (self.len() * size_of::<SceneCommand>()) as u64);
        *self = Self::Building(self.iter().copied().chain([command]).collect());
    }

    pub(super) fn iter(&self) -> Commands<'_> {
        let mut iter = Commands {
            flat: [].iter(),
            stack: Vec::new(),
            remaining: self.len(),
        };
        match self {
            Self::Building(v) => iter.flat = v.iter(),
            Self::Committed { root, .. } => iter.stack.push(root),
        }
        iter
    }

    fn identity(&self) -> Option<Identity> {
        match self {
            Self::Building(_) => None,
            Self::Committed { identity, .. } => *identity,
        }
    }
}

pub(super) struct Commands<'a> {
    flat: std::slice::Iter<'a, SceneCommand>,
    stack: Vec<&'a Fragment>,
    remaining: usize,
}

impl<'a> Iterator for Commands<'a> {
    type Item = &'a SceneCommand;
    fn next(&mut self) -> Option<Self::Item> {
        while let Some(node) = self.stack.pop() {
            match node {
                Fragment::Empty => {}
                Fragment::Leaf(c) => {
                    self.remaining -= 1;
                    return Some(c);
                }
                Fragment::Branch { left, right, .. } => {
                    self.stack.push(right);
                    self.stack.push(left);
                }
            }
        }
        let cmd = self.flat.next()?;
        self.remaining -= 1;
        Some(cmd)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}
impl ExactSizeIterator for Commands<'_> {}

/// A scene owner with one current immutable snapshot and a generational slot
/// table. Independently built owners never accept one another's slots.
#[must_use]
#[derive(Debug)]
pub struct CommittedScene {
    scene: Scene,
    id: Identity,
    source: Option<Identity>,
    bounds: Vec<Bounds>,
}

impl CommittedScene {
    /// Freeze a display list. Paintable commands automatically receive slots.
    pub fn new(scene: Scene) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let namespace = NEXT.fetch_add(1, Ordering::Relaxed);
        Self::freeze(
            scene,
            Identity {
                namespace,
                generation: 1,
                version: 0,
            },
        )
    }

    fn freeze(mut scene: Scene, id: Identity) -> Self {
        let len = scene.len();
        scene.contiguous.take();
        let root = match scene.commands {
            SceneStorage::Building(v) => Fragment::build(&mut v.into_iter(), len),
            SceneStorage::Committed { root, .. } => root,
        };
        scene.commands = SceneStorage::Committed {
            root,
            len,
            identity: Some(id),
        };
        let bounds = slot_bounds(&scene);
        Self {
            scene,
            id,
            source: None,
            bounds,
        }
    }

    /// Replace the display list, expiring all previous slot handles.
    pub fn replace(&mut self, scene: Scene) -> Result<(), ScenePatchError> {
        let generation = self
            .id
            .generation
            .checked_add(1)
            .ok_or(ScenePatchError::GenerationExhausted)?;
        let version = self
            .id
            .version
            .checked_add(1)
            .ok_or(ScenePatchError::GenerationExhausted)?;
        *self = Self::freeze(
            scene,
            Identity {
                generation,
                version,
                ..self.id
            },
        );
        Ok(())
    }

    /// Borrow the latest snapshot.
    pub fn scene(&self) -> &Scene {
        &self.scene
    }
    /// Share the latest snapshot without copying command or resource payload.
    pub fn snapshot(&self) -> Scene {
        self.scene.share_snapshot()
    }
    /// Current patch base.
    pub fn version(&self) -> u64 {
        self.id.version
    }

    fn command(&self, index: usize) -> Option<&SceneCommand> {
        match &self.scene.commands {
            SceneStorage::Committed { root, .. } => root.get(index),
            _ => None,
        }
    }

    /// Return a handle for a fill, stroke, or opacity command.
    pub fn slot(&self, index: usize) -> Option<PaintSlotId> {
        self.command(index)?.paint_value()?;
        Some(PaintSlotId {
            namespace: self.id.namespace,
            generation: self.id.generation,
            index: index.try_into().ok()?,
        })
    }

    /// Validate every input edit, deduplicate by last writer and remove no-ops.
    pub fn prepare_patch(
        &self,
        edits: impl IntoIterator<Item = PaintEdit>,
    ) -> Result<ScenePatch, ScenePatchError> {
        let mut unique = BTreeMap::new();
        for edit in edits {
            let slot = edit.slot;
            if slot.namespace != self.id.namespace {
                return Err(ScenePatchError::ForeignScene);
            }
            if slot.generation != self.id.generation {
                return Err(ScenePatchError::StaleSlot);
            }
            let cmd = self
                .command(slot.index as usize)
                .ok_or(ScenePatchError::InvalidFragment)?;
            cmd.painted(edit.value)?;
            if cmd.paint_value() == Some(edit.value) {
                unique.remove(&slot.index);
            } else {
                unique.insert(slot.index, edit);
            }
        }
        let mut damage = Damage::None;
        for &index in unique.keys() {
            damage = damage.union(self.bounds[index as usize].damage());
            if damage.is_full() {
                break;
            }
        }
        Ok(ScenePatch {
            namespace: self.id.namespace,
            base: self.id.version,
            edits: unique.into_values().collect(),
            damage,
        })
    }

    /// Publish all edits atomically. Failure leaves the previous snapshot intact.
    pub fn apply_patch(&mut self, patch: ScenePatch) -> Result<Damage, ScenePatchError> {
        if patch.namespace != self.id.namespace {
            return Err(ScenePatchError::ForeignScene);
        }
        if patch.base != self.id.version {
            return Err(ScenePatchError::StaleBase);
        }
        if patch.is_empty() {
            return Ok(Damage::None);
        }
        let version = self
            .id
            .version
            .checked_add(1)
            .ok_or(ScenePatchError::GenerationExhausted)?;
        let SceneStorage::Committed { root, identity, .. } = &mut self.scene.commands else {
            return Err(ScenePatchError::InvalidFragment);
        };
        // Patch fields are opaque, and every change to slot identity advances
        // version. The persistent edit verifies the leaf types before publish.
        let next = root.edit(0, &patch.edits)?;
        *root = next;
        self.scene.contiguous.take();
        self.id.version = version;
        *identity = Some(self.id);
        self.source = None;
        copies(|c| c.patch_fragments_replaced += patch.len() as u64);
        Ok(patch.damage)
    }

    /// Build a physical mirror. Scaling preserves command order, so the source
    /// index is a stable mapping to a separately minted physical slot.
    #[doc(hidden)]
    pub fn physical(logical: &Scene, scale: f32) -> Self {
        let source = logical.commands.identity();
        let mut mirror = Self::new(if scale == 1.0 {
            logical.share_snapshot()
        } else {
            logical.scale(scale)
        });
        mirror.source = source;
        mirror
    }

    #[doc(hidden)]
    pub fn tracks(&self, logical: &Scene) -> bool {
        self.source.is_some() && self.source == logical.commands.identity()
    }

    #[doc(hidden)]
    pub fn apply_logical_patch(&mut self, patch: &ScenePatch) -> Result<Damage, ScenePatchError> {
        let mut source = self.source.ok_or(ScenePatchError::ForeignScene)?;
        if source.namespace != patch.namespace {
            return Err(ScenePatchError::ForeignScene);
        }
        if source.version != patch.base {
            return Err(ScenePatchError::StaleBase);
        }
        let edits = patch
            .edits
            .iter()
            .map(|edit| {
                if edit.slot.generation != source.generation {
                    return Err(ScenePatchError::StaleSlot);
                }
                let slot = self
                    .slot(edit.slot.index as usize)
                    .ok_or(ScenePatchError::InvalidFragment)?;
                Ok(PaintEdit {
                    slot,
                    value: edit.value,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let physical = self.prepare_patch(edits)?;
        if !patch.is_empty() {
            source.version = source
                .version
                .checked_add(1)
                .ok_or(ScenePatchError::GenerationExhausted)?;
        }
        let damage = self.apply_patch(physical)?;
        self.source = Some(source);
        Ok(damage)
    }
}

// Geometry is immutable across patches. Cache bounds when committing rather
// than scanning commands on every opacity change.
#[derive(Clone, Copy, Debug, Default)]
enum Bounds {
    #[default]
    Empty,
    Rect(Rect),
    // Unbounded draws, such as glyphs, can still be limited by a valid clip.
    Unknown,
    // Malformed geometry cannot be trusted, even with a clip.
    Invalid,
}

impl Bounds {
    fn rect(r: Rect) -> Self {
        if ![r.x, r.y, r.right(), r.bottom()]
            .into_iter()
            .all(f32::is_finite)
        {
            Self::Invalid
        } else if r.is_empty() {
            Self::Empty
        } else {
            Self::Rect(r)
        }
    }

    fn clipped(self, clip: Self) -> Self {
        match (self, clip) {
            (Self::Invalid, _) | (_, Self::Invalid) => Self::Invalid,
            (Self::Empty, _) | (_, Self::Empty) => Self::Empty,
            (Self::Rect(r), Self::Rect(c)) => Self::rect(r.intersect(c)),
            (Self::Unknown, b) | (b, Self::Unknown) => b,
        }
    }
    fn union(self, other: Self) -> Self {
        match (self, other) {
            (Self::Invalid, _) | (_, Self::Invalid) => Self::Invalid,
            (Self::Unknown, _) | (_, Self::Unknown) => Self::Unknown,
            (Self::Empty, b) | (b, Self::Empty) => b,
            (Self::Rect(a), Self::Rect(b)) => {
                let x = a.x.min(b.x);
                let y = a.y.min(b.y);
                Self::rect(Rect::new(
                    x,
                    y,
                    a.right().max(b.right()) - x,
                    a.bottom().max(b.bottom()) - y,
                ))
            }
        }
    }
    fn damage(self) -> Damage {
        match self {
            Self::Empty => Damage::None,
            Self::Unknown | Self::Invalid => Damage::Full,
            Self::Rect(r) => {
                let x = r.x.floor() - 1.;
                let y = r.y.floor() - 1.;
                Damage::rect(Rect::new(
                    x,
                    y,
                    r.right().ceil() + 1. - x,
                    r.bottom().ceil() + 1. - y,
                ))
            }
        }
    }
}

impl Scene {
    /// Conservative physical damage for an independently composed display list.
    /// Compare resolved resources as well as commands. Text and paths use their
    /// enclosing clip. Structural changes to compositing scopes rebuild the target.
    /// Viewport textures may have been written without changing their handles.
    pub fn damage_since(&self, previous: &Self) -> Damage {
        use SceneCommand::*;
        let old = previous.commands();
        let new = self.commands();
        let scope = |c: &SceneCommand| {
            matches!(
                c,
                PushClip { .. }
                    | PushRoundedClip { .. }
                    | PopClip
                    | PushOpacity { .. }
                    | PopOpacity
                    | PushBlend { .. }
                    | PopBlend
            )
        };
        let same = |a: &SceneCommand, b: &SceneCommand| previous.command_eq(a, self, b);
        let mut changed = Vec::new();
        if old.len() == new.len() {
            for (i, (a, b)) in old.iter().zip(new).enumerate() {
                if !matches!(b, ViewportTexture { .. }) && same(a, b) {
                    continue;
                }
                if (scope(a) || scope(b))
                    && !matches!((a, b), (PushOpacity { .. }, PushOpacity { .. }))
                {
                    return Damage::Full;
                }
                changed.push(i);
            }
            if changed.is_empty() {
                return Damage::None;
            }
            let before = slot_bounds(previous);
            let after = slot_bounds(self);
            return changed.into_iter().fold(Damage::None, |damage, i| {
                damage.union(before[i].union(after[i]).damage())
            });
        }
        // Inserting a hover fill or a caret shifts subsequent indices. Skip the
        // matching suffix only when the changed spans cannot affect its state.
        if new.iter().any(|c| matches!(c, ViewportTexture { .. })) {
            return Damage::Full;
        }
        let prefix = old.iter().zip(new).take_while(|(a, b)| same(a, b)).count();
        let suffix = old[prefix..]
            .iter()
            .rev()
            .zip(new[prefix..].iter().rev())
            .take_while(|(a, b)| same(a, b))
            .count();
        let mut damage = Damage::None;
        for scene in [previous, self] {
            let span = prefix..scene.len() - suffix;
            if scene.commands()[span.clone()].iter().any(scope) {
                return Damage::Full;
            }
            for bounds in &slot_bounds(scene)[span] {
                damage = damage.union(bounds.damage());
            }
        }
        damage
    }
}

fn slot_bounds(scene: &Scene) -> Vec<Bounds> {
    use SceneCommand::*;
    let mut bounds = vec![Bounds::Empty; scene.len()];
    let mut groups = Vec::new();
    let mut clips = Vec::new();
    let mut clip = Bounds::Unknown;
    for (index, cmd) in scene.iter_commands().enumerate() {
        let raw = match *cmd {
            PushClip { rect } | PushRoundedClip { rect, .. } => {
                clips.push(clip);
                clip = Bounds::rect(rect).clipped(clip);
                continue;
            }
            PopClip => {
                clip = clips.pop().unwrap_or(Bounds::Unknown);
                continue;
            }
            PushOpacity { .. } => {
                groups.push(index);
                continue;
            }
            PopOpacity => {
                let Some(group) = groups.pop() else {
                    continue;
                };
                bounds[group]
            }
            PushBlend { .. } | PopBlend => continue,
            FillRect { rect, .. }
            | FillCornersRect { rect, .. }
            | StrokeRect { rect, .. }
            | StrokeEdgesRect { rect, .. }
            | GradientRect { rect, .. }
            | ViewportTexture { rect, .. }
            | ImageRect { rect, .. } => Bounds::rect(rect),
            FillPath { .. } | StrokePath { .. } => Bounds::Unknown,
            ShadowRect {
                rect,
                offset,
                blur,
                spread,
                ..
            } => {
                let pad = blur.abs() + spread.abs();
                Bounds::rect(Rect::new(
                    rect.x + offset.x - pad,
                    rect.y + offset.y - pad,
                    rect.width + pad * 2.,
                    rect.height + pad * 2.,
                ))
            }
            // Glyph overhang and rotation can extend beyond the logical layout
            // box. Only a known clip can safely constrain arbitrary glyphs.
            Text { .. } => Bounds::Unknown,
        };
        let visible = if matches!(cmd, PopOpacity) {
            raw
        } else {
            raw.clipped(clip)
        };
        bounds[index] = visible;
        if let Some(&group) = groups.last() {
            bounds[group] = bounds[group].union(visible);
        }
    }
    for group in groups {
        bounds[group] = Bounds::Unknown;
    }
    bounds
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn generation_exhaustion_is_safe() {
        let mut c = CommittedScene::new(Scene::new());
        c.id.generation = u32::MAX;
        assert_eq!(
            c.replace(Scene::new()),
            Err(ScenePatchError::GenerationExhausted)
        );
        assert_eq!(c.id.generation, u32::MAX);
    }
}
