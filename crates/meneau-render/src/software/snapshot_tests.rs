//! Deterministic `insta` snapshot tests and shared reference scenes for GPU golden parity.

use std::sync::Arc;

use meneau_core::{Color, Edges, Rect, Scene, SceneCommand};
use meneau_text::TextEngine;
use meneau_theme::Theme;

use super::*;

fn ppm(image: &Image) -> Vec<u8> {
    let mut output = format!("P6\n{} {}\n255\n", image.width(), image.height()).into_bytes();
    for pixel in image.pixels().as_chunks::<4>().0 {
        output.extend_from_slice(&pixel[..3]);
    }
    output
}

/// The scene behind the `cpu_frame` golden: a background, a rounded
/// fill, and a clipped translucent fill inside an opacity group.
pub(crate) fn cpu_frame_scene() -> Scene {
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 12.0, 12.0),
        color: Color::rgb(20, 24, 32),
        radius: [0.0, 0.0],
    });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(1.0, 1.0, 6.0, 6.0),
        color: Color::rgb(220, 80, 60),
        radius: [2.0, 2.0],
    });
    scene.push_clip(Rect::new(8.0, 2.0, 3.0, 8.0));
    scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(8.0, 2.0, 3.0, 8.0),
        color: Color::rgb(80, 200, 120),
        radius: [0.0, 0.0],
    });
    scene.push(SceneCommand::PopOpacity);
    scene
}

#[test]
fn cpu_frame_snapshot_is_stable() {
    let scene = cpu_frame_scene();
    let mut renderer = CpuRenderer::new(12, 12).unwrap();
    let mut rasterizer = super::tests::MaskRasterizer;
    let image = renderer.render(&scene, &mut rasterizer).unwrap();
    insta::with_settings!({ snapshot_path => "../snapshots" }, { insta::assert_binary_snapshot!("cpu_frame.ppm", ppm(&image)); });
}

/// The scene behind the `elliptical_frame` golden: a background, two
/// fills with elliptical corners, and a stroke with elliptical corners.
///
/// Every corner radius differs per axis, so the scene exercises the
/// elliptical corner branch of both backends. The radii stay below half
/// of the matching side, so the backends clamp them the same way.
pub(crate) fn elliptical_frame_scene() -> Scene {
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 24.0, 16.0),
        color: Color::rgb(18, 22, 30),
        radius: [0.0, 0.0],
    });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(1.0, 1.0, 10.0, 6.0),
        color: Color::rgb(220, 90, 70),
        radius: [4.0, 1.5],
    });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(13.0, 1.0, 10.0, 13.0),
        color: Color::rgb(70, 150, 220),
        radius: [1.5, 5.0],
    });
    scene.push(SceneCommand::StrokeRect {
        rect: Rect::new(2.0, 9.0, 9.0, 6.0),
        color: Color::rgb(240, 240, 240),
        radius: [3.0, 1.0],
        width: 1.0,
    });
    scene
}

#[test]
fn elliptical_frame_snapshot_is_stable() {
    let scene = elliptical_frame_scene();
    let mut renderer = CpuRenderer::new(24, 16).unwrap();
    let mut rasterizer = super::tests::MaskRasterizer;
    let image = renderer.render(&scene, &mut rasterizer).unwrap();
    insta::with_settings!({ snapshot_path => "../snapshots" }, { insta::assert_binary_snapshot!("elliptical_frame.ppm", ppm(&image)); });
}

