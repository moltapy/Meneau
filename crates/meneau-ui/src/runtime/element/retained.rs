//! A logical frame has one decision, one versioned snapshot and one receipt.
use super::*;
use crate::runtime::{
    ReadSignal,
    change_set::{FrameToken, WindowChanges},
    dependency::WindowKey,
};
use meneau_core::{
    CommittedScene, Damage, FrameWorkScope, PaintEdit, PaintSlotId, PaintValue, ScenePatch,
};

#[doc(hidden)]
pub struct FrameOutput {
    pub scene: Scene,
    pub patch: Option<ScenePatch>,
    pub report: FrameReport,
    pub token: FrameToken,
}
pub(super) enum PaintBinding {
    Opacity(ReadSignal<f32>),
    Background {
        signal: ReadSignal<Color>,
        affects_clip_opacity: bool,
        last_opaque: bool,
    },
    Border {
        signal: ReadSignal<Color>,
        affects_geometry: bool,
        last_alpha_class: u8,
    },
}
impl PaintBinding {
    pub(super) fn border_alpha_class(alpha: u8) -> u8 {
        match alpha {
            0 => 0,
            255 => 2,
            _ => 1,
        }
    }
    pub(super) fn id(&self) -> SlotId {
        match self {
            Self::Opacity(s) => s.id(),
            Self::Background { signal, .. } | Self::Border { signal, .. } => signal.id(),
        }
    }
    fn value(&mut self, cx: &AppContext) -> Result<PaintValue, FallbackReason> {
        match self {
            Self::Opacity(s) => Ok(PaintValue::Opacity(
                s.peek(cx)
                    .ok_or(FallbackReason::InvalidDependency)?
                    .clamp(0., 1.),
            )),
            Self::Background {
                signal,
                affects_clip_opacity,
                last_opaque,
            } => {
                let color = *signal.peek(cx).ok_or(FallbackReason::InvalidDependency)?;
                let opaque = color.a == 255;
                if *affects_clip_opacity && opaque != *last_opaque {
                    return Err(FallbackReason::UnsupportedBinding);
                }
                *last_opaque = opaque;
                Ok(PaintValue::Background(color))
            }
            Self::Border {
                signal,
                affects_geometry,
                last_alpha_class,
            } => {
                let color = *signal.peek(cx).ok_or(FallbackReason::InvalidDependency)?;
                let class = Self::border_alpha_class(color.a);
                if *affects_geometry && class != *last_alpha_class {
                    return Err(FallbackReason::UnsupportedBinding);
                }
                *last_alpha_class = class;
                Ok(PaintValue::BorderColor(color))
            }
        }
    }
}
pub(super) struct RetainedPaint {
    root: SlotId,
    scene: CommittedScene,
    bindings: HashMap<PaintSlotId, PaintBinding>,
    focus: Option<FocusId>,
    hover: Vec<usize>,
}
struct FrameGuard(std::rc::Rc<std::cell::Cell<bool>>);
impl Drop for FrameGuard {
    fn drop(&mut self) {
        self.0.set(false);
    }
}
impl WindowContext {
    pub(crate) fn invalidate_interaction(&self, cx: &mut AppContext) {
        if let Some(lease) = &self.lease {
            cx.invalidate_window(lease.key, FallbackReason::InteractionChanged);
        } else {
            cx.request_redraw();
        }
    }
    /// Diagnostics for the most recent logical frame.
    pub fn last_frame_report(&self) -> Option<&FrameReport> {
        self.last_report.as_ref()
    }
    #[doc(hidden)]
    pub fn invalidate_environment(&mut self) {
        self.retained = None;
    }
    #[doc(hidden)]
    pub fn has_pending_frame(&self, cx: &AppContext) -> bool {
        self.retained.is_none()
            || self
                .lease
                .as_ref()
                .and_then(|l| cx.windows.get(&l.key))
                .is_none_or(|w| w.presentation_retry || w.pending.is_dirty())
    }

    #[doc(hidden)]
    pub fn acknowledge_frame(&mut self, cx: &mut AppContext, token: FrameToken) {
        let matched = if let Some(state) = cx.windows.get_mut(&token.window)
            && self.lease.as_ref().is_some_and(|l| l.key == token.window)
            && state.in_flight.as_ref().is_some_and(|(t, _)| *t == token)
        {
            state.in_flight = None;
            true
        } else {
            false
        };
        if matched {
            self.transitions_mut().acknowledge(token, cx);
        }
    }
    #[doc(hidden)]
    pub fn retry_frame(&mut self, cx: &mut AppContext, token: FrameToken) {
        let matched = if let Some(state) = cx.windows.get_mut(&token.window)
            && self.lease.as_ref().is_some_and(|l| l.key == token.window)
            && state.in_flight.as_ref().is_some_and(|(t, _)| *t == token)
        {
            state.retry();
            true
        } else {
            false
        };
        if matched {
            self.transitions_mut().retry(token);
        }
    }
    #[doc(hidden)]
    pub fn render_root_incremental(
        &mut self,
        root: &AnyView,
        cx: &mut AppContext,
        measurer: &mut dyn TextMeasurer,
    ) -> FrameOutput {
        self.prepare_frame(root, cx, measurer, false)
    }

