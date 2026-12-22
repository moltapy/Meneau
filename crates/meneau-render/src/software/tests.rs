//! Unit tests for the CPU software renderer.

use std::sync::Arc;

use super::geometry::box_coverage;
use super::*;
use crate::{rotate_rect_about, subpixel_origin};
use meneau_core::{Color, ImageData, ImageFit, Point, QuarterTurn, Rect, Scene, SceneTextRun};
use meneau_text::{
    CosmicTextEngine, GlyphContent, GlyphImage, GlyphRasterizer, LineLayout, ShapedGlyph,
    ShapedLine, TextEngine, TextStyle,
};

fn push_shaped_line(
    scene: &mut Scene,
    line: &ShapedLine,
    origin: Point,
    color: Color,
    rotation: QuarterTurn,
    pivot: Option<Point>,
) {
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
    run.rotation = rotation;
    run.pivot = pivot;
    scene.push_text(run);
}

pub(crate) struct MaskRasterizer;

impl GlyphRasterizer for MaskRasterizer {
    fn rasterize(
        &mut self,
        _glyph: &ShapedGlyph,
        _weight: FontWeight,
    ) -> Result<GlyphImage, meneau_text::TextError> {
        GlyphImage::new(2, 2, 0, 0, GlyphContent::Mask, vec![255; 4])
    }
}

struct CheckerMaskRasterizer;

impl GlyphRasterizer for CheckerMaskRasterizer {
    fn rasterize(
        &mut self,
        _glyph: &ShapedGlyph,
        _weight: FontWeight,
    ) -> Result<GlyphImage, meneau_text::TextError> {
        GlyphImage::new(2, 2, 0, 0, GlyphContent::Mask, vec![255, 0, 0, 255])
    }
}

fn fixed_text_line() -> ShapedLine {
    let mut fonts = CosmicTextEngine::new();
    let mut line = fonts.shape_line("A", &TextStyle::default()).unwrap();
    let font = line.glyphs[0].font;
    line.style.font_size = 2.0;
    line.width = 2.0;
    line.ascent = 0.0;
    line.descent = 2.0;
    line.line_height = 2.0;
    line.glyphs = vec![ShapedGlyph {
        font,
        glyph_id: 0,
        font_size: 2.0,
        start: 0,
        end: 1,
        x: 0.0,
        y: 0.0,
        width: 2.0,
        rtl: false,
        level: 0,
        fake_italic: false,
    }];
    line
}

fn fill(scene: &mut Scene, rect: Rect, color: Color, radius: [f32; 2]) {
    scene.push(SceneCommand::FillRect {
        rect,
        color,
        radius,
    });
}

fn stroke(scene: &mut Scene, rect: Rect, color: Color, radius: [f32; 2], width: f32) {
    scene.push(SceneCommand::StrokeRect {
        rect,
        color,
        radius,
        width,
    });
}

#[test]
fn fills_only_the_half_open_clip() {
    let mut scene = Scene::new();
    scene.push_clip(Rect::new(1.0, 1.0, 1.0, 1.0));
    fill(
        &mut scene,
        Rect::new(0.0, 0.0, 4.0, 4.0),
        Color::rgb(255, 0, 0),
        [0.0, 0.0],
    );
    let mut renderer = CpuRenderer::new(4, 4).unwrap();
    let mut rasterizer = MaskRasterizer;
    let image = renderer.render(&scene, &mut rasterizer).unwrap();
    assert_eq!(image.pixel(0, 0), Some([0, 0, 0, 0]));
    assert_eq!(image.pixel(1, 1), Some([255, 0, 0, 255]));
    assert_eq!(image.pixel(2, 1), Some([0, 0, 0, 0]));
}

#[test]
fn quarter_turned_layout_paints_the_rotated_bounds() {
    let mut scene = Scene::new();
    fill(
        &mut scene,
        Rect::new(2.0, 2.0, 4.0, 8.0),
        Color::rgb(255, 0, 0),
        [0.0, 0.0],
    );

    let mut renderer = CpuRenderer::new(12, 12).unwrap();
    let mut rasterizer = MaskRasterizer;
    let image = renderer.render(&scene, &mut rasterizer).unwrap();

    assert_eq!(image.pixel(4, 6), Some([255, 0, 0, 255]));
    assert_eq!(image.pixel(1, 6), Some([0, 0, 0, 0]));
    assert_eq!(image.pixel(6, 6), Some([0, 0, 0, 0]));
    assert_eq!(image.pixel(4, 1), Some([0, 0, 0, 0]));
    assert_eq!(image.pixel(4, 10), Some([0, 0, 0, 0]));
}

