//! Unit tests for the wgpu renderer and glyph atlas.

use std::sync::Arc;

use super::*;
use crate::atlas::{
    ATLAS_SIZE, AtlasBand, AtlasEntry, AtlasRect, FreeBands, FreeRects, GlyphAtlas, GlyphKey,
};
use crate::gpu::{TestImageIndex as ImageIndex, changed_span, image_fingerprint};
#[cfg(feature = "software")]
use meneau_core::BlendMode;
use meneau_core::{Color, ImageData, Point, Rect, Scene, SceneCommand, SceneTextRun};
use meneau_text::{
    CosmicTextEngine, FontWeight, GlyphContent, GlyphImage, GlyphRasterizer, LineLayout,
    ShapedGlyph, ShapedLine, TextEngine, TextError, TextStyle,
};

fn scene_with_lines(lines: &[(&ShapedLine, Point, Color)]) -> Scene {
    let mut scene = Scene::new();
    for &(line, origin, color) in lines {
        let text: Arc<str> = Arc::from("x");
        let layout = LineLayout::single(Arc::clone(&text), 0, 0, 1.0, Arc::new(line.clone()));
        let mut run = SceneTextRun::new(
            Rect::new(
                origin.x,
                origin.y,
                line.width.max(1.0),
                line.line_height.max(1.0),
            ),
            text,
            color,
        );
        run.layout = Some(layout);
        run.font_size = line.style.font_size;
        run.line_height = line.line_height;
        run.weight = line.style.weight.value();
        run.italic = line.style.italic;
        run.letter_spacing = line.style.letter_spacing;
        scene.push_text(run);
    }
    scene
}

/// Serializes GPU tests across this module and `golden_tests`: tracing
/// callsite interest is process-global, and creating concurrent GPU
/// devices in one process crashes some drivers (such as DX12/OpenGL).
pub(crate) static GPU_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[derive(Clone, Default)]
struct CaptureSubscriber {
    records: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    next_id: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

struct FieldVisitor(String);

impl tracing::field::Visit for FieldVisitor {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write as _;
        let _ = write!(self.0, " {}={value:?}", field.name());
    }
}

impl tracing::Subscriber for CaptureSubscriber {
    fn enabled(&self, _metadata: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut fields = FieldVisitor(String::new());
        attributes.record(&mut fields);
        self.records.lock().unwrap().push(format!(
            "span:{} {}",
            attributes.metadata().name(),
            fields.0
        ));
        tracing::span::Id::from_u64(
            self.next_id
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                .saturating_add(1),
        )
    }

    fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _span: &tracing::span::Id, _follows: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = FieldVisitor(String::new());
        event.record(&mut fields);
        self.records.lock().unwrap().push(format!(
            "event:{} {} {}",
            event.metadata().target(),
            event.metadata().name(),
            fields.0
        ));
    }

    fn enter(&self, _span: &tracing::span::Id) {}

    fn exit(&self, _span: &tracing::span::Id) {}
}

#[cfg(feature = "software")]
#[test]
fn g20_w3c_backdrops_cpu_and_gpu_readback() {
    let _lock = GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut gpu = Renderer::new(16, 16).expect("GPU readback");
    let mut cpu = CpuRenderer::new(16, 16).unwrap();
    for mode in [
        BlendMode::Multiply,
        BlendMode::Darken,
        BlendMode::Lighten,
        BlendMode::Normal,
        BlendMode::Screen,
    ] {
        for base in [0, 128, 255] {
            let mut scene = Scene::new();
            let fill = |color| SceneCommand::FillRect {
                rect: Rect::new(0., 0., 16., 16.),
                color,
                radius: [6., 6.],
            };
            scene.push(fill(Color::rgba(0, 0, 255, base)));
            scene.push(SceneCommand::PushBlend { mode });
            scene.push(fill(Color::rgba(255, 0, 0, 128)));
            scene.push(SceneCommand::PopBlend);
            let a = 128. / 255f32;
            let b = base as f32 / 255.;
            let out = a + b * (1. - a);
            let bright = matches!(mode, BlendMode::Screen | BlendMode::Lighten);
            let expected = [
                if bright || mode == BlendMode::Normal {
                    a
                } else {
                    a * (1. - b)
                },
                0.,
                if bright { b } else { b * (1. - a) },
                out * out,
            ]
            .map(|v| (255. * v / out).round() as u8);
            let reference = cpu.render(&scene, &mut OnePixel).unwrap();
            let actual = gpu.render(&scene, &mut OnePixel).unwrap();
            // Compare coverage on the antialiased arc before unpremultiplication.
            for x in 0..6 {
                let cpu = reference.pixel(x, 1).unwrap();
                let gpu = actual.pixel(x, 1).unwrap();
                assert!(
                    cpu[3].abs_diff(gpu[3]) <= 1,
                    "arc {mode:?} {x} {cpu:?} {gpu:?}"
                );
            }
            for image in [&reference, &actual] {
                let p = image.pixel(8, 8).unwrap();
                assert!(
                    p.into_iter().zip(expected).all(|(x, y)| x.abs_diff(y) <= 1),
                    "{mode:?} {base} {p:?} {expected:?}"
                );
                assert_eq!(image.pixel(0, 0).unwrap()[3], 0);
            }
        }
    }
}

struct OnePixel;

