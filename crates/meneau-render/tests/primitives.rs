//! End-to-end GPU verification for core rendering primitives:
//! - Rounded-corner clipping (`PushRoundedClip`)
//! - Per-corner radii (`Corners` / `FillCornersRect`)
//! - Per-side borders (`Edges` / `StrokeEdgesRect`)
//! - First-class in-scene text (`SceneCommand::Text`) inside opacity groups and z-order.

#![cfg(feature = "gpu")]

use meneau_core::{Color, Corners, Edges, Rect, Scene, SceneCommand, SceneTextRun};
use meneau_render::Renderer;
use meneau_text::CosmicTextEngine;

#[test]
fn rounded_clip_clips_child_background_at_corners() {
    let mut scene = Scene::new();
    scene.push_rounded_clip(Rect::new(0.0, 0.0, 64.0, 64.0), Corners::all(20.0));
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 64.0, 64.0),
        color: Color::WHITE,
        radius: [0.0; 2],
    });
    scene.pop_clip();

    let mut renderer = Renderer::new(64, 64).expect("GPU adapter");
    let mut fonts = CosmicTextEngine::new();
    let image = renderer.render(&scene, &mut fonts).expect("frame");

    // Corner pixel is clipped away by the 20px rounded clip.
    assert_eq!(image.pixel(1, 1), Some([0, 0, 0, 0]));
    // Center pixel is fully painted white.
    assert_eq!(image.pixel(32, 32), Some([255, 255, 255, 255]));
}

#[test]
fn per_corner_radii_round_only_selected_corners() {
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillCornersRect {
        rect: Rect::new(0.0, 0.0, 64.0, 64.0),
        color: Color::rgb(240, 80, 60),
        radii: Corners::new(20.0, 0.0, 20.0, 0.0),
    });

    let mut renderer = Renderer::new(64, 64).expect("GPU adapter");
    let mut fonts = CosmicTextEngine::new();
    let image = renderer.render(&scene, &mut fonts).expect("frame");

    // Top-left and bottom-right are rounded (transparent at extreme corners).
    assert_eq!(image.pixel(1, 1), Some([0, 0, 0, 0]));
    assert_eq!(image.pixel(62, 62), Some([0, 0, 0, 0]));
    // Top-right and bottom-left stay sharp (opaque).
    assert_eq!(image.pixel(62, 1), Some([240, 80, 60, 255]));
    assert_eq!(image.pixel(1, 62), Some([240, 80, 60, 255]));
}

#[test]
fn per_side_borders_stroke_only_specified_edges() {
    let mut scene = Scene::new();
    scene.push(SceneCommand::StrokeEdgesRect {
        rect: Rect::new(0.0, 0.0, 64.0, 64.0),
        color: Color::WHITE,
        widths: Edges::new(6.0, 0.0, 0.0, 0.0),
        radii: Corners::ZERO,
    });

    let mut renderer = Renderer::new(64, 64).expect("GPU adapter");
    let mut fonts = CosmicTextEngine::new();
    let image = renderer.render(&scene, &mut fonts).expect("frame");

    // Top edge is stroked white; bottom, left, and right edges remain empty.
    assert_eq!(image.pixel(32, 2), Some([255, 255, 255, 255]));
    assert_eq!(image.pixel(32, 61), Some([0, 0, 0, 0]));
    assert_eq!(image.pixel(2, 32), Some([0, 0, 0, 0]));
    assert_eq!(image.pixel(61, 32), Some([0, 0, 0, 0]));
}

#[test]
fn in_scene_text_renders_inside_opacity_group_and_respects_z_order() {
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 120.0, 48.0),
        color: Color::BLACK,
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
    let mut run = SceneTextRun::new(Rect::new(0.0, 0.0, 120.0, 48.0), "MMMM", Color::WHITE);
    run.font_size = 24.0;
    scene.push_text(run);
    scene.push(SceneCommand::PopOpacity);
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(60.0, 0.0, 60.0, 48.0),
        color: Color::rgb(20, 40, 200),
        radius: [0.0; 2],
    });

    let mut renderer = Renderer::new(120, 48).expect("GPU adapter");
    let mut fonts = CosmicTextEngine::new();
    let image = renderer.render(&scene, &mut fonts).expect("frame");

    // Left half must contain dimmed (~50% opacity) white glyphs over black.
    let mut saw_dimmed_glyph = false;
    for y in 0..48 {
        for x in 0..55 {
            if let Some([r, g, b, 255]) = image.pixel(x, y)
                && r > 20
                && r <= 140
                && r == g
                && g == b
            {
                saw_dimmed_glyph = true;
            }
        }
    }
    assert!(
        saw_dimmed_glyph,
        "expected in-scene text faded by 0.5 opacity group on the left half"
    );

    // Right half is covered by the z_index=1 blue overlay, so text stays behind it.
    for y in 0..48 {
        for x in 62..118 {
            assert_eq!(image.pixel(x, y), Some([20, 40, 200, 255]));
        }
    }
}