#[test]
fn unbalanced_opacity_groups_are_rejected() {
    let mut scene = Scene::new();
    scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
    let mut renderer = CpuRenderer::new(4, 4).unwrap();
    let mut rasterizer = MaskRasterizer;
    assert!(matches!(
        renderer.render(&scene, &mut rasterizer),
        Err(RenderError::UnbalancedOpacity)
    ));
}

#[test]
fn the_target_and_group_buffers_are_reused_across_frames() {
    let mut scene = Scene::new();
    fill(
        &mut scene,
        Rect::new(0.0, 0.0, 8.0, 8.0),
        Color::WHITE,
        [0.0; 2],
    );
    scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
    fill(
        &mut scene,
        Rect::new(2.0, 2.0, 4.0, 4.0),
        Color::BLACK,
        [0.0; 2],
    );
    scene.push(SceneCommand::PopOpacity);

    let mut renderer = CpuRenderer::new(8, 8).unwrap();
    let mut rasterizer = MaskRasterizer;
    renderer.render(&scene, &mut rasterizer).unwrap();
    // The target, the scratch buffer and the group buffer are allocated
    // once, and the renderer reuses them afterwards.
    assert_eq!(renderer.pixel_buffer_allocations(), 3);

    for _ in 0..8 {
        let image = renderer.render(&scene, &mut rasterizer).unwrap();
        assert_eq!(renderer.pixel_buffer_allocations(), 3);
        // The reused buffers still hold the right contents.
        assert_eq!(image.pixel(4, 4), Some([128, 128, 128, 255]));
        assert_eq!(image.pixel(0, 0), Some([255, 255, 255, 255]));
    }
}

#[test]
fn an_unbalanced_scene_leaves_the_previous_image_intact() {
    let mut scene = Scene::new();
    fill(
        &mut scene,
        Rect::new(0.0, 0.0, 4.0, 4.0),
        Color::WHITE,
        [0.0; 2],
    );
    let mut renderer = CpuRenderer::new(4, 4).unwrap();
    let mut rasterizer = MaskRasterizer;
    renderer.render(&scene, &mut rasterizer).unwrap();
    let before = renderer.image();

    let mut broken = Scene::new();
    broken.push(SceneCommand::PushOpacity { alpha: 0.5 });
    assert!(matches!(
        renderer.render(&broken, &mut rasterizer),
        Err(RenderError::UnbalancedOpacity)
    ));
    assert_eq!(renderer.image(), before);
}

#[test]
fn rounded_corners_have_partial_coverage() {
    let mut scene = Scene::new();
    fill(
        &mut scene,
        Rect::new(0.0, 0.0, 4.0, 4.0),
        Color::WHITE,
        [2.0, 2.0],
    );
    let mut renderer = CpuRenderer::new(4, 4).unwrap();
    let image = renderer.render(&scene, &mut MaskRasterizer).unwrap();
    let corner = image.pixel(0, 0).unwrap()[3];
    let center = image.pixel(2, 2).unwrap()[3];
    assert!(corner > 0 && corner < center);
    assert_eq!(center, 255);
}

#[test]
fn stroke_paints_only_the_inside_ring() {
    let mut scene = Scene::new();
    stroke(
        &mut scene,
        Rect::new(0.0, 0.0, 20.0, 20.0),
        Color::WHITE,
        [0.0, 0.0],
        4.0,
    );
    let mut renderer = CpuRenderer::new(20, 20).unwrap();
    let image = renderer.render(&scene, &mut MaskRasterizer).unwrap();

    assert_eq!(image.pixel(0, 10), Some([255, 255, 255, 255]));
    assert_eq!(image.pixel(19, 10), Some([255, 255, 255, 255]));
    assert_eq!(image.pixel(3, 10), Some([255, 255, 255, 255]));
    assert_eq!(image.pixel(4, 10), Some([0, 0, 0, 0]));
    assert_eq!(image.pixel(10, 10), Some([0, 0, 0, 0]));
}