impl GlyphRasterizer for OnePixel {
    fn rasterize(
        &mut self,
        _glyph: &ShapedGlyph,
        _weight: FontWeight,
    ) -> Result<GlyphImage, TextError> {
        GlyphImage::new(1, 1, 0, 0, GlyphContent::Mask, vec![255])
    }
}

#[test]
fn upload_span_respects_shifted_suffixes() {
    assert_eq!(changed_span(&[1, 2, 3], &[1, 2]), 2..2);
    assert_eq!(changed_span(&[1, 2], &[1, 2, 3]), 2..3);
    assert_eq!(changed_span(&[1, 2, 3], &[1, 9, 2, 3]), 1..4);
    assert_eq!(changed_span(&[1, 2, 3], &[1, 9, 3]), 1..2);
    assert_eq!(changed_span(&[1, 2, 3], &[1, 2, 3]), 3..3);
    assert_eq!(changed_span(&[1, 2], &[7, 8]), 0..2);
}

#[test]
fn instance_growth_uploads_the_shifted_suffix() {
    let _gpu = GPU_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let mut renderer = Renderer::new(16, 16)
        .unwrap_or_else(|error| panic!("no GPU adapter is available for this test: {error}"));
    let red = Color::rgb(255, 0, 0);
    let green = Color::rgb(0, 255, 0);
    let blue = Color::rgb(0, 0, 255);
    let mut first = Scene::new();
    first.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 8.0, 16.0),
        color: red,
        radius: [0.0, 0.0],
    });
    first.push(SceneCommand::FillRect {
        rect: Rect::new(8.0, 0.0, 8.0, 16.0),
        color: blue,
        radius: [0.0, 0.0],
    });
    renderer.render(&first, &mut OnePixel).expect("first frame");

    let mut second = Scene::new();
    second.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 4.0, 16.0),
        color: red,
        radius: [0.0, 0.0],
    });
    second.push(SceneCommand::FillRect {
        rect: Rect::new(4.0, 0.0, 4.0, 16.0),
        color: green,
        radius: [0.0, 0.0],
    });
    second.push(SceneCommand::FillRect {
        rect: Rect::new(8.0, 0.0, 8.0, 16.0),
        color: blue,
        radius: [0.0, 0.0],
    });
    let image = renderer
        .render(&second, &mut OnePixel)
        .expect("second frame");
    assert_eq!(image.pixel(12, 8), Some([0, 0, 255, 255]));
}

#[test]
fn evicts_a_cold_shelf_to_fit_a_new_glyph() {
    let _gpu = GPU_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let mut renderer = Renderer::new(64, 64)
        .unwrap_or_else(|error| panic!("no GPU adapter is available for this test: {error}"));
    let mut fonts = CosmicTextEngine::new();
    let first = fonts
        .shape_line("A", &TextStyle::default())
        .expect("shape first glyph");
    let second = fonts
        .shape_line("B", &TextStyle::default())
        .expect("shape second glyph");
    let first_scene = scene_with_lines(&[(&first, Point::ZERO, Color::WHITE)]);
    let second_scene = scene_with_lines(&[(&second, Point::ZERO, Color::WHITE)]);
    let mut rasterizer = OnePixel;

    renderer
        .render(&first_scene, &mut rasterizer)
        .expect("cache one glyph");
    assert_eq!(renderer.gpu.atlas.entries.len(), 1);

    // Simulate a full atlas without allocating thousands of glyphs. The
    // next upload must overflow, discard the cache, and rebuild the frame.
    renderer.gpu.atlas.next_y = ATLAS_SIZE;
    for shelf in &mut renderer.gpu.atlas.shelves {
        shelf.x = ATLAS_SIZE;
    }
    let (_, stats) = renderer
        .render_with_stats(&second_scene, &mut rasterizer)
        .expect("retry after eviction");

    assert_eq!(stats.glyphs, 1);
    assert_eq!(stats.atlas_uploads, 1);
    assert_eq!(renderer.gpu.atlas.next_y, ATLAS_SIZE);
    assert_eq!(renderer.gpu.atlas.shelves.len(), 1);
    assert_eq!(renderer.gpu.atlas.entries.len(), 1);
}

fn glyph_key(line: &ShapedLine, weight: FontWeight) -> GlyphKey {
    let glyph = line.glyphs.first().expect("shaped glyph");
    GlyphKey {
        font: glyph.font,
        glyph_id: glyph.glyph_id,
        font_size_bits: glyph.font_size.to_bits(),
        weight,
        subpixel_phase: 0,
        fake_italic: glyph.fake_italic,
    }
}

