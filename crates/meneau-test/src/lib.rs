//! Deterministic drivers of the production kernel.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

use base64::{Engine, engine::general_purpose::STANDARD};
use kernel::{CommittedFrame, Kernel, KernelClock, Size, WindowKey};
pub use meneau_kernel as kernel;
use meneau_render::{Image, ReferenceError, retained_image};
use meneau_text::CosmicTextEngine;
use std::{cell::RefCell, io, path::Path, rc::Rc, time::Duration};

/// Test-controlled monotonic clock.
#[derive(Default, Clone)]
pub struct VirtualClock(std::rc::Rc<std::cell::Cell<Duration>>);
impl VirtualClock {
    /// Advance virtual time without sleeping.
    pub fn advance(&mut self, d: Duration) {
        self.0.set(self.0.get().saturating_add(d))
    }
}
impl KernelClock for VirtualClock {
    fn elapsed(&self) -> Duration {
        self.0.get()
    }
}
/// A headless surface. Input and application updates go directly to the kernel.
pub struct Session {
    fonts: Rc<RefCell<CosmicTextEngine>>,
    /// The production execution path.
    pub kernel: Kernel,
    /// Driver time.
    pub clock: VirtualClock,
    /// Bounded trace recorder.
    pub timeline: meneau_devtools::Timeline,
}
impl Session {
    /// Create a logical window.
    pub fn new(key: WindowKey, width: u16, height: u16) -> Self {
        let mut fonts = CosmicTextEngine::new_empty();
        fonts.load_font_data(epaint_default_fonts::HACK_REGULAR.to_vec());
        fonts.set_sans_serif_family("Hack");
        let fonts = Rc::new(RefCell::new(fonts));
        let layout_fonts = fonts.clone();
        let mut kernel =
            Kernel::with_text_measure(key, Size::new(width as f32, height as f32), move |run| {
                kernel::measure_text(&mut layout_fonts.borrow_mut(), run)
            });
        let clock = VirtualClock::default();
        kernel.set_clock(clock.clone());
        Self {
            kernel,
            fonts,
            clock,
            timeline: meneau_devtools::Timeline::new(120),
        }
    }
    /// Simulate a successful or failed presentation.
    pub fn present(&mut self, success: bool) -> Option<CommittedFrame> {
        let frame = self.kernel.prepare_frame()?;
        self.timeline.observe(&frame.trace);
        if success {
            self.kernel.acknowledge_frame(frame.token);
        } else {
            self.kernel.retry_frame(frame.token);
        }
        Some(frame)
    }
    /// Obtain an independent, full semantic snapshot and fixed-font pixel image.
    pub fn snapshot(&mut self) -> Result<Snapshot, ReferenceError> {
        self.snapshot_with_overlay(|_, _| {})
    }
    /// Capture the retained scene with the same logical-coordinate overlay used on desktop.
    /// The overlay is applied only to the captured scene, without modifying kernel state.
    pub fn snapshot_with_overlay(
        &mut self,
        overlay: impl FnOnce(&Kernel, &mut kernel::core::Scene),
    ) -> Result<Snapshot, ReferenceError> {
        self.kernel.request_accessibility_snapshot();
        let frame = self.kernel.prepare_frame().ok_or(ReferenceError::Scene)?;
        let size = self.kernel.viewport();
        let mut scene = self.kernel.scene();
        overlay(&self.kernel, &mut scene);
        let pixels = retained_image(
            &scene,
            size.width as u16,
            size.height as u16,
            &mut self.fonts.borrow_mut(),
        );
        self.timeline.observe(&frame.trace);
        match pixels {
            Ok(image) => {
                self.kernel.acknowledge_frame(frame.token);
                Ok(Snapshot {
                    image,
                    semantics: self.kernel.semantic_snapshot(),
                })
            }
            Err(e) => {
                self.kernel.retry_frame(frame.token);
                Err(e)
            }
        }
    }
}
/// Deterministic image and semantic representation.
pub struct Snapshot {
    /// Straight RGBA pixels.
    pub image: Image,
    /// Canonically ordered semantics.
    pub semantics: String,
}
fn png_bytes(width: u32, height: u32, data: &[u8]) -> io::Result<Vec<u8>> {
    let mut buffer = vec![];
    let mut enc = png::Encoder::new(&mut buffer, width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(data)?;
    Ok(buffer)
}
fn png(width: u32, height: u32, data: &[u8]) -> io::Result<String> {
    Ok(STANDARD.encode(png_bytes(width, height, data)?))
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
impl Snapshot {
    /// Save the rendered pixels without embedding accessibility labels or document metadata.
    pub fn save_png(&self, path: impl AsRef<Path>) -> io::Result<()> {
        std::fs::write(
            path,
            png_bytes(self.image.width(), self.image.height(), self.image.pixels())?,
        )
    }
    /// Returns true on exact equality. On mismatch writes a self-contained report.
    pub fn compare(&self, actual: &Self, path: impl AsRef<Path>) -> io::Result<bool> {
        let (a, b) = (&self.image, &actual.image);
        let w = a.width().max(b.width());
        let h = a.height().max(b.height());
        if a.width() == b.width()
            && a.height() == b.height()
            && a.pixels() == b.pixels()
            && self.semantics == actual.semantics
        {
            return Ok(true);
        }
        if u64::from(w) * u64::from(h) > 16_777_216 {
            return Err(io::Error::other("diff surface too large"));
        }
        let mut diff = vec![];
        let mut count = 0;
        for y in 0..h {
            for x in 0..w {
                if a.pixel(x, y) != b.pixel(x, y) {
                    count += 1;
                    diff.extend([240, 40, 70, 255])
                } else {
                    diff.extend([0, 0, 0, 0])
                }
            }
        }
        let mut html = format!(
            "<!doctype html><meta charset=utf-8><title>Snapshot difference</title><style>body{{font:16px system-ui;background:#f1f3f6;margin:2rem;color:#162232}}img{{background:white;max-width:100%}}pre{{white-space:pre-wrap}}</style><h1>{count} changed pixels</h1>"
        );
        for (label, image, semantics) in [
            ("Expected", a, &self.semantics),
            ("Actual", b, &actual.semantics),
        ] {
            html += &format!(
                "<h2>{label}</h2><img alt='{label}' src='data:image/png;base64,{}'><pre>{}</pre>",
                png(image.width(), image.height(), image.pixels())?,
                escape(semantics)
            );
        }
        html += &format!(
            "<h2>Pixel difference</h2><img alt='Difference' src='data:image/png;base64,{}'>",
            png(w, h, &diff)?
        );
        std::fs::write(path, html)?;
        Ok(false)
    }
}