#[test]
fn rounded_stroke_follows_the_corner_radius() {
    let mut scene = Scene::new();
    stroke(
        &mut scene,
        Rect::new(0.0, 0.0, 20.0, 20.0),
        Color::WHITE,
        [10.0, 10.0],
        2.0,
    );
    let mut renderer = CpuRenderer::new(20, 20).unwrap();
    let image = renderer.render(&scene, &mut MaskRasterizer).unwrap();

    // Pixel (1, 10) sits squarely inside the 2px ring; pixel (0, 10)
    // straddles the tangent arc slightly (top-left vertex lies outside
    // the circle) and receives smooth analytical antialiasing.
    assert_eq!(image.pixel(1, 10), Some([255, 255, 255, 255]));
    assert_eq!(image.pixel(10, 1), Some([255, 255, 255, 255]));
    let edge_left = image.pixel(0, 10).unwrap();
    let edge_top = image.pixel(10, 0).unwrap();
    assert!(edge_left[3] >= 245 && edge_left[0] == 255);
    assert!(edge_top[3] >= 245 && edge_top[0] == 255);
    assert_eq!(image.pixel(0, 0), Some([0, 0, 0, 0]));
    assert_eq!(image.pixel(10, 10), Some([0, 0, 0, 0]));
}

#[test]
fn analytical_box_coverage_smooths_diagonals_while_keeping_straight_edges_crisp() {
    // Horizontal/vertical straight edges stay 100% razor sharp at integer bounds.
    assert_eq!(box_coverage(-0.5, Point::new(1.0, 0.0)), 1.0);
    assert_eq!(box_coverage(0.5, Point::new(1.0, 0.0)), 0.0);
    assert!((box_coverage(0.0, Point::new(1.0, 0.0)) - 0.5).abs() < 1e-5);

    // 45-degree curved edges span the full sqrt(2)/2 pixel diagonal instead
    // of cutting off abruptly at +/-0.5.
    let diag = Point::new(
        std::f32::consts::FRAC_1_SQRT_2,
        std::f32::consts::FRAC_1_SQRT_2,
    );
    let at_half_out = box_coverage(0.5, diag);
    assert!(
        at_half_out > 0.03 && at_half_out < 0.06,
        "expected smooth diagonal tail at d=+0.5, got {at_half_out}"
    );
    let at_quarter = box_coverage(0.25, diag);
    assert!(
        at_quarter > 0.18 && at_quarter < 0.25,
        "expected linear-quadratic diagonal coverage at d=+0.25, got {at_quarter}"
    );
}

#[test]
fn elliptical_strokes_transpose_with_swapped_radii() {
    let render = |radius| {
        let mut scene = Scene::new();
        stroke(
            &mut scene,
            Rect::new(0.0, 0.0, 20.0, 20.0),
            Color::WHITE,
            radius,
            2.0,
        );
        let mut renderer = CpuRenderer::new(20, 20).unwrap();
        renderer.render(&scene, &mut MaskRasterizer).unwrap()
    };
    let wide = render([10.0, 2.0]);
    let tall = render([2.0, 10.0]);

    for y in 0..20 {
        for x in 0..20 {
            let a = wide.pixel(x, y).unwrap()[3];
            let b = tall.pixel(y, x).unwrap()[3];
            assert!(
                a.abs_diff(b) <= 1,
                "wide({x}, {y}) = {a}, tall({y}, {x}) = {b}"
            );
        }
    }
}

#[test]
fn elliptical_corners_follow_each_axis_independently() {
    let render = |radius| {
        let mut scene = Scene::new();
        fill(
            &mut scene,
            Rect::new(0.0, 0.0, 20.0, 20.0),
            Color::WHITE,
            radius,
        );
        let mut renderer = CpuRenderer::new(20, 20).unwrap();
        renderer.render(&scene, &mut MaskRasterizer).unwrap()
    };
    let wide = render([10.0, 2.0]);
    let tall = render([2.0, 10.0]);

    assert_eq!(wide.pixel(0, 0).unwrap()[3], 0);
    for y in 0..20 {
        for x in 0..20 {
            let a = wide.pixel(x, y).unwrap()[3];
            let b = tall.pixel(y, x).unwrap()[3];
            assert!(
                a.abs_diff(b) <= 1,
                "wide({x}, {y}) = {a}, tall({y}, {x}) = {b}"
            );
        }
    }
}