#[test]
fn shelf_lru_keeps_current_frame_glyphs() {
    let _gpu = GPU_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let mut renderer = Renderer::new(64, 64)
        .unwrap_or_else(|error| panic!("no GPU adapter is available for this test: {error}"));
    let mut fonts = CosmicTextEngine::new();
    let a = fonts
        .shape_line("A", &TextStyle::default())
        .expect("shape A");
    let b = fonts
        .shape_line("B", &TextStyle::default())
        .expect("shape B");
    let c = fonts
        .shape_line("C", &TextStyle::default())
        .expect("shape C");
    let mut rasterizer = OnePixel;

    renderer
        .render(
            &scene_with_lines(&[(&a, Point::ZERO, Color::WHITE)]),
            &mut rasterizer,
        )
        .expect("cache A");
    // Force A and B into separate shelves, then fill the atlas so C must
    // evict one of them.
    for shelf in &mut renderer.gpu.atlas.shelves {
        shelf.x = ATLAS_SIZE;
    }
    renderer
        .render(
            &scene_with_lines(&[(&b, Point::ZERO, Color::WHITE)]),
            &mut rasterizer,
        )
        .expect("cache B");
    assert_eq!(renderer.gpu.atlas.shelves.len(), 2);
    for shelf in &mut renderer.gpu.atlas.shelves {
        shelf.x = ATLAS_SIZE;
    }
    renderer.gpu.atlas.next_y = ATLAS_SIZE;

    // A is looked up first, so it is current-frame; B is cold and must be
    // evicted before C is uploaded.
    let (_, stats) = renderer
        .render_with_stats(
            &scene_with_lines(&[
                (&a, Point::ZERO, Color::WHITE),
                (&c, Point::ZERO, Color::WHITE),
            ]),
            &mut rasterizer,
        )
        .expect("evict B and cache C");
    assert_eq!(stats.glyphs, 2);
    assert_eq!(stats.atlas_uploads, 1);
    assert_eq!(renderer.gpu.atlas.entries.len(), 2);
    assert!(
        renderer
            .gpu
            .atlas
            .entries
            .contains_key(&glyph_key(&a, TextStyle::default().weight))
    );
    assert!(
        !renderer
            .gpu
            .atlas
            .entries
            .contains_key(&glyph_key(&b, TextStyle::default().weight))
    );
    assert!(
        renderer
            .gpu
            .atlas
            .entries
            .contains_key(&glyph_key(&c, TextStyle::default().weight))
    );
}

#[test]
fn evicts_a_cold_glyph_from_a_warm_shelf() {
    let _gpu = GPU_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let mut renderer = Renderer::new(64, 64)
        .unwrap_or_else(|error| panic!("no GPU adapter is available for this test: {error}"));
    let mut fonts = CosmicTextEngine::new();
    let a = fonts
        .shape_line("A", &TextStyle::default())
        .expect("shape A");
    let b = fonts
        .shape_line("B", &TextStyle::default())
        .expect("shape B");
    let c = fonts
        .shape_line("C", &TextStyle::default())
        .expect("shape C");
    let d = fonts
        .shape_line("D", &TextStyle::default())
        .expect("shape D");
    let mut rasterizer = OnePixel;

    renderer
        .render(
            &scene_with_lines(&[(&a, Point::ZERO, Color::WHITE)]),
            &mut rasterizer,
        )
        .expect("cache A");
    renderer
        .render(
            &scene_with_lines(&[(&b, Point::ZERO, Color::WHITE)]),
            &mut rasterizer,
        )
        .expect("cache B in A's shelf");
    assert_eq!(renderer.gpu.atlas.shelves.len(), 1);
    assert_eq!(renderer.gpu.atlas.entries.len(), 2);

    // Fill the shelf and the vertical frontier. A is used by the next
    // frame, so whole-shelf eviction is forbidden; B must be evicted
    // individually and its padded cell reused.
    for shelf in &mut renderer.gpu.atlas.shelves {
        shelf.x = ATLAS_SIZE;
    }
    renderer.gpu.atlas.next_y = ATLAS_SIZE;
    let (_, stats) = renderer
        .render_with_stats(
            &scene_with_lines(&[
                (&a, Point::ZERO, Color::WHITE),
                (&c, Point::ZERO, Color::WHITE),
            ]),
            &mut rasterizer,
        )
        .expect("evict B and cache C");

    assert_eq!(stats.glyphs, 2);
    assert_eq!(stats.atlas_uploads, 1);
    assert_eq!(renderer.gpu.atlas.entries.len(), 2);
    assert_eq!(renderer.gpu.atlas.shelves.len(), 1);
    assert!(renderer.gpu.atlas.free_rects.rects.is_empty());
    assert!(
        renderer
            .gpu
            .atlas
            .entries
            .contains_key(&glyph_key(&a, TextStyle::default().weight))
    );
    assert!(
        !renderer
            .gpu
            .atlas
            .entries
            .contains_key(&glyph_key(&b, TextStyle::default().weight))
    );
    assert!(
        renderer
            .gpu
            .atlas
            .entries
            .contains_key(&glyph_key(&c, TextStyle::default().weight))
    );

    // C now occupies B's former hole. Nothing in the shelf is used by the
    // next frame, so the whole shelf must be evicted, removing both A and
    // the hole-allocated C without leaving stale UVs.
    for shelf in &mut renderer.gpu.atlas.shelves {
        shelf.x = ATLAS_SIZE;
    }
    renderer.gpu.atlas.next_y = ATLAS_SIZE;
    let (_, stats) = renderer
        .render_with_stats(
            &scene_with_lines(&[(&d, Point::ZERO, Color::WHITE)]),
            &mut rasterizer,
        )
        .expect("evict the whole cold shelf");

    assert_eq!(stats.glyphs, 1);
    assert_eq!(stats.atlas_uploads, 1);
    assert_eq!(renderer.gpu.atlas.entries.len(), 1);
    assert_eq!(renderer.gpu.atlas.shelves.len(), 1);
    assert!(renderer.gpu.atlas.free_rects.rects.is_empty());
    assert!(
        renderer
            .gpu
            .atlas
            .entries
            .contains_key(&glyph_key(&d, TextStyle::default().weight))
    );
    assert!(
        !renderer
            .gpu
            .atlas
            .entries
            .contains_key(&glyph_key(&a, TextStyle::default().weight))
    );
    assert!(
        !renderer
            .gpu
            .atlas
            .entries
            .contains_key(&glyph_key(&c, TextStyle::default().weight))
    );
}

