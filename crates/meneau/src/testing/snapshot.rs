use super::{TestError, TestSession, TestWindowId};
use crate::verification::{CapturedFrame, FixedRasterizer, FrameCapture, FrameSource};
use meneau_ui::runtime::diagnostics::FrameDiagnostics;

/// Owned comparison data from one committed frame.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub(super) frame: CapturedFrame,
    pub(super) font: String,
    pub(super) serial: u64,
}
impl Snapshot {
    /// Encoded, straight-alpha RGBA8 image.
    pub fn png(&self) -> &[u8] {
        &self.frame.png
    }
    /// Captured command signatures, semantic nodes and frame counters.
    pub fn diagnostics(&self) -> &FrameDiagnostics {
        &self.frame.diagnostics
    }
    /// Source of the glyph pixels, including the supplied font fingerprint.
    pub fn font_fingerprint(&self) -> &str {
        &self.font
    }
}

impl TestSession {
    /// Captures the latest presentation without advancing the clock or consuming invalidations.
    pub fn snapshot(&mut self, id: TestWindowId) -> Result<Snapshot, TestError> {
        let semantics = self.query_semantic_tree(id)?;
        let window = self.windows.get(&id).ok_or(TestError::WindowClosed)?;
        if !window.presented {
            return Err(TestError::FrameUnavailable);
        }
        let mut fixed = FixedRasterizer;
        let rasterizer: &mut dyn meneau_text::GlyphRasterizer = match self.fonts.as_deref_mut() {
            Some(fonts) => fonts,
            None => &mut fixed,
        };
        let frame = rasterizer.capture(FrameSource {
            scene: window.pipeline.scene(),
            report: &window.pipeline.report,
            semantics: &semantics,
            width: self.pixels.0,
            height: self.pixels.1,
            scale_factor: self.options.scale_factor,
        })?;
        Ok(Snapshot {
            frame,
            serial: window.serial,
            font: self.fingerprint.clone(),
        })
    }
    /// Captures a PNG using the same renderer as visual snapshot assertions.
    pub fn screenshot_png(&mut self, id: TestWindowId) -> Result<Vec<u8>, TestError> {
        Ok(self.snapshot(id)?.frame.png)
    }
}