#[test]
fn opacity_groups_do_not_double_blend_overlaps() {
    let mut scene = Scene::new();
    fill(
        &mut scene,
        Rect::new(0.0, 0.0, 4.0, 4.0),
        Color::BLACK,
        [0.0, 0.0],
    );
    scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
    fill(
        &mut scene,
        Rect::new(0.0, 0.0, 3.0, 4.0),
        Color::rgb(255, 0, 0),
        [0.0, 0.0],
    );
    fill(
        &mut scene,
        Rect::new(1.0, 0.0, 3.0, 4.0),
        Color::rgb(255, 0, 0),
        [0.0, 0.0],
    );
    scene.push(SceneCommand::PopOpacity);
    let mut renderer = CpuRenderer::new(4, 4).unwrap();
    let image = renderer.render(&scene, &mut MaskRasterizer).unwrap();
    assert_eq!(image.pixel(1, 1), image.pixel(3, 1));
    assert_eq!(image.pixel(1, 1).unwrap()[0], 128);
}

#[test]
fn balanced_opacity_group_is_composited() {
    let mut scene = Scene::new();
    fill(
        &mut scene,
        Rect::new(0.0, 0.0, 4.0, 4.0),
        Color::BLACK,
        [0.0, 0.0],
    );
    scene.push(SceneCommand::PushOpacity { alpha: 0.25 });
    fill(
        &mut scene,
        Rect::new(0.0, 0.0, 4.0, 4.0),
        Color::WHITE,
        [0.0, 0.0],
    );
    scene.push(SceneCommand::PopOpacity);
    let mut renderer = CpuRenderer::new(4, 4).unwrap();
    let image = renderer.render(&scene, &mut MaskRasterizer).unwrap();
    let value = image.pixel(0, 0).unwrap()[0];
    assert!((63..=64).contains(&value), "value = {value}");
}

#[test]
fn the_glyph_cache_stays_within_its_capacity() {
    let mut fonts = CosmicTextEngine::new();
    let line = fonts.shape_line("abcdefgh", &TextStyle::default()).unwrap();
    let mut scene = Scene::new();
    push_shaped_line(
        &mut scene,
        &line,
        Point::ZERO,
        Color::WHITE,
        QuarterTurn::None,
        None,
    );
    let mut renderer = CpuRenderer::new(64, 64)
        .unwrap()
        .with_glyph_cache_capacity(2);
    renderer.render(&scene, &mut fonts).unwrap();
    assert!(
        renderer.cached_glyph_count() > 0,
        "the glyphs of the line were cached"
    );
    assert!(
        renderer.cached_glyph_count() <= 2,
        "the cache grew past its capacity: {}",
        renderer.cached_glyph_count()
    );
}

#[test]
fn masks_and_color_glyphs_blend_into_the_target() {
    let mut fonts = CosmicTextEngine::new();
    let line = fonts.shape_line("A", &TextStyle::default()).unwrap();
    let glyph = &line.glyphs[0];
    let baseline = line.ascent.round();
    let (base_x, _) = subpixel_origin(glyph.x);
    let x = base_x.round() as i64;
    let y = (baseline + glyph.y).round() as i64;
    let mut mask_scene = Scene::new();
    push_shaped_line(
        &mut mask_scene,
        &line,
        Point::ZERO,
        Color::WHITE,
        QuarterTurn::None,
        None,
    );
    let mut renderer = CpuRenderer::new(32, 32).unwrap();
    let image = renderer.render(&mask_scene, &mut MaskRasterizer).unwrap();
    assert_eq!(image.pixel(x as u32, y as u32), Some([255, 255, 255, 255]));

    struct ColorRasterizer;
    impl GlyphRasterizer for ColorRasterizer {
        fn rasterize(
            &mut self,
            _glyph: &ShapedGlyph,
            _weight: FontWeight,
        ) -> Result<GlyphImage, meneau_text::TextError> {
            GlyphImage::new(1, 1, 0, 0, GlyphContent::Color, vec![128, 0, 0, 128])
        }
    }
    let mut color_scene = Scene::new();
    push_shaped_line(
        &mut color_scene,
        &line,
        Point::ZERO,
        Color::BLACK,
        QuarterTurn::None,
        None,
    );
    let mut renderer = CpuRenderer::new(32, 32).unwrap();
    let image = renderer.render(&color_scene, &mut ColorRasterizer).unwrap();
    let pixel = image.pixel(x as u32, y as u32).unwrap();
    assert_eq!(pixel[0], 128);
    assert_eq!(pixel[3], 128);
}