#[test]
fn tracing_records_render_spans_and_shelf_eviction() {
    let _gpu = GPU_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let mut renderer = Renderer::new(64, 64)
        .unwrap_or_else(|error| panic!("no GPU adapter is available for this test: {error}"));
    let mut fonts = CosmicTextEngine::new();
    let first = fonts
        .shape_line("A", &TextStyle::default())
        .expect("shape first glyph");
    let second = fonts
        .shape_line("B", &TextStyle::default())
        .expect("shape second glyph");
    let third = fonts
        .shape_line("C", &TextStyle::default())
        .expect("shape third glyph");
    let mut rasterizer = OnePixel;

    renderer
        .render(
            &scene_with_lines(&[(&first, Point::ZERO, Color::WHITE)]),
            &mut rasterizer,
        )
        .expect("cache first glyph");
    for shelf in &mut renderer.gpu.atlas.shelves {
        shelf.x = ATLAS_SIZE;
    }
    renderer
        .render(
            &scene_with_lines(&[(&second, Point::ZERO, Color::WHITE)]),
            &mut rasterizer,
        )
        .expect("cache second glyph");
    for shelf in &mut renderer.gpu.atlas.shelves {
        shelf.x = ATLAS_SIZE;
    }
    renderer.gpu.atlas.next_y = ATLAS_SIZE;

    let capture = CaptureSubscriber::default();
    let third_scene = scene_with_lines(&[(&third, Point::ZERO, Color::WHITE)]);
    let stats = tracing::subscriber::with_default(capture.clone(), || {
        renderer.render_with_stats(&third_scene, &mut rasterizer)
    })
    .expect("render with tracing")
    .1;
    assert_eq!(stats.atlas_uploads, 1);

    let records = capture.records.lock().unwrap().join("\n");
    assert!(records.contains("span:meneau.render"), "{records}");
    assert!(records.contains("span:meneau.render.draw"), "{records}");
    assert!(
        records.contains("event:meneau::render prepared_frame"),
        "{records}"
    );
    assert!(
        records.contains("event:meneau::atlas evicted_cold_shelf"),
        "{records}"
    );
    assert!(records.contains("evicted cold shelf"), "{records}");
}

#[test]
fn free_bands_coalesce_and_take_the_best_fit() {
    let mut bands = FreeBands::default();
    bands.insert(AtlasBand { y: 10, height: 5 });
    bands.insert(AtlasBand { y: 15, height: 4 });
    bands.insert(AtlasBand { y: 18, height: 3 });
    bands.insert(AtlasBand { y: 30, height: 2 });
    bands.insert(AtlasBand { y: 0, height: 0 });
    assert_eq!(
        bands.bands,
        vec![
            AtlasBand { y: 10, height: 11 },
            AtlasBand { y: 30, height: 2 },
        ]
    );
    assert_eq!(bands.take(4), Some(10));
    assert_eq!(
        bands.bands,
        vec![
            AtlasBand { y: 14, height: 7 },
            AtlasBand { y: 30, height: 2 },
        ]
    );
    assert_eq!(bands.take(2), Some(30));
    assert_eq!(bands.bands, vec![AtlasBand { y: 14, height: 7 }]);
    assert_eq!(bands.take(8), None);
    assert_eq!(bands.take(7), Some(14));
    assert!(bands.bands.is_empty());
}

fn atlas_rect(x: u32, y: u32, width: u32, height: u32) -> AtlasRect {
    AtlasRect {
        x,
        y,
        width,
        height,
    }
}

#[test]
fn free_rects_take_the_best_fit_and_split_remainders() {
    let mut holes = FreeRects::default();
    holes.insert(atlas_rect(0, 0, 10, 10));
    holes.insert(atlas_rect(20, 0, 8, 8));
    holes.insert(atlas_rect(40, 0, 6, 6));
    holes.insert(atlas_rect(1, 1, 3, 3));
    assert_eq!(holes.rects.len(), 3);

    assert_eq!(holes.take(7, 7), Some(atlas_rect(20, 0, 7, 7)));
    assert_eq!(holes.take(7, 7), Some(atlas_rect(0, 0, 7, 7)));
    assert_eq!(holes.take(7, 7), None);
    assert_eq!(holes.take(6, 6), Some(atlas_rect(40, 0, 6, 6)));

    // The 10×10 hole was split into a 3×10 right strip and a 7×3 bottom
    // strip; neither fits another 7×7 request.
    assert_eq!(
        holes.rects,
        vec![atlas_rect(7, 0, 3, 10), atlas_rect(0, 7, 7, 3)]
    );

    let mut band_holes = FreeRects::default();
    band_holes.insert(atlas_rect(0, 20, 10, 10));
    band_holes.insert(atlas_rect(2, 22, 4, 4));
    assert_eq!(band_holes.rects.len(), 1);
    band_holes.remove_within_band(18, 4);
    assert!(band_holes.rects.is_empty());
}

