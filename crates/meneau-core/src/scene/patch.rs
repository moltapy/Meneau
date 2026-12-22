use super::SceneCommand;
use crate::{Color, Damage};

/// A capability for a specific paint command in one committed scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PaintSlotId {
    pub(super) namespace: u64,
    pub(super) index: u32,
    pub(super) generation: u32,
}

impl PaintSlotId {
    /// Origin scene.
    pub fn namespace(self) -> u64 {
        self.namespace
    }
    /// Command position within this generation.
    pub fn index(self) -> u32 {
        self.index
    }
    /// Increases when the slot table is replaced.
    pub fn generation(self) -> u32 {
        self.generation
    }
}

/// A paint-only replacement. Geometry and resources remain unchanged.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum PaintValue {
    /// Fill color.
    Background(Color),
    /// Stroke color.
    BorderColor(Color),
    /// Group opacity in the inclusive range zero to one.
    Opacity(f32),
}

/// One proposed change to a committed paint slot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaintEdit {
    /// Target command.
    pub slot: PaintSlotId,
    /// New paint property.
    pub value: PaintValue,
}

/// Validated, deduplicated edits against a specific scene version.
#[derive(Clone, Debug)]
pub struct ScenePatch {
    pub(super) namespace: u64,
    pub(super) base: u64,
    pub(super) edits: Vec<PaintEdit>,
    pub(super) damage: Damage,
}

impl ScenePatch {
    /// Number of slots that will change.
    pub fn len(&self) -> usize {
        self.edits.len()
    }
    /// Whether applying this patch leaves the version unchanged.
    pub fn is_empty(&self) -> bool {
        self.edits.is_empty()
    }
    /// Final edits in command order.
    pub fn edits(&self) -> &[PaintEdit] {
        &self.edits
    }
    /// Repaint required in the scene's coordinate system.
    pub fn damage(&self) -> &Damage {
        &self.damage
    }
}

/// An invalid patch is rejected before publishing any changes.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScenePatchError {
    /// Scene identity mismatch.
    #[error("paint slot belongs to another scene")]
    ForeignScene,
    /// The source version has advanced.
    #[error("scene patch base is stale")]
    StaleBase,
    /// The table was replaced.
    #[error("paint slot generation is stale")]
    StaleSlot,
    /// An edit addresses an incompatible command.
    #[error("paint value does not match slot kind")]
    SlotKindMismatch,
    /// A scalar is outside its domain.
    #[error("invalid paint value")]
    InvalidValue,
    /// Inconsistent or missing command.
    #[error("invalid scene fragment")]
    InvalidFragment,
    /// A fresh scene identity is required.
    #[error("paint slot generation exhausted")]
    GenerationExhausted,
}

impl SceneCommand {
    pub(super) fn paint_value(&self) -> Option<PaintValue> {
        use PaintValue::*;
        match self {
            Self::FillRect { color, .. } | Self::FillCornersRect { color, .. } => {
                Some(Background(*color))
            }
            Self::StrokeRect { color, .. } | Self::StrokeEdgesRect { color, .. } => {
                Some(BorderColor(*color))
            }
            Self::PushOpacity { alpha } => Some(Opacity(*alpha)),
            _ => None,
        }
    }

    // Construct only the changed command. No snapshot payload is cloned.
    pub(super) fn painted(&self, value: PaintValue) -> Result<Self, ScenePatchError> {
        use PaintValue::*;
        Ok(match (self, value) {
            (Self::FillRect { rect, radius, .. }, Background(color)) => Self::FillRect {
                rect: *rect,
                radius: *radius,
                color,
            },
            (Self::FillCornersRect { rect, radii, .. }, Background(color)) => {
                Self::FillCornersRect {
                    rect: *rect,
                    radii: *radii,
                    color,
                }
            }
            (
                Self::StrokeRect {
                    rect,
                    radius,
                    width,
                    ..
                },
                BorderColor(color),
            ) => Self::StrokeRect {
                rect: *rect,
                radius: *radius,
                width: *width,
                color,
            },
            (
                Self::StrokeEdgesRect {
                    rect,
                    radii,
                    widths,
                    ..
                },
                BorderColor(color),
            ) => Self::StrokeEdgesRect {
                rect: *rect,
                radii: *radii,
                widths: *widths,
                color,
            },
            (Self::PushOpacity { .. }, Opacity(alpha)) => {
                if !(0.0..=1.0).contains(&alpha) {
                    return Err(ScenePatchError::InvalidValue);
                }
                Self::PushOpacity { alpha }
            }
            _ => return Err(ScenePatchError::SlotKindMismatch),
        })
    }
}
