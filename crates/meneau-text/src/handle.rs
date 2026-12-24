//! One version of a logical line, shared with the display list.
use crate::{
    Affinity, CosmicTextEngine, LayoutGeometry, LayoutHandle, ShapedLine, TextError, TextStyle,
    WrappedLine,
};
use meneau_core::{Point, Rect, SceneTextRun, Size, TextDirection};
use std::{ops::Range, sync::Arc};

#[derive(Debug, PartialEq)]
enum Shape {
    Single(Arc<ShapedLine>),
    Wrapped(Arc<WrappedLine>),
}

/// Metadata and shaped rows retained by a layout handle.
#[derive(Debug, PartialEq)]
pub struct LineLayout {
    /// Document revision associated with this line.
    pub text_rev: u64,
    /// Font database generation used when shaping.
    pub font_gen: u64,
    /// Effective scale at layout time.
    pub scale: f32,
    /// Logical wrap constraint, absent for single-line layout.
    pub width: Option<f32>,
    /// Paragraph alignment.
    pub direction: TextDirection,
    /// Shaping parameters in logical pixels.
    pub style: TextStyle,
    text: Arc<str>,
    shape: Shape,
}
impl CosmicTextEngine {
    /// Shapes once and binds all queries to this exact source and style.
    pub fn layout_handle(
        &mut self,
        text: Arc<str>,
        text_rev: u64,
        style: &TextStyle,
        width: Option<f32>,
        direction: TextDirection,
        scale: f32,
    ) -> Result<LayoutHandle, TextError> {
        if !scale.is_finite() || scale <= 0. {
            return Err(TextError::InvalidStyle("invalid scale"));
        }
        let shape = match width {
            Some(w) => Shape::Wrapped(self.shape_wrapped_line_shared(&text, style, w)?),
            None => Shape::Single(self.shape_line_shared(&text, style)?),
        };
        Ok(LayoutHandle::new(LineLayout {
            text_rev,
            font_gen: self.font_gen(),
            scale,
            width,
            direction,
            style: style.clone(),
            text,
            shape,
        }))
    }
}
impl LineLayout {
    /// Binds a previously measured single line without shaping again.
    pub fn single(
        text: Arc<str>,
        text_rev: u64,
        font_gen: u64,
        scale: f32,
        line: Arc<ShapedLine>,
    ) -> LayoutHandle {
        LayoutHandle::new(Self {
            text_rev,
            font_gen,
            scale,
            width: None,
            direction: TextDirection::Ltr,
            style: line.style.clone(),
            text,
            shape: Shape::Single(line),
        })
    }
    /// Project a visual row from this same shaped logical line. Keep glyph
    /// identities and advances, rebasing only its origin and byte offsets.
    pub fn visual_row(&self, bytes: Range<usize>, x: f32, width: f32) -> Option<LayoutHandle> {
        let line = self.line()?;
        let text = self.text.get(bytes.clone())?;
        let mut glyphs = Vec::new();
        for glyph in &line.glyphs {
            if glyph.end <= bytes.start || glyph.start >= bytes.end {
                continue;
            }
            if glyph.start < bytes.start || glyph.end > bytes.end {
                return None;
            }
            let mut g = *glyph;
            g.start -= bytes.start;
            g.end -= bytes.start;
            g.x -= x;
            glyphs.push(g);
        }
        let row = ShapedLine {
            style: line.style.clone(),
            width: glyphs.iter().map(|g| g.x + g.width).fold(0., f32::max),
            ascent: line.ascent,
            descent: line.descent,
            line_height: line.line_height,
            rtl: line.rtl,
            glyphs,
        };
        Some(LayoutHandle::new(Self {
            text_rev: self.text_rev,
            font_gen: self.font_gen,
            scale: self.scale,
            width: Some(width),
            direction: self.direction,
            style: self.style.clone(),
            text: text.into(),
            shape: Shape::Single(Arc::new(row)),
        }))
    }
    /// Shaped single line, if unwrapped.
    pub fn line(&self) -> Option<&Arc<ShapedLine>> {
        if let Shape::Single(line) = &self.shape {
            Some(line)
        } else {
            None
        }
    }
    /// Resolves the retained glyphs in scene units without changing cluster or row boundaries.
    pub fn scene_line(run: &SceneTextRun) -> Option<Arc<ShapedLine>> {
        let layout = run.layout.as_ref()?.geometry::<Self>()?;
        if run
            .spans
            .iter()
            .any(|s| s.weight.is_some() || s.italic.is_some())
        {
            return None;
        }
        if layout.text != run.text || run.wrap {
            return None;
        }
        let mut line = layout.line()?.clone();
        let factor = run.font_size / layout.style.font_size;
        if factor != 1. {
            scale_line(Arc::make_mut(&mut line), factor);
        }
        Some(line)
    }
    /// Resolves retained wrapped rows in scene units.
    pub fn scene_rows(run: &SceneTextRun) -> Option<Arc<WrappedLine>> {
        let layout = run.layout.as_ref()?.geometry::<Self>()?;
        if run
            .spans
            .iter()
            .any(|s| s.weight.is_some() || s.italic.is_some())
        {
            return None;
        }
        let Shape::Wrapped(rows) = &layout.shape else {
            return None;
        };
        if layout.text != run.text || !run.wrap {
            return None;
        }
        let mut rows = rows.clone();
        let factor = run.font_size / layout.style.font_size;
        if factor != 1. {
            let block = Arc::make_mut(&mut rows);
            block.width *= factor;
            block.height *= factor;
            for row in &mut block.rows {
                row.top *= factor;
                scale_line(&mut row.line, factor);
            }
        }
        Some(rows)
    }
}
fn scale_line(line: &mut ShapedLine, s: f32) {
    line.style.font_size *= s;
    line.style.line_height *= s;
    line.style.letter_spacing *= s;
    line.width *= s;
    line.line_height *= s;
    line.ascent *= s;
    line.descent *= s;
    for g in &mut line.glyphs {
        g.x *= s;
        g.y *= s;
        g.width *= s;
        g.font_size *= s;
    }
}
impl LayoutGeometry for LineLayout {
    fn same_layout(&self, other: &dyn LayoutGeometry) -> bool {
        (other as &dyn std::any::Any).downcast_ref::<Self>() == Some(self)
    }
    fn size(&self) -> Size {
        match &self.shape {
            Shape::Single(l) => l.size(),
            Shape::Wrapped(w) => Size::new(w.width, w.height),
        }
    }
    fn hit(&self, p: Point) -> Option<usize> {
        if !p.x.is_finite() || !(0.0..self.size().height).contains(&p.y) {
            return None;
        }
        match &self.shape {
            Shape::Single(l) => Some(l.hit_test(&self.text, p.x).byte),
            Shape::Wrapped(w) => Some(w.hit_test(&self.text, p.x, p.y)?.hit.byte),
        }
    }
    fn caret(&self, byte: usize) -> Option<Rect> {
        if !self.text.is_char_boundary(byte) {
            return None;
        }
        match &self.shape {
            Shape::Single(l) => l.cursor_rect(&self.text, byte, Affinity::Before, 1.),
            Shape::Wrapped(w) => w.cursor_rect(&self.text, byte, Affinity::Before, 1.),
        }
    }
    fn selection(&self, bytes: Range<usize>) -> Vec<Rect> {
        let mut result = Vec::new();
        if self.text.get(bytes.clone()).is_none() {
            return result;
        }
        let mut add = |line: &ShapedLine, range: Range<usize>, top: f32| {
            let start = bytes.start.max(range.start);
            let end = bytes.end.min(range.end);
            if start >= end {
                return;
            }
            let text = &self.text[range.clone()];
            let x = line.x_at_byte(text, start - range.start, Affinity::Before);
            let y = line.x_at_byte(text, end - range.start, Affinity::After);
            result.push(Rect::new(x.min(y), top, (x - y).abs(), line.line_height));
        };
        match &self.shape {
            Shape::Single(l) => add(l, 0..self.text.len(), 0.),
            Shape::Wrapped(w) => {
                for row in &w.rows {
                    add(&row.line, row.range.clone(), row.top);
                }
            }
        }
        result
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn g14_layout_queries_and_font_invalidation() {
        let mut engine = CosmicTextEngine::new();
        let style = TextStyle::default();
        let text: Arc<str> = "one two three four".into();
        let make = |e: &mut CosmicTextEngine| {
            e.layout_handle(text.clone(), 7, &style, Some(50.), TextDirection::Ltr, 1.25)
                .unwrap()
        };
        let handle = make(&mut engine);
        assert!(handle.size().height > style.line_height);
        let caret = handle.caret(1).unwrap();
        assert_eq!(handle.hit(Point::new(caret.x + 0.5, caret.y + 1.)), Some(1));
        assert!(handle.selection(0..text.len()).len() > 1);
        let mut cache = crate::VisualLineCache::new(5);
        let input = crate::VisualLineInput::new(1.into(), &text, &style);
        let old = cache.line(&mut engine, input, 50.).unwrap();
        engine.set_sans_serif_family("Arial");
        assert_eq!(engine.shape_cache_stats().wrapped, 0);
        let fresh = cache.line(&mut engine, input, 50.).unwrap();
        assert!(!Arc::ptr_eq(&old, &fresh));
        let next = make(&mut engine);
        assert!(
            next.geometry::<LineLayout>().unwrap().font_gen
                > handle.geometry::<LineLayout>().unwrap().font_gen
        );
        assert_ne!(handle, next);
    }
}
