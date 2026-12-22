//! Layout measurement for shaped lines.

use std::sync::Arc;

use meneau_core::{Measure, MeasureInput, Size};

use crate::ShapedLine;

/// Intrinsic measurement for one immutable [`ShapedLine`].
///
/// The line box supplies its advance width and configured line height. The
/// adapter intentionally does not wrap or split text: wrapping is the editor's
/// responsibility. Available space and known dimensions are therefore ignored,
/// and an element smaller than the line can clip or overflow it.
///
/// Keep the handle alive across frames while the line is unchanged so retained
/// layout can reuse its geometry. Create a new handle after shaping new text.
#[derive(Clone, Debug)]
pub struct LineMeasure {
    line: Arc<ShapedLine>,
}

impl LineMeasure {
    /// Creates a measurement for `line`.
    pub fn new(line: Arc<ShapedLine>) -> Self {
        Self { line }
    }

    /// Returns the measured line.
    pub fn line(&self) -> &ShapedLine {
        &self.line
    }
}

impl From<Arc<ShapedLine>> for LineMeasure {
    fn from(line: Arc<ShapedLine>) -> Self {
        Self::new(line)
    }
}

impl Measure for LineMeasure {
    fn measure(&self, _input: MeasureInput) -> Size {
        self.line.size()
    }
}