#[test]
fn translucent_color_glyphs_blend_as_straight_sources() {
    // A color glyph carries straight RGBA and its own alpha is the
    // coverage. Over an opaque background the composite must be the
    // glyph times alpha plus the background times one minus alpha.
    // Treating the straight color as premultiplied would raise the red
    // channel to about 191.
    let mut fonts = CosmicTextEngine::new();
    let line = fonts.shape_line("A", &TextStyle::default()).unwrap();
    let glyph = &line.glyphs[0];
    let baseline = line.ascent.round();
    let (base_x, _) = subpixel_origin(glyph.x);
    let x = base_x.round() as i64;
    let y = (baseline + glyph.y).round() as i64;

    struct ColorRasterizer;
    impl GlyphRasterizer for ColorRasterizer {
        fn rasterize(
            &mut self,
            _glyph: &ShapedGlyph,
            _weight: FontWeight,
        ) -> Result<GlyphImage, meneau_text::TextError> {
            GlyphImage::new(1, 1, 0, 0, GlyphContent::Color, vec![64, 0, 0, 128])
        }
    }

    let mut scene = Scene::new();
    fill(
        &mut scene,
        Rect::new(0.0, 0.0, 32.0, 32.0),
        Color::WHITE,
        [0.0, 0.0],
    );
    push_shaped_line(
        &mut scene,
        &line,
        Point::ZERO,
        Color::BLACK,
        QuarterTurn::None,
        None,
    );
    let mut renderer = CpuRenderer::new(32, 32).unwrap();
    let image = renderer.render(&scene, &mut ColorRasterizer).unwrap();

    let pixel = image.pixel(x as u32, y as u32).unwrap();
    assert!(pixel[0].abs_diff(159) <= 2, "red = {pixel:?}");
    assert!(pixel[1].abs_diff(127) <= 2, "green = {pixel:?}");
    assert!(pixel[2].abs_diff(127) <= 2, "blue = {pixel:?}");
}

#[test]
fn the_target_image_uses_straight_alpha() {
    // The CPU target is premultiplied, but the public image is straight.
    let mut scene = Scene::new();
    fill(
        &mut scene,
        Rect::new(0.0, 0.0, 4.0, 4.0),
        Color::rgba(200, 100, 50, 128),
        [0.0, 0.0],
    );
    let mut renderer = CpuRenderer::new(4, 4).unwrap();
    let image = renderer.render(&scene, &mut MaskRasterizer).unwrap();
    let pixel = image.pixel(1, 1).unwrap();
    assert_eq!(pixel[3], 128, "alpha = {pixel:?}");
    assert!(pixel[0].abs_diff(200) <= 2, "red = {pixel:?}");
    assert!(pixel[1].abs_diff(100) <= 2, "green = {pixel:?}");
    assert!(pixel[2].abs_diff(50) <= 2, "blue = {pixel:?}");
}