#[test]
fn free_rects_coalesce_adjacent_holes_and_drop_slivers() {
    let mut holes = FreeRects::default();
    holes.insert(atlas_rect(0, 0, 4, 6));
    holes.insert(atlas_rect(4, 0, 6, 6));
    assert_eq!(holes.rects, vec![atlas_rect(0, 0, 10, 6)]);

    holes.insert(atlas_rect(0, 6, 10, 4));
    assert_eq!(holes.rects, vec![atlas_rect(0, 0, 10, 10)]);

    // Splitting a 5×5 hole for a 4×4 request leaves two 1-pixel strips;
    // both are unusable once padded and must not accumulate.
    holes.rects.clear();
    holes.insert(atlas_rect(40, 0, 5, 5));
    assert_eq!(holes.take(4, 4), Some(atlas_rect(40, 0, 4, 4)));
    assert!(holes.rects.is_empty());
}

#[test]
fn free_rects_merge_split_pieces_back_into_a_full_hole() {
    let mut holes = FreeRects::default();
    holes.insert(atlas_rect(0, 0, 10, 10));
    assert_eq!(holes.take(4, 4), Some(atlas_rect(0, 0, 4, 4)));
    assert_eq!(
        holes.rects,
        vec![atlas_rect(4, 0, 6, 10), atlas_rect(0, 4, 4, 6)]
    );

    // Refill the missing corner; the three pieces must coalesce back into
    // one 10×10 hole instead of remaining fragmented.
    holes.insert(atlas_rect(0, 0, 4, 4));
    assert_eq!(holes.rects, vec![atlas_rect(0, 0, 10, 10)]);
}

#[test]
fn free_rects_never_merge_across_different_shelf_bands() {
    let mut holes = FreeRects::default();
    holes.insert_in_band(atlas_rect(0, 0, 10, 20), (0, 20));
    holes.insert_in_band(atlas_rect(0, 20, 10, 20), (20, 40));
    assert_eq!(holes.rects.len(), 2);
    // A tall glyph that only fits across both shelves must not be placed
    // into a cross-shelf hole.
    assert_eq!(holes.take(10, 35), None);
    // Evicting shelf 0 removes only shelf 0's hole, leaving shelf 1 intact.
    holes.remove_within_band(0, 20);
    assert_eq!(holes.rects, vec![atlas_rect(0, 20, 10, 20)]);
}

#[test]
fn constructing_a_renderer_past_the_device_limit_is_rejected() {
    let _gpu = GPU_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let renderer = Renderer::new(16, 16)
        .unwrap_or_else(|error| panic!("no GPU adapter is available for this test: {error}"));
    let limit = renderer.gpu.device().limits().max_texture_dimension_2d;
    let device = renderer.gpu.device().clone();
    let queue = renderer.gpu.queue().clone();
    let error = match Renderer::new_with_device(device, queue, limit + 1, 16) {
        Ok(_) => panic!("target width past device limit must be rejected"),
        Err(error) => error,
    };
    assert!(matches!(
        error,
        RenderError::UnsupportedSize {
            requested,
            limit: reported
        } if requested == limit + 1 && reported == limit
    ));
}

#[test]
fn the_image_index_holds_the_slot_of_every_image() {
    let mut index = ImageIndex::new();
    index.insert(11, 0);
    index.insert(22, 1);
    index.insert(11, 2);

    assert_eq!(index.candidates(11), &[0, 2]);
    assert_eq!(index.candidates(22), &[1]);
    assert!(index.candidates(33).is_empty());
}

#[test]
fn the_image_index_follows_a_removed_slot() {
    // Removing a slot moves the last texture into it, so the index has
    // to move the entry of that texture as well.
    let mut index = ImageIndex::new();
    index.insert(11, 0);
    index.insert(22, 1);
    index.insert(33, 2);

    index.remove(11, 0);
    index.remove(33, 2);
    index.insert(33, 0);

    assert!(index.candidates(11).is_empty());
    assert_eq!(index.candidates(22), &[1]);
    assert_eq!(index.candidates(33), &[0]);
}

#[test]
fn the_image_fingerprint_separates_different_images() {
    let red = ImageData::from_rgba8(2, 2, [255, 0, 0, 255].repeat(4)).unwrap();
    let blue = ImageData::from_rgba8(2, 2, [0, 0, 255, 255].repeat(4)).unwrap();
    let copy = ImageData::from_rgba8(2, 2, [255, 0, 0, 255].repeat(4)).unwrap();

    assert_eq!(image_fingerprint(&red), image_fingerprint(&copy));
    assert_ne!(image_fingerprint(&red), image_fingerprint(&blue));
}