/// The scene behind the `dpi_*` goldens, with its pixel size.
pub(crate) fn themed_frame_scene(scale: f32, theme: &Theme) -> (Scene, u32, u32) {
    let s = scale;
    let width = (120.0 * s).round() as u32;
    let height = (72.0 * s).round() as u32;
    let mut scene = Scene::new();
    let mut fill = |x: f32, y: f32, w: f32, h: f32, color: Color| {
        scene.push(SceneCommand::FillRect {
            rect: Rect::new(x, y, w, h),
            color,
            radius: [0.0, 0.0],
        });
    };

    // Root background
    fill(0.0, 0.0, width as f32, height as f32, theme.background);
    let inner_x = 4.0 * s;
    let inner_y = 4.0 * s;
    let inner_w = width as f32 - 8.0 * s;
    let inner_h = height as f32 - 8.0 * s;

    // Header row
    let hdr_h = 12.0 * s;
    fill(inner_x, inner_y, inner_w, hdr_h, theme.header);
    let mut hx = inner_x;
    for (bw, bh, color) in [
        (18.0 * s, 6.0 * s, theme.accent),
        (24.0 * s, 6.0 * s, theme.selected),
        (10.0 * s, 6.0 * s, theme.success),
    ] {
        fill(hx, inner_y, bw, bh, color);
        hx += bw + 2.0 * s;
    }
    fill(hx, inner_y, inner_x + inner_w - hx, 2.0 * s, theme.border);

    // Middle row
    let mid_y = inner_y + hdr_h + 3.0 * s;
    let ftr_h = 6.0 * s;
    let mid_h = inner_h - hdr_h - ftr_h - 6.0 * s;

    // Left panel column
    let lw = 32.0 * s;
    fill(inner_x, mid_y, lw, mid_h, theme.panel);
    let mut ly = mid_y + 2.0 * s;
    for (bw, bh, color) in [
        (28.0 * s, 4.0 * s, theme.selected),
        (24.0 * s, 4.0 * s, theme.panel_hover),
        (26.0 * s, 4.0 * s, theme.hover),
        (20.0 * s, 4.0 * s, theme.panel_hover),
    ] {
        fill(inner_x + 2.0 * s, ly, bw, bh, color);
        ly += bh + 2.0 * s;
    }

    // Center active panel column
    let rw = 24.0 * s;
    let cx = inner_x + lw + 3.0 * s;
    let cw = inner_w - lw - rw - 6.0 * s;
    fill(cx, mid_y, cw, mid_h, theme.panel_active);
    let mut cy = mid_y + 3.0 * s;
    let c_in_w = cw - 6.0 * s;
    for (frac, color) in [
        (0.9, theme.code_text),
        (0.65, theme.code_text),
        (0.8, theme.muted),
        (0.45, theme.success),
        (0.7, theme.code_text),
    ] {
        fill(cx + 3.0 * s, cy, c_in_w * frac, 3.0 * s, color);
        cy += 3.0 * s + 2.0 * s;
    }

    // Right panel column
    let rx = cx + cw + 3.0 * s;
    fill(rx, mid_y, rw, mid_h, theme.panel);
    let mut ry = mid_y + 2.0 * s;
    for (bw, bh, color) in [
        (20.0 * s, 4.0 * s, theme.accent),
        (18.0 * s, 3.0 * s, theme.warning),
        (20.0 * s, 3.0 * s, theme.error),
        (16.0 * s, 3.0 * s, theme.success),
    ] {
        fill(rx + 2.0 * s, ry, bw, bh, color);
        ry += bh + 2.0 * s;
    }

    // Footer row
    let fy = mid_y + mid_h + 3.0 * s;
    fill(inner_x, fy, inner_w, ftr_h, theme.footer);
    fill(inner_x, fy, 40.0 * s, 1.0 * s, theme.border);

    (scene, width, height)
}

fn themed_frame(scale: f32, theme: &Theme) -> Image {
    let (scene, width, height) = themed_frame_scene(scale, theme);
    let mut renderer = CpuRenderer::new(width, height).unwrap();
    renderer
        .render(&scene, &mut super::tests::MaskRasterizer)
        .unwrap()
}

