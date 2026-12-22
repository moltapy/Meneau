//! Chrome Trace Event export for presented frame timings.
//!
//! [`ChromeTrace`] writes one complete event per frame phase. The window layer
//! already measures each phase separately; this writer aligns those measured
//! durations on a monotonic timeline relative to trace creation. It does not
//! measure new spans, hook into `tracing`, or claim wall-clock synchronization
//! with the compositor.

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use crate::FrameStats;

/// Streams [`FrameStats`] to a Chrome Trace Event JSON file.
///
/// The file is a JSON array of complete (`"ph":"X"`) events with timestamps
/// relative to [`ChromeTrace::create`]. Each presented frame emits a `frame`
/// event covering [`FrameStats::total`], followed by `prepare`, `build`,
/// `build/layout`, `build/paint`, `acquire`, `encode`, and `present` events.
/// Latency and renderer counters are attached to the frame event as arguments.
///
/// Phase starts are reconstructed from the measured durations in
/// [`FrameStats`]: they are not independently timestamped by the window and do
/// not account for untracked gaps inside `total`. This is a frame timeline, not
/// a general `tracing` subscriber.
///
/// Call [`finish`](Self::finish) to close the JSON array. Dropping the writer
/// also attempts to close it, but write errors cannot be reported from `Drop`.
pub struct ChromeTrace {
    writer: BufWriter<File>,
    started: Instant,
    first: bool,
    finished: bool,
}

impl ChromeTrace {
    /// Creates a trace file at `path` and writes the opening JSON array.
    ///
    /// Parent directories must already exist. Any I/O error is returned
    /// without leaving a usable trace object.
    pub fn create(path: impl AsRef<Path>) -> io::Result<Self> {
        let file = File::create(path)?;
        let mut writer = BufWriter::new(file);
        writer.write_all(b"[")?;
        Ok(Self {
            writer,
            started: Instant::now(),
            first: true,
            finished: false,
        })
    }

    /// Appends the events for one presented frame.
    ///
    /// Timestamps are relative to the moment the trace was created. The frame
    /// ends at the current monotonic time; its start is that end minus
    /// [`FrameStats::total`]. Calls are intended to arrive in presentation
    /// order.
    pub fn record(&mut self, stats: &FrameStats) -> io::Result<()> {
        let ended = self.started.elapsed();
        self.record_at(stats, ended)
    }

    fn record_at(&mut self, stats: &FrameStats, ended: Duration) -> io::Result<()> {
        let frame_start = ended.saturating_sub(stats.total);
        let args = frame_args(stats);
        self.event("frame", frame_start, stats.total, &args)?;

        let mut cursor = frame_start;
        self.event("prepare", cursor, stats.prepare, "")?;
        cursor += stats.prepare;

        self.event("build", cursor, stats.build, "")?;
        if let Some(layout) = stats.layout {
            self.event("build/layout", cursor, layout, "")?;
        }
        if let Some(paint) = stats.paint {
            let paint_start = cursor + stats.layout.unwrap_or_default();
            self.event("build/paint", paint_start, paint, "")?;
        }
        cursor += stats.build;

        self.event("acquire", cursor, stats.acquire, "")?;
        cursor += stats.acquire;
        self.event("encode", cursor, stats.encode, "")?;
        cursor += stats.encode;
        self.event("present", cursor, stats.present, "")?;

        if let Some(input) = stats.input_to_present {
            self.event("input->present", ended.saturating_sub(input), input, "")?;
        }
        Ok(())
    }

    /// Writes the closing JSON array and flushes the file.
    ///
    /// Calling this is preferred over relying on `Drop`, because it reports
    /// the final write error.
    pub fn finish(mut self) -> io::Result<()> {
        self.close()
    }

    fn close(&mut self) -> io::Result<()> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        self.writer.write_all(b"]\n")?;
        self.writer.flush()
    }

    fn event(
        &mut self,
        name: &str,
        start: Duration,
        duration: Duration,
        args: &str,
    ) -> io::Result<()> {
        if !self.first {
            self.writer.write_all(b",\n")?;
        }
        self.first = false;
        write!(
            self.writer,
            "{{\"name\":\"{name}\",\"ph\":\"X\",\"ts\":{},\"dur\":{},\"pid\":1,\"tid\":1",
            microseconds(start),
            microseconds(duration),
        )?;
        if !args.is_empty() {
            write!(self.writer, ",\"args\":{{{args}}}")?;
        }
        self.writer.write_all(b"}")
    }
}