/// A rectangle with a non-finite edge never reaches the GPU.
///
/// A NaN edge does not make the rectangle empty and does not survive an
/// intersection either, so only an explicit finite check keeps it out of
/// the instance buffer. A rectangle that reaches the shader would turn
/// into a non-finite clip coordinate, which no rasterizer can interpret.
#[test]
fn a_non_finite_rect_produces_no_instance() {
    let _gpu = GPU_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let mut renderer = Renderer::new(16, 16)
        .unwrap_or_else(|error| panic!("no GPU adapter is available for this test: {error}"));
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(f32::NAN, 0.0, 8.0, 8.0),
        color: Color::rgb(255, 0, 0),
        radius: [0.0, 0.0],
    });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, f32::INFINITY, 8.0),
        color: Color::rgb(255, 0, 0),
        radius: [0.0, 0.0],
    });
    scene.push(SceneCommand::StrokeRect {
        rect: Rect::new(0.0, f32::NAN, 8.0, 8.0),
        color: Color::rgb(255, 0, 0),
        radius: [0.0, 0.0],
        width: 1.0,
    });
    scene.push(SceneCommand::ShadowRect {
        rect: Rect::new(0.0, 0.0, 8.0, f32::NAN),
        color: Color::rgba(0, 0, 0, 128),
        radius: [0.0, 0.0],
        offset: Point::new(0.0, 0.0),
        blur: 2.0,
        spread: 0.0,
    });
    let mut rasterizer = OnePixel;
    let (_, stats) = renderer
        .render_with_stats(&scene, &mut rasterizer)
        .expect("frame");

    assert_eq!(stats.rects, 0, "{stats:?}");
    assert_eq!(stats.draw_calls, 0, "{stats:?}");
    assert!(renderer.gpu.rect_instances.is_empty());
    assert!(renderer.gpu.shadow_instances.is_empty());
    assert!(renderer.gpu.draw_ops.is_empty());
}

/// A rejected bitmap does not take a cell of the atlas with it.
///
/// The bitmap is checked before a cell is reserved, so a rejected upload
/// leaves the layout of the atlas exactly as it was.
#[test]
fn a_failed_upload_leaves_the_atlas_layout_unchanged() {
    let _gpu = GPU_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let renderer = Renderer::new(16, 16)
        .unwrap_or_else(|error| panic!("no GPU adapter is available for this test: {error}"));
    let mut atlas = GlyphAtlas::new(renderer.gpu.device()).expect("atlas");
    // A full atlas cannot take the glyph.
    atlas.next_y = ATLAS_SIZE;
    let image = GlyphImage::new(4, 4, 0, 0, GlyphContent::Mask, vec![255; 16])
        .expect("a well formed glyph image");

    let error = atlas
        .upload(renderer.gpu.queue(), &image)
        .expect_err("the atlas is full");
    assert!(matches!(error, RenderError::AtlasFull), "{error:?}");
    assert_eq!(atlas.next_y, ATLAS_SIZE);
    assert!(atlas.shelves.is_empty());
    assert!(atlas.entries.is_empty());
    assert_eq!(atlas.evictions, 0);
}

/// A device that cannot hold the atlas is refused at construction.
///
/// The atlas texture is created with the renderer, so a device whose
/// `max_texture_dimension_2d` is smaller than [`ATLAS_SIZE`] would fail as
/// a wgpu validation error. The renderer has to report the limit instead,
/// because the caller can only react to an error it is given.
#[test]
fn a_device_too_small_for_the_atlas_is_rejected() {
    let _gpu = GPU_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    // A device that reports a smaller limit than the atlas needs, built
    // from an adapter that supports more: requesting lower limits than
    // the adapter supports is what any constrained caller may do.
    const SMALL_LIMIT: u32 = 1024;
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
        ..Default::default()
    }))
    .unwrap_or_else(|error| panic!("no GPU adapter is available for this test: {error}"));
    let limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("meneau small limit device"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits {
            max_texture_dimension_2d: SMALL_LIMIT,
            ..limits
        },
        ..Default::default()
    }))
    .unwrap_or_else(|error| panic!("failed to create the limited device: {error}"));
    assert_eq!(
        device.limits().max_texture_dimension_2d,
        SMALL_LIMIT,
        "the device did not report the requested limit"
    );

    let error = match Renderer::new_with_device(device, queue, 16, 16) {
        Ok(_) => panic!("a device with a {SMALL_LIMIT}px limit cannot hold the atlas"),
        Err(error) => error,
    };
    assert!(
        matches!(
            error,
            RenderError::UnsupportedSize {
                requested: ATLAS_SIZE,
                limit: SMALL_LIMIT
            }
        ),
        "{error:?}"
    );
}

/// A target larger than the device's largest texture is refused up front.
///
/// The multisampled attachment and the opacity layers take the size of the
/// target, so allocating them for a size the device cannot hold would fail
/// in wgpu validation instead of reporting the limit. A refused resize
/// also has to leave the previous target in place, so the caller can keep
/// drawing the frame it was drawing.
#[test]
fn a_target_past_the_device_limit_is_rejected() {
    let _gpu = GPU_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let mut renderer = Renderer::new(16, 16)
        .unwrap_or_else(|error| panic!("no GPU adapter is available for this test: {error}"));
    let limit = renderer.gpu.device().limits().max_texture_dimension_2d;

    let error = renderer
        .resize(limit + 1, 16)
        .expect_err("a target past the device limit cannot be allocated");
    assert!(
        matches!(
            error,
            RenderError::UnsupportedSize {
                requested,
                limit: reported
            } if requested == limit + 1 && reported == limit
        ),
        "{error:?}"
    );

    // The rejected resize does not disturb the target the renderer already
    // owns.
    let image = renderer
        .render(&Scene::new(), &mut OnePixel)
        .expect("the renderer still draws its old target");
    assert_eq!((image.width(), image.height()), (16, 16));
}