#[test]
fn quarter_turned_text_rotates_glyph_coverage_about_its_pivot() {
    let line = fixed_text_line();
    let pivot = Point::new(4.0, 4.0);
    let cases = [
        (QuarterTurn::Clockwise90, [(7, 0), (6, 1)], [(6, 0), (7, 1)]),
        (
            QuarterTurn::Clockwise180,
            [(7, 7), (6, 6)],
            [(6, 7), (7, 6)],
        ),
        (
            QuarterTurn::Clockwise270,
            [(0, 7), (1, 6)],
            [(1, 7), (0, 6)],
        ),
    ];
    let mut renderer = CpuRenderer::new(12, 12).unwrap();
    for (rotation, filled, empty) in cases {
        let mut scene = Scene::new();
        push_shaped_line(
            &mut scene,
            &line,
            Point::ZERO,
            Color::WHITE,
            rotation,
            Some(pivot),
        );
        let image = renderer.render(&scene, &mut CheckerMaskRasterizer).unwrap();
        for (x, y) in filled {
            assert_eq!(
                image.pixel(x, y),
                Some([255, 255, 255, 255]),
                "{rotation:?} should fill ({x}, {y})"
            );
        }
        for (x, y) in empty {
            assert_eq!(
                image.pixel(x, y),
                Some([0, 0, 0, 0]),
                "{rotation:?} should leave ({x}, {y}) clear"
            );
        }
    }
}

#[test]
fn rotated_text_bounds_are_the_exact_rotated_aabb() {
    let padded = Rect::new(8.0, 18.0, 14.0, 6.0);
    assert_eq!(
        rotate_rect_about(padded, QuarterTurn::Clockwise90, Point::new(10.0, 20.0)),
        Rect::new(6.0, 18.0, 6.0, 14.0)
    );
}

#[test]
fn shadow_is_offset_and_does_not_darken_the_source_box() {
    let mut scene = Scene::new();
    scene.push(SceneCommand::ShadowRect {
        rect: Rect::new(0.0, 0.0, 8.0, 8.0),
        color: Color::WHITE,
        radius: [0.0, 0.0],
        offset: Point::new(2.0, 0.0),
        blur: 0.0,
        spread: 0.0,
    });
    let mut renderer = CpuRenderer::new(16, 8).unwrap();
    let image = renderer.render(&scene, &mut MaskRasterizer).unwrap();

    assert_eq!(image.pixel(0, 4), Some([0, 0, 0, 0]));
    assert_eq!(image.pixel(1, 4), Some([0, 0, 0, 0]));
    assert_eq!(image.pixel(2, 4), Some([255, 255, 255, 255]));
    assert_eq!(image.pixel(9, 4), Some([255, 255, 255, 255]));
    assert_eq!(image.pixel(10, 4), Some([0, 0, 0, 0]));
}

#[test]
fn shadow_blur_fades_beyond_the_shape() {
    let mut scene = Scene::new();
    scene.push(SceneCommand::ShadowRect {
        rect: Rect::new(4.0, 4.0, 8.0, 8.0),
        color: Color::WHITE,
        radius: [2.0, 2.0],
        offset: Point::ZERO,
        blur: 4.0,
        spread: 0.0,
    });
    let mut renderer = CpuRenderer::new(16, 16).unwrap();
    let image = renderer.render(&scene, &mut MaskRasterizer).unwrap();

    let center = image.pixel(8, 8).unwrap()[3];
    let near = image.pixel(3, 8).unwrap()[3];
    let edge = image.pixel(0, 8).unwrap()[3];
    assert!(center > 200, "center alpha {center}");
    assert!(near > 0 && near < center, "near alpha {near}");
    assert!(edge < near, "edge alpha {edge}, near {near}");
}

#[test]
fn shadow_respects_the_scene_clip() {
    let mut scene = Scene::new();
    scene.push_clip(Rect::new(4.0, 0.0, 4.0, 8.0));
    scene.push(SceneCommand::ShadowRect {
        rect: Rect::new(0.0, 0.0, 8.0, 8.0),
        color: Color::WHITE,
        radius: [0.0, 0.0],
        offset: Point::ZERO,
        blur: 0.0,
        spread: 0.0,
    });
    scene.pop_clip();
    let mut renderer = CpuRenderer::new(8, 8).unwrap();
    let image = renderer.render(&scene, &mut MaskRasterizer).unwrap();

    assert_eq!(image.pixel(3, 4), Some([0, 0, 0, 0]));
    assert_eq!(image.pixel(4, 4), Some([255, 255, 255, 255]));
    assert_eq!(image.pixel(7, 4), Some([255, 255, 255, 255]));
}