    pub(super) fn prepare_frame(
        &mut self,
        root: &AnyView,
        cx: &mut AppContext,
        measurer: &mut dyn TextMeasurer,
        manual: bool,
    ) -> FrameOutput {
        let mut report = FrameReport::default();
        let active = self.rendering.get();
        if active
            || !cx.is_live(root.entity_id())
            || self
                .task_scope()
                .is_some_and(|scope| !cx.valid_scope(scope))
        {
            if !active {
                self.unmount(cx);
            }
            let serial = cx.next_window_serial();
            let token = cx.frame_token(WindowKey {
                app: cx.app_id(),
                serial,
            });
            report.fallback = Some(FallbackReason::InvalidDependency);
            report.damage = Damage::Full;
            if !active {
                self.last_report = Some(report.clone());
            }
            return FrameOutput {
                scene: Scene::new(),
                patch: None,
                report,
                token,
            };
        }
        self.rendering.set(true);
        let _frame = FrameGuard(self.rendering.clone());
        let scope = FrameWorkScope::begin();
        self.flush_cancelled_surface(cx);
        self.frame_id = self.frame_id.wrapping_add(1);
        if self.lease.as_ref().is_some_and(|l| {
            l.key.app != cx.app_id() || self.task_scope.is_some_and(|s| l.key != s.into())
        }) {
            self.unmount(cx);
        }
        let key = self
            .lease
            .get_or_insert_with(|| cx.window_lease(self.task_scope))
            .key;
        let token = cx.frame_token(key);
        let state = cx.windows.entry(key).or_default();
        let frame_observed = std::mem::take(&mut self.frame_observed);
        let manual_update = std::mem::take(&mut state.manual_update);
        let mut changes = state.take(token);
        if self.font_gen != measurer.font_gen() {
            self.invalidate_environment();
            self.font_gen = measurer.font_gen();
            self.fixed_measure_cache.clear();
            self.wrapped_measure_hints.clear();
        }
        let observes_bounds = manual && self.observations().has_committed();
        if let Some(old) = &self.retained {
            if old.root != root.entity_id() {
                changes.require(FallbackReason::StructureChanged);
            } else if old.focus != self.focused || old.hover != self.hovered_chain {
                changes.require(FallbackReason::InteractionChanged);
            } else if manual
                && (manual_update
                    || frame_observed
                    || self.interactive_resizing
                    || (observes_bounds
                        && old.bindings.is_empty()
                        && self.layout_bindings.is_empty()))
                && !changes.is_dirty()
            {
                // An explicit render can advance a deferred overlay or bounds observer.
                changes.require(FallbackReason::ExplicitInvalidation);
            }
        } else {
            changes.require(if self.last_report.is_none() {
                FallbackReason::InitialMount
            } else if self.last_deferred_overflow.is_some() {
                FallbackReason::ExplicitInvalidation
            } else {
                FallbackReason::EnvironmentChanged
            });
        }
        let result = if let Some(reason) = changes.fallback {
            Err(reason)
        } else {
            self.repaint(cx, &changes, &mut report)
        };
        let (scene, patch) = match result {
            Ok(pair) => pair,
            Err(reason) => {
                report.fallback = Some(reason);
                report.damage = Damage::Full;
                self.views_rebuilt = 0;
                cx.building.insert(key, Default::default());
                let candidate = self.rebuild(root, cx, measurer);
                report.views_rebuilt = self.views_rebuilt;
                if let Some((mount, value)) = candidate {
                    let scene = CommittedScene::new(value);
                    let bindings = self.install_reads(cx, key, mount, &scene);
                    let snapshot = scene.snapshot();
                    self.retained = Some(RetainedPaint {
                        root: root.entity_id(),
                        scene,
                        bindings,
                        focus: self.focused,
                        hover: self.hovered_chain.clone(),
                    });
                    cx.finish_build(key);
                    self.commit_extension_frame(token, cx);
                    (snapshot, None)
                } else {
                    report.fallback = Some(FallbackReason::DeferredOverflow);
                    self.staged = Default::default();
                    cx.finish_build(key);
                    cx.windows.entry(key).or_default().retry();
                    (Scene::new(), None)
                }
            }
        };
        cx.flush_effects();
        scope.finish(&mut report);
        self.last_report = Some(report.clone());
        #[cfg(feature = "devtools")]
        self.record_history(&report, &scene, changes.trace);
        FrameOutput {
            scene,
            patch,
            report,
            token,
        }
    }

    fn repaint(
        &mut self,
        cx: &AppContext,
        changes: &WindowChanges,
        report: &mut FrameReport,
    ) -> Result<(Scene, Option<ScenePatch>), FallbackReason> {
        let start = crate::runtime::metrics::PerformanceClock::now();
        let old = self
            .retained
            .as_mut()
            .ok_or(FallbackReason::InvalidDependency)?;
        let edits = changes
            .paint
            .iter()
            .map(|&slot| {
                let binding = old
                    .bindings
                    .get_mut(&slot)
                    .ok_or(FallbackReason::StalePaintSlot)?;
                let value = binding.value(cx)?;
                Ok(PaintEdit { slot, value })
            })
            .collect::<Result<Vec<_>, FallbackReason>>()?;
        let patch = old
            .scene
            .prepare_patch(edits)
            .map_err(|_| FallbackReason::InvalidPatch)?;
        report.damage = old
            .scene
            .apply_patch(patch.clone())
            .map_err(|_| FallbackReason::InvalidPatch)?;
        report.paint_slots_changed = patch.len() as u64;
        self.layout_time = Default::default();
        self.paint_time =
            crate::runtime::metrics::PerformanceClock::now().saturating_duration_since(start);
        Ok((old.scene.snapshot(), (!patch.is_empty()).then_some(patch)))
    }
}