/// The evicted cold glyph does not depend on the order of the map.
///
/// Two glyphs share a frame, so only the key can break the tie. The
/// smaller key is evicted, whichever order the map hands them out in.
#[test]
fn the_evicted_cold_glyph_is_the_same_every_time() {
    let _gpu = GPU_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let renderer = Renderer::new(16, 16)
        .unwrap_or_else(|error| panic!("no GPU adapter is available for this test: {error}"));
    let mut fonts = CosmicTextEngine::new();
    let first = fonts
        .shape_line("A", &TextStyle::default())
        .expect("shape the first glyph");
    let second = fonts
        .shape_line("B", &TextStyle::default())
        .expect("shape the second glyph");
    let weight = TextStyle::default().weight;
    let first_key = glyph_key(&first, weight);
    let second_key = glyph_key(&second, weight);
    let (smaller, larger) = if first_key < second_key {
        (first_key, second_key)
    } else {
        (second_key, first_key)
    };

    let mut atlas = GlyphAtlas::new(renderer.gpu.device()).expect("atlas");
    for (index, key) in [smaller, larger].into_iter().enumerate() {
        let allocation = AtlasRect {
            x: index as u32 * 8,
            y: 0,
            width: 8,
            height: 8,
        };
        atlas.entries.insert(
            key,
            AtlasEntry {
                uv: [0.0; 4],
                width: 4,
                height: 4,
                left: 0,
                top: 0,
                is_color: false,
                allocation: Some(allocation),
                last_used_frame: 1,
            },
        );
    }

    assert!(atlas.evict_oldest_cold_glyph());
    assert!(!atlas.entries.contains_key(&smaller));
    assert!(atlas.entries.contains_key(&larger));
    assert_eq!(atlas.evictions, 1);
}

/// A frame that is rebuilt counts one frame per attempt.
///
/// The failed attempt and the rebuilt frame each begin a frame, and the
/// reset of the atlas does not begin a third one.
#[test]
fn a_rebuilt_frame_counts_one_frame_per_attempt() {
    let _gpu = GPU_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let mut renderer = Renderer::new(64, 64)
        .unwrap_or_else(|error| panic!("no GPU adapter is available for this test: {error}"));
    let mut fonts = CosmicTextEngine::new();
    let first = fonts
        .shape_line("A", &TextStyle::default())
        .expect("shape the first glyph");
    let second = fonts
        .shape_line("B", &TextStyle::default())
        .expect("shape the second glyph");
    let mut rasterizer = OnePixel;
    renderer
        .render(
            &scene_with_lines(&[(&first, Point::ZERO, Color::WHITE)]),
            &mut rasterizer,
        )
        .expect("cache one glyph");

    // Simulate a full atlas without allocating thousands of glyphs. The
    // next upload must overflow, discard the cache, and rebuild the frame.
    renderer.gpu.atlas.next_y = ATLAS_SIZE;
    for shelf in &mut renderer.gpu.atlas.shelves {
        shelf.x = ATLAS_SIZE;
    }
    let before = renderer.gpu.atlas.frame_sequence;
    // The cached glyph is used by this frame, so no shelf and no glyph
    // can be evicted and the frame has to be rebuilt from a fresh atlas.
    renderer
        .render_with_stats(
            &scene_with_lines(&[
                (&first, Point::ZERO, Color::WHITE),
                (&second, Point::ZERO, Color::WHITE),
            ]),
            &mut rasterizer,
        )
        .expect("rebuild the frame");

    assert_eq!(renderer.gpu.atlas.frame_sequence, before + 2);
}

#[test]
fn opacity_frame_merges_contiguous_primitives_and_msaa_resolve() {
    let _gpu = GPU_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let mut renderer = Renderer::new_with_samples(64, 64, 4)
        .or_else(|_| Renderer::new(64, 64))
        .unwrap_or_else(|error| panic!("no GPU adapter is available for this test: {error}"));
    let mut rasterizer = OnePixel;

    let mut flat = Scene::new();
    flat.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 32.0, 32.0),
        color: Color::rgb(20, 40, 80),
        radius: [4.0, 4.0],
    });
    renderer
        .render(&flat, &mut rasterizer)
        .expect("flat MSAA frame");
    assert_eq!(
        renderer.gpu.last_render_passes, 1,
        "non-opacity frame should fuse MSAA resolve into 1 render pass"
    );

    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 64.0, 64.0),
        color: Color::rgb(10, 10, 10),
        radius: [0.0, 0.0],
    });
    scene.push(SceneCommand::ShadowRect {
        rect: Rect::new(8.0, 8.0, 24.0, 24.0),
        color: Color::rgba(0, 0, 0, 128),
        radius: [4.0, 4.0],
        offset: Point::new(0.0, 2.0),
        blur: 4.0,
        spread: 0.0,
    });
    scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(10.0, 10.0, 20.0, 20.0),
        color: Color::rgb(200, 50, 50),
        radius: [4.0, 4.0],
    });
    scene.push(SceneCommand::ShadowRect {
        rect: Rect::new(12.0, 12.0, 16.0, 16.0),
        color: Color::rgba(0, 0, 0, 100),
        radius: [2.0, 2.0],
        offset: Point::new(0.0, 1.0),
        blur: 2.0,
        spread: 0.0,
    });
    scene.push(SceneCommand::PopOpacity);
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(40.0, 40.0, 16.0, 16.0),
        color: Color::rgb(50, 200, 50),
        radius: [2.0, 2.0],
    });

    renderer
        .render(&scene, &mut rasterizer)
        .expect("opacity frame");
    // Pass 1: main clear + bg rect + shadow
    // Pass 2: opacity layer clear + rect + shadow + on-chip resolve
    // Pass 3: main composite + trailing rect + on-chip resolve
    assert_eq!(
        renderer.gpu.last_render_passes, 3,
        "opacity frame should merge contiguous ops and MSAA resolves into 3 passes"
    );
}

