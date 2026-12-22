//! The color space the CPU renderer composites in.

use meneau_core::{Color, Rect, Scene, SceneCommand};
use meneau_render::CpuRenderer;
use meneau_text::{FontWeight, GlyphImage, GlyphRasterizer, ShapedGlyph, TextError};

const WHITE: Color = Color::rgb(255, 255, 255);
const MID_GRAY: Color = Color::rgb(128, 128, 128);

/// A rasterizer that refuses to draw, because these scenes carry no text.
struct NoText;

impl GlyphRasterizer for NoText {
    fn rasterize(
        &mut self,
        _glyph: &ShapedGlyph,
        _weight: FontWeight,
    ) -> Result<GlyphImage, TextError> {
        panic!("these scenes carry no text")
    }
}

/// Builds a scene with a mid gray at half group opacity over a white
/// background.
///
/// The encoded space blends the stored bytes, which lands at 192. The linear
/// space decodes the gray to 0.216 and the white to 1.0, blends to 0.608,
/// and encodes back to 205.
fn group_scene() -> Scene {
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 16.0, 16.0),
        color: WHITE,
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(4.0, 4.0, 8.0, 8.0),
        color: MID_GRAY,
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::PopOpacity);
    scene
}

#[test]
fn the_encoded_space_blends_the_stored_bytes() {
    let mut renderer = CpuRenderer::new(16, 16).expect("target");
    assert!(!renderer.linear_colors());
    let image = renderer.render(&group_scene(), &mut NoText).expect("frame");
    assert_eq!(image.pixel(8, 8), Some([192, 192, 192, 255]));
}

#[test]
fn the_linear_space_blends_in_linear_light() {
    let mut renderer = CpuRenderer::new(16, 16)
        .expect("target")
        .with_linear_colors(true);
    assert!(renderer.linear_colors());
    let image = renderer.render(&group_scene(), &mut NoText).expect("frame");
    assert_eq!(image.pixel(8, 8), Some([205, 205, 205, 255]));
}

#[test]
fn the_two_spaces_report_different_images() {
    let mut encoded = CpuRenderer::new(16, 16).expect("target");
    let mut linear = CpuRenderer::new(16, 16)
        .expect("target")
        .with_linear_colors(true);
    let encoded = encoded.render(&group_scene(), &mut NoText).expect("frame");
    let linear = linear.render(&group_scene(), &mut NoText).expect("frame");
    assert_ne!(encoded.pixel(8, 8), linear.pixel(8, 8));
}

#[test]
fn an_opaque_color_survives_the_round_trip() {
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 16.0, 16.0),
        color: MID_GRAY,
        radius: [0.0; 2],
    });
    let mut renderer = CpuRenderer::new(16, 16)
        .expect("target")
        .with_linear_colors(true);
    let image = renderer.render(&scene, &mut NoText).expect("frame");
    assert_eq!(image.pixel(8, 8), Some([128, 128, 128, 255]));
}