#[test]
fn stroke_rect_honors_active_blend_mode() {
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 12.0, 12.0),
        color: Color::rgb(200, 100, 50),
        radius: [0.0, 0.0],
    });
    scene.push(SceneCommand::PushBlend {
        mode: BlendMode::Multiply,
    });
    scene.push(SceneCommand::StrokeRect {
        rect: Rect::new(0.0, 0.0, 12.0, 12.0),
        color: Color::rgb(255, 0, 255),
        radius: [0.0, 0.0],
        width: 3.0,
    });
    scene.push(SceneCommand::PopBlend);
    let mut renderer = CpuRenderer::new(12, 12).unwrap();
    let image = renderer.render(&scene, &mut MaskRasterizer).unwrap();
    // Border pixel: multiply (200, 100, 50) * (255, 0, 255) = (200, 0, 50).
    let border = image.pixel(1, 1).unwrap();
    assert_eq!(border, [200, 0, 50, 255]);
    // Interior pixel remains untouched.
    assert_eq!(image.pixel(6, 6), Some([200, 100, 50, 255]));
}

#[test]
fn glyph_cache_evicts_least_recently_used_entry() {
    let mut fonts = CosmicTextEngine::new();
    let font = fonts.shape_line("a", &TextStyle::default()).unwrap().glyphs[0].font;
    let mut cache = GlyphCache::new(2);
    let key = |id: u16| CpuGlyphKey {
        font,
        glyph_id: id,
        font_size_bits: 16.0f32.to_bits(),
        weight: FontWeight::NORMAL,
        phase: 0,
        fake_italic: false,
    };
    let mut count = 0usize;
    let mut make = |id: u16| -> usize {
        cache
            .get_or_insert_with(key(id), || {
                count += 1;
                Ok(GlyphImage::new(1, 1, 0, 0, GlyphContent::Mask, vec![255]).unwrap())
            })
            .unwrap();
        count
    };
    assert_eq!(make(1), 1);
    assert_eq!(make(2), 2);
    // Touch 1 so 2 becomes least recently used.
    assert_eq!(make(1), 2);
    // Inserting 3 must evict 2, not 1.
    assert_eq!(make(3), 3);
    assert_eq!(make(1), 3, "hot glyph 1 must stay cached");
    assert_eq!(make(2), 4, "cold glyph 2 must have been evicted");
}

#[test]
fn premultiplied_image_filtering_avoids_dark_fringe_at_transparent_edge() {
    // 2x1 texture: opaque white on the left, transparent black on the right.
    let tex = ImageData::from_rgba8(2, 1, vec![255, 255, 255, 255, 0, 0, 0, 0]).unwrap();
    let mut scene = Scene::new();
    fill(
        &mut scene,
        Rect::new(0.0, 0.0, 4.0, 1.0),
        Color::WHITE,
        [0.0, 0.0],
    );
    scene.push_image(
        Rect::new(0.0, 0.0, 4.0, 1.0),
        [0.0, 0.0],
        tex,
        ImageFit::Fill,
    );
    let mut renderer = CpuRenderer::new(4, 1).unwrap();
    let image = renderer.render(&scene, &mut MaskRasterizer).unwrap();
    for x in 0..4 {
        assert_eq!(
            image.pixel(x, 0),
            Some([255, 255, 255, 255]),
            "pixel {x} should stay pure white without a dark transparent fringe"
        );
    }
}

#[test]
fn rejects_overflowing_or_unallocatable_target_sizes() {
    assert!(matches!(
        CpuRenderer::new(0, 8),
        Err(RenderError::InvalidSize)
    ));
    assert!(matches!(
        CpuRenderer::new(u32::MAX, u32::MAX),
        Err(RenderError::InvalidSize)
    ));
    assert!(matches!(
        CpuRenderer::new(1 << 20, 1 << 20),
        Err(RenderError::InvalidSize)
    ));
    // Verify small-budget rejection without asking the OS for a multi-gigabyte
    // reservation (16 bytes per RGBA32F pixel => 64x64 fits in 65536 bytes,
    // 65x64 exceeds it).
    assert!(CpuRenderer::new_with_max_bytes(64, 64, 64 * 64 * 16).is_ok());
    assert!(matches!(
        CpuRenderer::new_with_max_bytes(65, 64, 64 * 64 * 16),
        Err(RenderError::InvalidSize)
    ));
}