#[test]
fn identical_image_draws_coalesce_and_reuse_instance_cache() {
    let _gpu = GPU_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let mut renderer = Renderer::new(64, 64)
        .unwrap_or_else(|error| panic!("no GPU adapter is available for this test: {error}"));
    let mut rasterizer = OnePixel;
    let image = ImageData::from_rgba8(2, 2, [255, 128, 0, 255].repeat(4)).expect("image");

    let mut scene = Scene::new();
    for index in 0..4 {
        let x = (index * 12) as f32;
        scene.push_image(
            Rect::new(x, 4.0, 10.0, 10.0),
            [0.0, 0.0],
            image.clone(),
            meneau_core::ImageFit::Fill,
        );
    }

    let (_, first) = renderer
        .render_with_stats(&scene, &mut rasterizer)
        .expect("first image frame");
    assert_eq!(first.rects, 4);
    assert_eq!(
        first.draw_calls, 1,
        "consecutive identical-image draws should coalesce into 1 instanced draw call"
    );

    let (_, second) = renderer
        .render_with_stats(&scene, &mut rasterizer)
        .expect("second identical image frame");
    assert_eq!(
        second.instance_upload_bytes, 0,
        "unchanged image instances should reuse the persistent cache without re-uploading"
    );
}

struct ColorEmojiPixel;

impl GlyphRasterizer for ColorEmojiPixel {
    fn rasterize(
        &mut self,
        _glyph: &ShapedGlyph,
        _weight: FontWeight,
    ) -> Result<GlyphImage, TextError> {
        Ok(GlyphImage::new(
            2,
            2,
            0,
            2,
            GlyphContent::Color,
            [255, 200, 0, 255].repeat(4),
        )
        .expect("valid color glyph"))
    }
}

struct GiantGlyphRasterizer(u32);

impl GlyphRasterizer for GiantGlyphRasterizer {
    fn rasterize(
        &mut self,
        _glyph: &ShapedGlyph,
        _weight: FontWeight,
    ) -> Result<GlyphImage, TextError> {
        let size = self.0;
        Ok(GlyphImage::new(
            size,
            size,
            0,
            size as i32,
            GlyphContent::Mask,
            vec![255; (size * size) as usize],
        )
        .expect("valid giant glyph"))
    }
}

#[test]
fn glyph_atlas_grows_on_single_frame_overflow_and_dedups_color_emoji_phases() {
    let _gpu = GPU_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let mut renderer = Renderer::new(64, 64)
        .unwrap_or_else(|error| panic!("no GPU adapter is available for this test: {error}"));
    let mut fonts = CosmicTextEngine::new();
    // 1. Color glyphs placed at all 4 subpixel phases share 1 phase-0 atlas entry.
    let emoji = fonts
        .shape_line("A", &TextStyle::default())
        .expect("shape emoji stand-in");
    let mut color_rasterizer = ColorEmojiPixel;
    let emoji_scene = scene_with_lines(&[
        (&emoji, Point::new(0.0, 0.0), Color::WHITE),
        (&emoji, Point::new(0.25, 0.0), Color::WHITE),
        (&emoji, Point::new(0.50, 0.0), Color::WHITE),
        (&emoji, Point::new(0.75, 0.0), Color::WHITE),
    ]);
    let (_, stats) = renderer
        .render_with_stats(&emoji_scene, &mut color_rasterizer)
        .expect("render color glyph at 4 phases");
    assert_eq!(stats.atlas_uploads, 1);
    assert_eq!(stats.glyph_cache_hits, 3);
    assert_eq!(renderer.gpu.atlas.entries.len(), 1);

    // 2. Five fresh 1020x1020 glyphs exceed 2048x2048 in a single frame
    //    (at most 4 fit in 2048x2048), so the atlas must grow to 4096x4096.
    if renderer.gpu.atlas.max_size >= 4096 {
        let glyphs: Vec<ShapedLine> = ["B", "C", "D", "E", "F"]
            .into_iter()
            .map(|ch| fonts.shape_line(ch, &TextStyle::default()).expect("shape"))
            .collect();
        let line_refs: Vec<(&ShapedLine, Point, Color)> = glyphs
            .iter()
            .map(|line| (line, Point::ZERO, Color::WHITE))
            .collect();
        let giant_scene = scene_with_lines(&line_refs);
        let mut giant = GiantGlyphRasterizer(1020);
        let (_, grown_stats) = renderer
            .render_with_stats(&giant_scene, &mut giant)
            .expect("grow atlas to 4096x4096");
        assert_eq!(renderer.gpu.atlas.size, 4096);
        assert_eq!(grown_stats.atlas_capacity_pixels, 4096 * 4096);
        assert_eq!(grown_stats.glyphs, 5);
    }
}