#[test]
fn dpi_theme_matrix_is_stable() {
    let mut backgrounds = Vec::new();
    for (scale_label, scale) in [("100", 1.0), ("125", 1.25), ("150", 1.5), ("200", 2.0)] {
        for (mode_label, theme) in [("dark", Theme::dark()), ("light", Theme::light())] {
            let image = themed_frame(scale, &theme);
            let width = (120.0 * scale).round() as u32;
            let height = (72.0 * scale).round() as u32;
            assert_eq!((image.width(), image.height()), (width, height));
            let background = theme.background;
            assert_eq!(
                image.pixel(0, 0),
                Some([background.r, background.g, background.b, background.a])
            );
            let padding = (4.0 * scale).round() as u32;
            let header_height = (12.0 * scale).round() as u32;
            let header = theme.header;
            assert_eq!(
                image.pixel(width / 2, padding + header_height - 2),
                Some([header.r, header.g, header.b, header.a])
            );
            backgrounds.push(image.pixel(0, 0));
            let name = format!("dpi_{scale_label}_{mode_label}.ppm");
            insta::with_settings!({ snapshot_path => "../snapshots" }, { insta::assert_binary_snapshot!(name.as_str(), ppm(&image)); });
        }
    }
    for dark in backgrounds.iter().step_by(2) {
        for light in backgrounds.iter().skip(1).step_by(2) {
            assert_ne!(dark, light);
        }
    }
}

/// A rasterizer whose output does not depend on the installed fonts.
///
/// Every run shapes to the same six glyphs and every glyph rasterizes to a
/// solid block, so a golden frame that contains text is reproducible on a
/// machine without the font the frame was captured with. Only the glyph
/// font id comes from the font database, and it is used as a cache key: it
/// never reaches a pixel.
pub(crate) struct FixedSceneRasterizer {
    font: FontId,
}

impl FixedSceneRasterizer {
    pub(crate) fn new() -> Self {
        let mut fonts = meneau_text::CosmicTextEngine::new();
        let line = fonts
            .shape_line("A", &meneau_text::TextStyle::default())
            .expect("a font for the fixed rasterizer");
        Self {
            font: line.glyphs[0].font,
        }
    }

    /// The line every run shapes to.
    fn line(&self, style: &meneau_text::TextStyle) -> meneau_text::ShapedLine {
        let font_size = style.font_size.max(1.0);
        let advance = (font_size * 0.5).round().max(2.0);
        meneau_text::ShapedLine {
            style: style.clone(),
            width: advance * 6.0,
            ascent: (font_size * 0.8).round(),
            descent: (font_size * 0.2).round(),
            line_height: style.line_height.max(font_size),
            rtl: false,
            glyphs: (0..6)
                .map(|index| meneau_text::ShapedGlyph {
                    font: self.font,
                    glyph_id: index as u16,
                    font_size,
                    start: index,
                    end: index + 1,
                    x: index as f32 * advance,
                    y: 0.0,
                    width: advance,
                    rtl: false,
                    level: 0,
                    fake_italic: false,
                })
                .collect(),
        }
    }
}

impl meneau_text::GlyphRasterizer for FixedSceneRasterizer {
    fn rasterize(
        &mut self,
        _glyph: &meneau_text::ShapedGlyph,
        _weight: meneau_text::FontWeight,
    ) -> Result<meneau_text::GlyphImage, meneau_text::TextError> {
        meneau_text::GlyphImage::new(4, 4, 0, 0, meneau_text::GlyphContent::Mask, vec![255; 16])
    }

    fn shape_scene_line(
        &mut self,
        _text: &str,
        style: &meneau_text::TextStyle,
    ) -> Result<Option<Arc<meneau_text::ShapedLine>>, meneau_text::TextError> {
        Ok(Some(Arc::new(self.line(style))))
    }
}