impl Drop for ChromeTrace {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

fn microseconds(duration: Duration) -> String {
    format!("{:.3}", duration.as_secs_f64() * 1_000_000.0)
}

fn frame_args(stats: &FrameStats) -> String {
    format!(
        concat!(
            "\"frame\":{},\"width\":{},\"height\":{},",
            "\"scene_commands\":{},",
            "\"update_us\":{},\"gpu_encode_us\":{},",
            "\"scene_text_runs\":{},",
            "\"rects\":{},\"glyphs\":{},\"draw_calls\":{},",
            "\"damage_rects\":{},\"damage_pixels\":{},",
            "\"atlas_uploads\":{},\"atlas_upload_bytes\":{},",
            "\"instance_upload_bytes\":{},\"glyph_cache_hits\":{},",
            "\"atlas_entries\":{},\"atlas_pixels\":{},",
            "\"atlas_capacity_pixels\":{}"
        ),
        stats.frame,
        stats.width,
        stats.height,
        stats.scene_commands,
        stats.update.as_micros(),
        stats.gpu_encode.as_micros(),
        stats.scene_text_runs,
        stats.render.rects,
        stats.render.glyphs,
        stats.render.draw_calls,
        stats.render.damage_rects,
        stats.render.damage_pixels,
        stats.render.atlas_uploads,
        stats.render.atlas_upload_bytes,
        stats.render.instance_upload_bytes,
        stats.render.glyph_cache_hits,
        stats.render.atlas_entries,
        stats.render.atlas_pixels,
        stats.render.atlas_capacity_pixels,
    )
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::RenderStats;

    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "meneau-{name}-{}-{}.json",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ))
    }

    fn stats(frame: u64) -> FrameStats {
        FrameStats {
            frame,
            width: 800,
            height: 600,
            input_to_present: Some(Duration::from_micros(2_500)),
            since_last_frame: None,
            prepare: Duration::from_micros(500),
            acquire: Duration::from_micros(250),
            build: Duration::from_millis(2),
            layout: Some(Duration::from_micros(900)),
            paint: Some(Duration::from_micros(400)),
            encode: Duration::from_millis(1),
            present: Duration::from_micros(300),
            total: Duration::from_millis(4),
            scene_commands: 12,
            update: Duration::ZERO,
            gpu_encode: Duration::from_millis(1),
            scene_text_runs: 3,
            render: {
                let mut render = RenderStats::default();
                render.rects = 10;
                render.glyphs = 7;
                render.draw_calls = 2;
                render.damage_rects = 1;
                render.damage_pixels = 480_000;
                render.atlas_uploads = 4;
                render.instance_upload_bytes = 128;
                render.atlas_upload_bytes = 4_096;
                render.glyph_cache_hits = 9;
                render.atlas_entries = 4;
                render.atlas_pixels = 1_024;
                render.atlas_capacity_pixels = 4_194_304;
                render
            },
        }
    }

    #[test]
    fn writes_closed_trace_with_phase_events() {
        let path = temp_path("chrome-trace");
        let mut trace = ChromeTrace::create(&path).expect("create trace");
        trace
            .record_at(&stats(1), Duration::from_millis(20))
            .unwrap();
        trace
            .record_at(&stats(2), Duration::from_millis(40))
            .unwrap();
        trace.finish().expect("finish trace");

        let text = fs::read_to_string(&path).expect("read trace");
        fs::remove_file(&path).unwrap();
        assert!(text.starts_with('['));
        assert!(text.ends_with("]\n"));
        assert_eq!(text.matches("\"name\":\"frame\"").count(), 2);
        assert!(text.contains("\"name\":\"prepare\""));
        assert!(text.contains("\"name\":\"build\""));
        assert!(text.contains("\"name\":\"build/layout\""));
        assert!(text.contains("\"name\":\"build/paint\""));
        assert!(text.contains("\"name\":\"acquire\""));
        assert!(text.contains("\"name\":\"encode\""));
        assert!(text.contains("\"name\":\"present\""));
        assert!(text.contains("\"name\":\"input->present\""));
        assert!(text.contains("\"frame\":2"));
        assert!(text.contains("\"glyph_cache_hits\":9"));
        assert!(!text.contains("NaN"));
        assert!(!text.contains("inf"));
    }

    #[test]
    fn missing_application_phases_are_omitted() {
        let path = temp_path("chrome-trace-no-app-phases");
        let mut trace = ChromeTrace::create(&path).expect("create trace");
        let mut stats = stats(1);
        stats.layout = None;
        stats.paint = None;
        stats.input_to_present = None;
        trace.record_at(&stats, Duration::from_millis(20)).unwrap();
        trace.finish().expect("finish trace");

        let text = fs::read_to_string(&path).expect("read trace");
        fs::remove_file(&path).unwrap();
        assert!(!text.contains("build/layout"));
        assert!(!text.contains("build/paint"));
        assert!(!text.contains("input->present"));
    }

    #[test]
    fn empty_trace_is_still_valid_json() {
        let path = temp_path("chrome-trace-empty");
        let trace = ChromeTrace::create(&path).expect("create trace");
        trace.finish().expect("finish trace");

        let text = fs::read_to_string(&path).expect("read trace");
        fs::remove_file(&path).unwrap();
        assert_eq!(text, "[]\n");
    }
}
