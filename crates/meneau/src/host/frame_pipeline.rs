//! Per-window physical scene. A successful patch advances the CPU baseline
//! immediately, but damage belongs to the last *presented* target until ack.
use meneau_core::{
    CommittedScene, Damage, FallbackReason, FrameReport, Rect, Scene, SceneCopyScope,
};
use meneau_ui::runtime::{FrameOutput, FrameToken};

pub(super) struct FramePipeline {
    physical: CommittedScene,
    scale: f32,
    pub token: Option<FrameToken>,
    pub report: FrameReport,
    pub composite: Damage,
    outstanding: Damage,
    pub prepared: bool,
}

impl Default for FramePipeline {
    fn default() -> Self {
        Self {
            physical: CommittedScene::new(Scene::new()),
            scale: 0.,
            token: None,
            report: FrameReport::default(),
            composite: Damage::None,
            outstanding: Damage::None,
            prepared: false,
        }
    }
}

impl FramePipeline {
    pub fn scene(&self) -> &Scene {
        self.physical.scene()
    }

    pub fn prepare(&mut self, output: FrameOutput, scale: f32, viewport: Rect) {
        let scope = SceneCopyScope::begin();
        let FrameOutput {
            scene,
            patch,
            mut report,
            token,
            ..
        } = output;
        // A failed candidate must never replace the last valid physical pixels.
        // Runtime already requeued its reads and dirty batch before returning.
        if report.fallback == Some(FallbackReason::DeferredOverflow) && scene.is_empty() {
            report.damage = self.outstanding.clone();
            self.composite = report.damage.clone();
            self.report = report;
            self.token = None;
            self.prepared = true;
            return;
        }
        let incremental = if report.fallback.is_some() || self.scale != scale {
            None
        } else if let Some(patch) = patch {
            self.physical
                .apply_logical_patch(&patch)
                .ok()
                .filter(|_| self.physical.tracks(&scene))
        } else {
            self.physical.tracks(&scene).then_some(Damage::None)
        };
        let damage = incremental.unwrap_or_else(|| {
            report.fallback.get_or_insert(if !self.prepared {
                FallbackReason::InitialMount
            } else if self.scale != scale {
                FallbackReason::EnvironmentChanged
            } else {
                FallbackReason::InvalidPatch
            });
            self.physical = CommittedScene::physical(&scene, scale);
            self.scale = scale;
            Damage::Full
        });
        scope.finish().add_to(&mut report);
        self.outstanding = std::mem::take(&mut self.outstanding)
            .union(damage)
            .normalized(viewport);
        report.damage = self.outstanding.clone();
        self.composite = report.damage.clone();
        self.report = report;
        self.token = Some(token);
        self.prepared = true;
    }

    pub fn presented(&mut self) {
        self.outstanding = Damage::None;
    }

    #[cfg(feature = "window")]
    pub fn invalidate(&mut self) {
        self.scale = 0.;
        self.outstanding = Damage::Full;
    }
}
