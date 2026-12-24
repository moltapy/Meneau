//! Read-only numeric layout constraints for diagnostic hosts.
use crate::{Kernel, NodeId};
use serde::{Deserialize, Serialize};
use taffy::{Dimension, ExpandedDimension};

/// Numeric layout specification. Tag 0 is auto, 1 is pixels, 2 is percent,
/// 3 and 4 are intrinsic min and max, 5 is stretch, 6 is content, 7–9 are fit.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct LayoutConstraint(pub u8, pub f32);
impl From<Dimension> for LayoutConstraint {
    fn from(d: Dimension) -> Self {
        use ExpandedDimension::*;
        let (kind, value) = match d.expand() {
            Auto => (0, 0.),
            Length(v) => (1, v),
            Percent(v) => (2, v * 100.),
            MinContent => (3, 0.),
            MaxContent => (4, 0.),
            Stretch => (5, 0.),
            Content => (6, 0.),
            FitContent => (7, 0.),
            FitContentPx(v) => (8, v),
            FitContentPercent(v) => (9, v * 100.),
        };
        Self(kind, if value.is_finite() { value } else { 0. })
    }
}
impl std::fmt::Display for LayoutConstraint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            0 => f.write_str("auto"),
            1 => write!(f, "{:.1}px", self.1),
            2 => write!(f, "{:.1}%", self.1),
            3 => f.write_str("min-content"),
            4 => f.write_str("max-content"),
            5 => f.write_str("stretch"),
            6 => f.write_str("content"),
            7 => f.write_str("fit-content"),
            8 => write!(f, "fit {:.1}px", self.1),
            9 => write!(f, "fit {:.1}%", self.1),
            _ => f.write_str("?"),
        }
    }
}

/// Layout inputs at the time a node was inspected.
#[derive(Clone, Copy, Debug)]
pub struct LayoutInputs {
    /// Preferred, minimum and maximum sizes as width and height pairs.
    pub constraints: [[LayoutConstraint; 2]; 3],
    /// Whether the box is positioned absolutely.
    pub absolute: bool,
}

impl Kernel {
    /// Read effective dimensions including any live splitter preview.
    pub fn layout_inputs(&self, id: NodeId) -> Option<LayoutInputs> {
        let style = self.layout_style(id)?;
        Some(LayoutInputs {
            constraints: [
                [style.size.width.into(), style.size.height.into()],
                [
                    Dimension::from(style.min_size.width).into(),
                    Dimension::from(style.min_size.height).into(),
                ],
                [
                    Dimension::from(style.max_size.width).into(),
                    Dimension::from(style.max_size.height).into(),
                ],
            ],
            absolute: style.position == taffy::Position::Absolute,
        })
    }
}
