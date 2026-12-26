use crate::Damage;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

/// Observable work for a single window's frame, frozen before consumer callbacks.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct FrameReport {
    /// View builders invoked.
    pub views_rebuilt: u64,
    /// Nodes in recomputed layout trees.
    pub nodes_laid_out: u64,
    /// Calls into layout, including cache hits.
    pub layout_passes: u64,
    /// Lines sent to the text shaper after cache lookup.
    pub text_lines_shaped: u64,
    /// Unique changed paint slots.
    pub paint_slots_changed: u64,
    /// Existing command and resource payload duplicated.
    pub scene_bytes_copied: u64,
    /// Complete payload copies.
    pub full_scene_clones: u64,
    /// Business scene damage in target coordinates.
    pub damage: Damage,
    /// Why incremental scene editing was unavailable.
    pub fallback: Option<FallbackReason>,
}

/// Reason for rebuilding a logical frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FallbackReason {
    /// This view has no committed scene.
    InitialMount,
    /// View structure changed.
    StructureChanged,
    /// Layout inputs changed.
    LayoutChanged,
    /// Text content changed.
    TextChanged,
    /// Semantic structure changed.
    SemanticsChanged,
    /// A binding requires full paint.
    UnsupportedBinding,
    /// Viewport, scale, font or theme changed.
    EnvironmentChanged,
    /// Interaction state changed.
    InteractionChanged,
    /// An explicit rebuild was requested.
    ExplicitInvalidation,
    /// A paint slot has expired.
    StalePaintSlot,
    /// Scene patch could not be applied.
    InvalidPatch,
    /// Deferred work exceeded the round limit.
    DeferredOverflow,
    /// Dependency tracking was inconsistent.
    InvalidDependency,
}

/// Scene payload diagnostics for an explicitly scoped measurement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SceneCopyStats {
    /// Existing command and resource bytes duplicated.
    pub scene_bytes_copied: u64,
    /// Complete payload copies.
    pub full_scene_clones: u64,
    /// Contiguous command caches built.
    pub commands_materializations: u64,
    /// Whole-scene scale requests.
    pub whole_scene_scale_calls: u64,
    /// Resource tables duplicated.
    pub resource_table_copies: u64,
    /// Leaves replaced by successful paint patches.
    pub patch_fragments_replaced: u64,
}

impl SceneCopyStats {
    /// Merge a separate processing stage into the report.
    pub fn add_to(&self, report: &mut FrameReport) {
        report.scene_bytes_copied += self.scene_bytes_copied;
        report.full_scene_clones += self.full_scene_clones;
    }
}

#[derive(Default, Clone, Copy)]
struct Work {
    copies: SceneCopyStats,
    passes: u64,
    nodes: u64,
    shaped: u64,
}

thread_local! {
    static SCOPES: RefCell<Vec<Rc<Cell<Work>>>> = const { RefCell::new(Vec::new()) };
}

fn observe(f: impl FnOnce(&mut Work)) {
    SCOPES.with_borrow(|stack| {
        if let Some(cell) = stack.last() {
            let mut work = cell.get();
            f(&mut work);
            cell.set(work);
        }
    });
}

pub(crate) fn copies(f: impl FnOnce(&mut SceneCopyStats)) {
    observe(|w| f(&mut w.copies));
}

pub(crate) fn layout_pass() {
    observe(|w| w.passes += 1);
}

pub(crate) fn layout_nodes(nodes: usize) {
    observe(|w| w.nodes += nodes as u64);
}

/// Scope for copy diagnostics. Nested windows own independent counters.
/// Dropping the guard restores the outer window, including during unwinding.
#[must_use]
pub struct SceneCopyScope(Rc<Cell<Work>>);

impl SceneCopyScope {
    /// Start recording scene operations on this thread.
    pub fn begin() -> Self {
        let scope = Self(Rc::default());
        SCOPES.with_borrow_mut(|stack| stack.push(scope.0.clone()));
        scope
    }

    /// End measurement and return the counters.
    pub fn finish(self) -> SceneCopyStats {
        self.0.get().copies
    }
}

impl Drop for SceneCopyScope {
    fn drop(&mut self) {
        let _ = SCOPES.try_with(|stack| {
            stack
                .borrow_mut()
                .retain(|entry| !Rc::ptr_eq(entry, &self.0))
        });
    }
}

#[doc(hidden)]
#[must_use]
pub struct FrameWorkScope(SceneCopyScope);

impl FrameWorkScope {
    pub fn begin() -> Self {
        Self(SceneCopyScope::begin())
    }
    pub fn record_shaped_line() {
        observe(|w| w.shaped += 1);
    }
    pub fn finish(self, report: &mut FrameReport) {
        let work = self.0.0.get();
        report.nodes_laid_out += work.nodes;
        report.layout_passes += work.passes;
        report.text_lines_shaped += work.shaped;
        work.copies.add_to(report);
    }
}

/// A plugin encode interval. Asynchronous results retain their original frame number.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ViewportTiming {
    /// Original presentation sequence within the window.
    pub frame: u64,
    /// Plugin surface identity.
    pub viewport: u64,
    /// Source device lifetime.
    pub generation: u64,
    /// Host time spent in the plugin encode callback.
    pub cpu_us: u64,
    /// Elapsed timestamp-query interval. Missing if unsupported or the readback pool was full.
    pub gpu_ns: Option<u64>,
}