/// The scene behind the `primitives_frame` golden.
///
/// It carries the primitives that arrived with per-corner radii, per-edge
/// borders, rounded clips, and in-scene text: one fill with two rounded
/// corners, one border on two sides, a plain clip enclosing a rounded one,
/// a rounded clip on a smaller rounded child, and a run with a coloured
/// span. A regression in any of them moves a pixel away from the golden.
///
/// The nested clips are deliberately wider than the shape they clip. The
/// plain clip has to be intersected with the rounded one instead of
/// replacing it, so the blue square keeps the eight-pixel arcs of its
/// parent; a backend that let the inner clip win would paint a square of
/// the inner clip's size, and the golden would see it.
pub(crate) fn primitives_frame_scene() -> Scene {
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 96.0, 64.0),
        color: Color::rgb(24, 28, 36),
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::FillCornersRect {
        rect: Rect::new(4.0, 4.0, 18.0, 18.0),
        color: Color::rgb(220, 80, 60),
        radii: Corners::new(8.0, 0.0, 8.0, 0.0),
    });
    scene.push(SceneCommand::StrokeEdgesRect {
        rect: Rect::new(26.0, 4.0, 18.0, 18.0),
        color: Color::rgb(240, 240, 240),
        widths: Edges::new(3.0, 0.0, 0.0, 3.0),
        radii: Corners::all(6.0),
    });
    scene.push_rounded_clip(Rect::new(48.0, 2.0, 22.0, 22.0), Corners::all(8.0));
    scene.push_clip(Rect::new(44.0, 0.0, 32.0, 28.0));
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(40.0, 0.0, 38.0, 30.0),
        color: Color::rgb(70, 150, 220),
        radius: [0.0; 2],
    });
    scene.pop_clip();
    scene.pop_clip();
    scene.push_rounded_clip(Rect::new(74.0, 2.0, 20.0, 20.0), Corners::all(6.0));
    scene.push_rounded_clip(Rect::new(77.0, 5.0, 14.0, 14.0), Corners::all(5.0));
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(74.0, 2.0, 20.0, 20.0),
        color: Color::rgb(90, 200, 120),
        radius: [0.0; 2],
    });
    scene.pop_clip();
    scene.pop_clip();
    let mut run = meneau_core::SceneTextRun::new(
        Rect::new(4.0, 34.0, 88.0, 18.0),
        "golden",
        Color::rgb(235, 235, 235),
    );
    run.font_size = 14.0;
    run.line_height = 18.0;
    run.spans = vec![meneau_core::TextStyleSpan {
        range: 2..4,
        color: Some(Color::rgb(250, 180, 60)),
        weight: None,
        italic: None,
        underline: None,
        strikethrough: None,
        background: None,
    }];
    scene.push_text(run);
    scene
}

#[test]
fn primitives_frame_snapshot_is_stable() {
    let scene = primitives_frame_scene();
    let mut renderer = CpuRenderer::new(96, 64).unwrap();
    let mut rasterizer = FixedSceneRasterizer::new();
    let image = renderer.render(&scene, &mut rasterizer).unwrap();
    insta::with_settings!({ snapshot_path => "../snapshots" }, { insta::assert_binary_snapshot!("primitives_frame.ppm", ppm(&image)); });
}

/// A run whose text carries a newline paints one paragraph per line and
/// keeps span byte offsets relative to the whole run.
///
/// The fixed rasterizer shapes six glyphs whose `start` bytes are `0..6`
/// whatever the text is, so a span over bytes `6..8` can only be reached by
/// the second paragraph: its glyphs start at the paragraph offset, while the
/// first paragraph's glyphs never reach byte 6. A backend that dropped the
/// offset would paint the second paragraph white, and one that joined the
/// paragraphs would leave the gap between the two lines painted.
#[test]
fn scene_text_stacks_paragraphs_and_offsets_spans() {
    let mut scene = Scene::new();
    let mut run = meneau_core::SceneTextRun::new(
        Rect::new(0.0, 0.0, 40.0, 40.0),
        "a\nb",
        Color::rgb(255, 255, 255),
    );
    run.font_size = 10.0;
    run.line_height = 14.0;
    run.spans = vec![meneau_core::TextStyleSpan {
        range: 6..8,
        color: Some(Color::rgb(255, 0, 0)),
        weight: None,
        italic: None,
        underline: None,
        strikethrough: None,
        background: None,
    }];
    scene.push_text(run);
    let mut renderer = CpuRenderer::new(40, 40).unwrap();
    let mut rasterizer = FixedSceneRasterizer::new();
    let image = renderer.render(&scene, &mut rasterizer).unwrap();

    let first = image.pixel(21, 9).unwrap();
    let between = image.pixel(21, 16).unwrap();
    let second = image.pixel(21, 23).unwrap();
    assert_eq!(
        first,
        [255, 255, 255, 255],
        "the first paragraph takes the run color"
    );
    assert_eq!(
        between,
        [0, 0, 0, 0],
        "the gap between the paragraphs stays empty"
    );
    assert_eq!(
        second,
        [255, 0, 0, 255],
        "the second paragraph takes the span color"
    );
}

