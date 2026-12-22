//! Offline snapshot comparison reports.
use super::{Snapshot, TestError, TestSession, TestWindowId};
use crate::verification::{CapturedFrame, base64, png_bytes};
use meneau_ui::runtime::diagnostics::{DiagnosticDiff, FrameDiagnostics};
use std::{fs, io, path::PathBuf};

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
fn safe_name(test: &str) -> String {
    test.chars()
        .take(80)
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

struct Pixels {
    mask: Vec<u8>,
    width: u32,
    height: u32,
    count: usize,
    peak: u8,
}

fn pixel(frame: &CapturedFrame, x: u32, y: u32) -> Option<&[u8]> {
    if x >= frame.width || y >= frame.height {
        return None;
    }
    let offset = ((y * frame.width + x) * 4) as usize;
    frame.rgba.get(offset..offset + 4)
}

fn compare(a: &CapturedFrame, b: &CapturedFrame) -> Result<Pixels, TestError> {
    let width = a.width.max(b.width);
    let height = a.height.max(b.height);
    if u64::from(width) * u64::from(height) > 16_777_216 {
        return Err(TestError::CheckFailed(format!(
            "diff canvas {width}x{height} exceeds the 16,777,216 pixel limit"
        )));
    }
    let mut mask = Vec::with_capacity((width * height * 4) as usize);
    let mut count = 0;
    let mut peak = 0;
    for y in 0..height {
        for x in 0..width {
            let delta = match (pixel(a, x, y), pixel(b, x, y)) {
                (Some(left), Some(right)) => left
                    .iter()
                    .zip(right)
                    .map(|(l, r)| l.abs_diff(*r))
                    .max()
                    .unwrap_or(0),
                (None, None) => 0,
                _ => 255,
            };
            if delta > 0 {
                count += 1;
                peak = peak.max(delta);
                mask.extend([255, 255 - delta, 40, 255]);
            } else {
                mask.extend([18, 24, 36, 255]);
            }
        }
    }
    Ok(Pixels {
        mask,
        width,
        height,
        count,
        peak,
    })
}

impl TestSession {
    /// Compares pixels and semantics. On failure a self-contained HTML report
    /// includes both actual images, even for a purely semantic change.
    pub fn assert_snapshot(
        &mut self,
        id: TestWindowId,
        test: &str,
        expected: &Snapshot,
    ) -> Result<(), TestError> {
        self.compare_snapshot(id, test, expected, true, true)
    }

    /// Checks only rendered pixels, including image dimensions and font identity.
    pub fn assert_visual_snapshot(
        &mut self,
        id: TestWindowId,
        test: &str,
        expected: &Snapshot,
    ) -> Result<(), TestError> {
        self.compare_snapshot(id, test, expected, true, false)
    }

    /// Checks semantic content independently of transient input generations.
    pub fn assert_semantic_snapshot(
        &mut self,
        id: TestWindowId,
        test: &str,
        expected: &Snapshot,
    ) -> Result<(), TestError> {
        self.compare_snapshot(id, test, expected, false, true)
    }

    fn compare_snapshot(
        &mut self,
        id: TestWindowId,
        test: &str,
        expected: &Snapshot,
        visual: bool,
        semantic: bool,
    ) -> Result<(), TestError> {
        let actual = self.snapshot(id)?;
        let a = &expected.frame;
        let b = &actual.frame;
        let semantics =
            FrameDiagnostics::semantic_diff(&a.diagnostics.semantics, &b.diagnostics.semantics);
        let different_fonts = expected.font != actual.font;
        if (!visual
            || (!different_fonts && a.width == b.width && a.height == b.height && a.rgba == b.rgba))
            && (!semantic || semantics.is_empty())
        {
            return Ok(());
        }
        let commands =
            FrameDiagnostics::scene_diff(&a.diagnostics.commands, &b.diagnostics.commands);
        let pixels = compare(a, b)?;
        let reason = format!(
            "{}{} changed pixels ({:.4}%), maximum channel error {}, dimensions {}x{} -> {}x{}, {} semantic changes",
            if different_fonts {
                "Different font environments. Pixel results are not comparable. "
            } else {
                ""
            },
            pixels.count,
            pixels.count as f64 * 100. / f64::from(pixels.width * pixels.height),
            pixels.peak,
            a.width,
            a.height,
            b.width,
            b.height,
            semantics.len()
        );
        let write = || -> io::Result<PathBuf> {
            let dir = self.options.report_dir.join(&self.options.run_id);
            fs::create_dir_all(&dir)?;
            let path = dir.join(format!(
                "{}-{}-{}.html",
                safe_name(test),
                id.raw(),
                actual.serial
            ));
            let heat =
                png_bytes(&pixels.mask, pixels.width, pixels.height).map_err(io::Error::other)?;
            let meta = format!(
                "Run {} | Window {} | Frame {} -> {} | Viewport {:?} | DPI scale {} -> {} | Fonts {} -> {}",
                self.options.run_id,
                id.raw(),
                expected.serial,
                actual.serial,
                self.options.viewport,
                a.scale_factor,
                b.scale_factor,
                expected.font,
                actual.font
            );
            let reports = format!(
                "Baseline {:#?}\nActual {:#?}",
                a.diagnostics.report, b.diagnostics.report
            );
            let mut html = String::new();
            // Expand each template token once. User data is never reinterpreted as markup.
            for (i, part) in include_str!("report.html").split("{{").enumerate() {
                if i == 0 {
                    html.push_str(part);
                    continue;
                }
                let Some((token, tail)) = part.split_once("}}") else {
                    return Err(io::Error::other("invalid report template"));
                };
                html.push_str(&match token {
                    "test" => escape(test),
                    "meta" => escape(&meta),
                    "reason" => escape(&reason),
                    "before" => base64(&a.png),
                    "after" => base64(&b.png),
                    "heat" => base64(&heat),
                    "commands" => escape(&format!("{commands:#?}")),
                    "semantics" => escape(&format!("{semantics:#?}")),
                    "reports" => escape(&reports),
                    _ => return Err(io::Error::other("invalid report field")),
                });
                html.push_str(tail);
            }
            fs::write(&path, html)?;
            Ok(path)
        };
        let report = write();
        Err(TestError::Assertion { reason, report })
    }
}
