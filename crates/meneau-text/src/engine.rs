use meneau_core::Size;

use crate::{ShapedLine, TextError, TextStyle};

/// A backend that shapes one line of text.
///
/// The engine is a backend boundary, not an editor buffer. It receives one
/// logical line and returns an immutable [`ShapedLine`]. Whole-buffer mapping,
/// folding, soft-wrap policy, selection geometry, and caching belong to the
/// editor, which can shape only the visible lines. A backend that supports
/// width-constrained rows implements [`crate::WrapEngine`] separately.
///
/// Engines may mutate internal caches, so shaping takes `&mut self`.
pub trait TextEngine {
    /// Increases when previously shaped geometry can no longer be reused.
    fn font_generation(&self) -> u64 {
        0
    }

    /// Shapes a single line without wrapping.
    ///
    /// `text` must not contain `\n` or `\r`. The returned line keeps byte
    /// cluster ranges into the original `text`; tabs are shaped using the
    /// style's tab width rather than expanded by the caller.
    fn shape_line(&mut self, text: &str, style: &TextStyle) -> Result<ShapedLine, TextError>;

    /// Shapes a line and returns its size.
    ///
    /// This is a convenience method. Editors that need hit testing or
    /// painting should call [`TextEngine::shape_line`] once and retain the
    /// result instead of measuring and shaping separately.
    fn measure(&mut self, text: &str, style: &TextStyle) -> Result<Size, TextError> {
        let line = self.shape_line(text, style)?;
        Ok(line.size())
    }
}
