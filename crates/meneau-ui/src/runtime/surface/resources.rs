//! Window-owned state, kept distinct from the per-frame command buffer.
use super::{Surface, SurfaceContext, SurfaceError};
use crate::runtime::{InteractKey, WindowContext, painter::Recording};
use meneau_core::Rect;

pub(super) fn prepare<S: Surface>(
    description: &S,
    cx: &mut SurfaceContext<'_>,
    state: &mut S::State,
    clip: Rect,
) -> Result<Recording, SurfaceError> {
    let prepared = description.prepare(state, cx)?;
    let scale = cx.scale_factor();
    let mut recording = Recording::default();
    let mut result = Ok(());
    recording
        .painter_with_scale(clip, scale)
        .with_clip(clip, |p| {
            result = description.draw(&prepared, p);
        });
    result?;
    Ok(recording)
}

pub(super) fn state<S: Surface>(
    window: &mut WindowContext,
    key: &InteractKey,
) -> Result<S::State, SurfaceError> {
    window
        .take_surface_state::<S>(key)
        .ok_or(SurfaceError::DuplicateRegion)
}