#[test]
fn scene_text_paints_span_background_behind_glyphs() {
    let mut scene = Scene::new();
    let mut run = meneau_core::SceneTextRun::new(
        Rect::new(0.0, 0.0, 48.0, 20.0),
        "abcdef",
        Color::rgb(255, 255, 255),
    );
    run.font_size = 10.0;
    run.line_height = 16.0;
    run.spans = vec![meneau_core::TextStyleSpan {
        range: 2..4,
        color: Some(Color::rgb(255, 255, 255)),
        weight: None,
        italic: None,
        underline: None,
        strikethrough: None,
        background: Some(Color::rgb(40, 180, 90)),
    }];
    scene.push_text(run);
    let mut renderer = CpuRenderer::new(48, 20).unwrap();
    let mut rasterizer = FixedSceneRasterizer::new();
    let image = renderer.render(&scene, &mut rasterizer).unwrap();

    // Background green must appear inside the span's vertical band (above the glyph ink)
    // and stay transparent outside the span.
    let mut green_pixels = 0usize;
    for y in 2..18 {
        for x in 10..26 {
            if let Some([r, g, b, a]) = image.pixel(x, y)
                && a > 200
                && g > 140
                && r < 80
                && b < 120
            {
                green_pixels += 1;
            }
        }
    }
    assert!(
        green_pixels > 0,
        "span background must paint visible highlight pixels behind the span glyphs"
    );
    assert_eq!(
        image.pixel(1, 3).unwrap(),
        [0, 0, 0, 0],
        "unhighlighted span prefix must stay transparent"
    );
}

#[test]
fn thin_strip_preserves_parent_arc() {
    let mut renderer = CpuRenderer::new(64, 64).unwrap();
    let mut rasterizer = super::tests::MaskRasterizer;
    let mut scene = Scene::new();
    let rect = Rect::new(0., 0., 64., 64.);
    scene.push_rounded_clip(rect, Corners::all(20.));
    scene.push_clip(Rect::new(4., 4., 56., 3.));
    scene.push(SceneCommand::FillRect {
        rect,
        color: Color::rgb(255, 255, 255),
        radius: [0.; 2],
    });
    scene.pop_clip();
    scene.pop_clip();
    let image = renderer.render(&scene, &mut rasterizer).unwrap();
    assert_eq!(image.pixel(5, 4).unwrap(), [0; 4]);
    assert_eq!(image.pixel(32, 4).unwrap(), [255; 4]);
    assert_eq!(image.pixel(32, 7).unwrap(), [0; 4]);
}

#[test]
fn nested_clip_coverage_matches_each_original_shape() {
    use super::geometry::clip_coverage;
    let mut seed = 0x5eed_1234_u32;
    let mut next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / 16_777_216.
    };
    let base = Rect::new(0., 0., 64., 64.);
    for _ in 0..120 {
        let mut stack = ClipStack::new(base, 4);
        let mut layers = Vec::new();
        for rect in [
            base,
            Rect::new(
                next() * 20.,
                next() * 20.,
                1. + next() * 56.,
                1. + next() * 56.,
            ),
            Rect::new(4., 4., 56., 1. + next() * 8.),
        ] {
            let shape = ClipShape {
                rect,
                radii: Corners::new(next() * 32., next() * 32., next() * 32., next() * 32.),
            };
            stack.push(shape);
            let mut single = ClipStack::new(base, 1);
            single.push(shape);
            layers.push(single);
        }
        for y in 0..16 {
            for x in 0..64 {
                let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
                let expected = layers
                    .iter()
                    .map(|s| clip_coverage(s.effective(), x, y))
                    .fold(1., f32::min);
                assert_eq!(clip_coverage(stack.effective(), x, y), expected);
            }
        }
    }
}
