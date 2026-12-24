//! Text shaping and line geometry for Meneau.
//!
//! This crate owns the boundary between an editor and a shaping backend:
//!
//! 1. The editor gives [`TextEngine::shape_line`] one line and a
//!    [`TextStyle`].
//! 2. The engine returns an immutable [`ShapedLine`] with byte clusters and
//!    visual positions.
//! 3. The editor asks that line for hit testing, caret positions, and
//!    measurement. [`WrapEngine`] can split one logical line into visual rows
//!    at an explicit width, and [`VisualLineCache`] can shape and cache only a
//!    caller-supplied visible window. The editor still owns the whole-buffer
//!    mapping, folding, and the decision about which projected lines are
//!    visible. [`LineMeasure`] adapts a shared shaped line to Meneau's layout
//!    measurement trait.
//!
//! The crate caches visible windows but does not build a whole-document
//! layout. It also does not paint:
//! [`GlyphRasterizer`] converts a shaped glyph into an atlas-ready bitmap, but
//! texture atlases and draw calls belong to the renderer.
//!
//! # Example
//!
//! ```
//! use meneau_config::TextConfig;
//! use meneau_text::{CosmicTextEngine, TextEngine, TextStyle};
//!
//! let mut engine = CosmicTextEngine::new();
//! let style = TextStyle::from_config(&TextConfig::default());
//! let line = engine.shape_line("Meneau", &style).expect("shaped line");
//! assert!(line.width > 0.0);
//! assert_eq!(line.hit_test("Meneau", 0.0).byte, 0);
//! ```
#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod cache;
mod cosmic;
#[cfg(feature = "editing")]
mod diff;
#[cfg(feature = "editing")]
mod edit;
mod engine;
mod font;
mod handle;
mod layout;
pub use handle::LineLayout;
pub use meneau_core::{LayoutGeometry, LayoutHandle, TextDecoration};
mod measure;
mod raster;
mod shape;
mod wrap;

pub use cache::{
    LineKey, VisualLine, VisualLineCache, VisualLineCacheStats, VisualLineInput, VisualRowRef,
    VisualWindow,
};
pub use cosmic::CosmicTextEngine;
#[cfg(feature = "editing")]
pub use diff::{LineChange, TextChange};
#[cfg(feature = "editing")]
pub use edit::{Composition, DEFAULT_UNDO_LIMIT, TextEdit, TextSelection};
pub use engine::TextEngine;
pub use font::{FontId, FontWeight, TextError, TextStyle, scene_text_style};
pub use measure::LineMeasure;
pub use meneau_config::FontFamily;
pub use raster::{GlyphContent, GlyphImage, GlyphRasterizer};
pub use shape::{Affinity, Hit, ShapedGlyph, ShapedLine};
pub use wrap::{WrapEngine, WrappedHit, WrappedLine, WrappedRow};

/// Iterates over the extended grapheme clusters of `text` with their UTF-8 byte offsets.
pub fn grapheme_indices(text: &str) -> impl DoubleEndedIterator<Item = (usize, &str)> {
    unicode_segmentation::UnicodeSegmentation::grapheme_indices(text, true)
}

/// Commonly used text types.
pub mod prelude {
    pub use crate::{
        Affinity, CosmicTextEngine, FontFamily, FontId, FontWeight, GlyphContent, GlyphImage,
        GlyphRasterizer, Hit, LineKey, LineMeasure, ShapedGlyph, ShapedLine, TextEngine, TextError,
        TextStyle, VisualLine, VisualLineCache, VisualLineCacheStats, VisualLineInput,
        VisualRowRef, VisualWindow, WrapEngine, WrappedHit, WrappedLine, WrappedRow,
    };
    #[cfg(feature = "editing")]
    pub use crate::{
        Composition, DEFAULT_UNDO_LIMIT, LineChange, TextChange, TextEdit, TextSelection,
    };
}
