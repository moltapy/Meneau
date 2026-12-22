use meneau_core::{Color, ImageData, ImageFit, Rect, Scene, SceneCommand};
use meneau_render::{CpuRenderer, Image};
use meneau_text::CosmicTextEngine;

const GREEN: Color = Color::rgb(0, 128, 0);

fn test_image() -> ImageData {
    ImageData::from_rgba8(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]).expect("image")
}

fn render_scene(scene: &Scene, width: u32, height: u32) -> Image {
    let mut renderer = CpuRenderer::new(width, height).expect("target");
    let mut fonts = CosmicTextEngine::new();
    renderer.render(scene, &mut fonts).expect("CPU frame")
}

fn pixel(image: &Image, x: u32, y: u32) -> [u8; 4] {
    image.pixel(x, y).expect("pixel in bounds")
}

#[test]
fn samples_the_source_across_the_destination_and_clips_corners() {
    let mut scene = Scene::new();
    scene.push_image(
        Rect::new(0.0, 0.0, 32.0, 16.0),
        [8.0, 8.0],
        test_image(),
        ImageFit::Fill,
    );
    let image = render_scene(&scene, 32, 16);

    let left = pixel(&image, 4, 8);
    let right = pixel(&image, 27, 8);
    assert!(left[0] > 245 && left[2] < 10, "left: {left:?}");
    assert!(right[2] > 245 && right[0] < 10, "right: {right:?}");
    assert_eq!(pixel(&image, 0, 0), [0, 0, 0, 0]);
}

#[test]
fn contain_leaves_transparent_letterboxing() {
    let mut scene = Scene::new();
    scene.push_image(
        Rect::new(0.0, 0.0, 20.0, 20.0),
        [0.0; 2],
        test_image(),
        ImageFit::Contain,
    );
    let image = render_scene(&scene, 20, 20);

    assert_eq!(pixel(&image, 10, 2)[3], 0);
    assert_eq!(pixel(&image, 10, 18)[3], 0);
    let middle = pixel(&image, 10, 10);
    assert_eq!(middle[3], 255);
}

#[test]
fn cover_crops_the_overflowing_axis_without_letterboxing() {
    let mut scene = Scene::new();
    scene.push_image(
        Rect::new(0.0, 0.0, 10.0, 10.0),
        [0.0; 2],
        test_image(),
        ImageFit::Cover,
    );
    let image = render_scene(&scene, 10, 10);

    let left = pixel(&image, 1, 5);
    let right = pixel(&image, 8, 5);
    assert!(left[0] > 200, "left: {left:?}");
    assert!(right[2] > 200, "right: {right:?}");
    assert_eq!(left[3], 255);
    assert_eq!(right[3], 255);
}

/// A pixel whose alpha rounds to zero reports no colour.
///
/// The target is kept premultiplied and the returned image uses the
/// straight-alpha convention, so the colour channels are recovered by dividing
/// by alpha. Dividing by a fractional alpha that rounds to the byte zero
/// saturates the colour to 255, so a pixel that is fully transparent used to
/// report white. Zero alpha means the colour carries no information, and the
/// GPU backend reports zero there because it divides the stored bytes.
///
/// The rounded corner of the image sweeps the coverage from zero to one, so the
/// frame contains pixels whose alpha is positive but rounds to zero.
#[test]
fn an_invisible_pixel_reports_no_colour() {
    let faint = ImageData::from_rgba8(1, 1, vec![255, 255, 255, 1]).expect("image");
    let mut scene = Scene::new();
    scene.push_image(
        Rect::new(0.0, 0.0, 16.0, 16.0),
        [8.0; 2],
        faint,
        ImageFit::Fill,
    );
    let image = render_scene(&scene, 16, 16);

    let mut painted = false;
    let mut coloured_invisible = Vec::new();
    for y in 0..16 {
        for x in 0..16 {
            let [red, green, blue, alpha] = pixel(&image, x, y);
            if alpha > 0 {
                painted = true;
            }
            if alpha == 0 && (red != 0 || green != 0 || blue != 0) {
                coloured_invisible.push((x, y, [red, green, blue, alpha]));
            }
        }
    }
    assert!(painted, "the image painted nothing");
    assert!(
        coloured_invisible.is_empty(),
        "alpha zero reports colour at {coloured_invisible:?}"
    );
}

#[test]
fn fill_after_image_paints_over_it() {
    let mut scene = Scene::new();
    scene.push_image(
        Rect::new(0.0, 0.0, 20.0, 10.0),
        [0.0; 2],
        test_image(),
        ImageFit::Fill,
    );
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(5.0, 0.0, 10.0, 10.0),
        color: GREEN,
        radius: [0.0; 2],
    });
    let image = render_scene(&scene, 20, 10);

    assert_eq!(pixel(&image, 10, 5), [0, 128, 0, 255]);
    let left = pixel(&image, 2, 5);
    assert!(left[0] > 245, "left: {left:?}");
}

#[test]
fn image_inside_an_opacity_group_gets_group_alpha() {
    let mut scene = Scene::new();
    scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
    scene.push_image(
        Rect::new(0.0, 0.0, 10.0, 10.0),
        [0.0; 2],
        test_image(),
        ImageFit::Fill,
    );
    scene.push(SceneCommand::PopOpacity);
    let image = render_scene(&scene, 10, 10);

    let alpha = pixel(&image, 2, 5)[3];
    assert!(alpha.abs_diff(128) <= 2, "alpha: {alpha}");
}

#[test]
fn quarter_turn_rotates_image_orientation() {
    let mut scene = Scene::new();
    let id = scene.push_image(
        Rect::new(0.0, 0.0, 20.0, 10.0),
        [0.0; 2],
        test_image(),
        ImageFit::Fill,
    );
    scene.push(SceneCommand::ImageRect {
        rect: Rect::new(0.0, 0.0, 10.0, 20.0),
        radius: [0.0; 2],
        image: id,
        uv_origin: [0.0, 1.0],
        uv_x: [0.0, -1.0],
        uv_y: [1.0, 0.0],
    });
    let image = render_scene(&scene, 10, 20);

    let top = pixel(&image, 5, 1);
    let bottom = pixel(&image, 5, 18);
    assert!(top[0] > 245 && top[2] < 10, "top: {top:?}");
    assert!(bottom[2] > 245 && bottom[0] < 10, "bottom: {bottom:?}");
}

#[test]
fn foreign_image_ids_are_skipped() {
    let mut owner = Scene::new();
    let id = owner.push_image(
        Rect::new(0.0, 0.0, 10.0, 10.0),
        [0.0; 2],
        test_image(),
        ImageFit::Fill,
    );
    let mut scene = Scene::new();
    scene.push(SceneCommand::ImageRect {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        radius: [0.0; 2],
        image: id,
        uv_origin: [0.0, 0.0],
        uv_x: [1.0, 0.0],
        uv_y: [0.0, 1.0],
    });
    let image = render_scene(&scene, 10, 10);

    assert_eq!(pixel(&image, 5, 5), [0, 0, 0, 0]);
}

#[test]
fn invalid_uv_values_are_skipped() {
    let mut scene = Scene::new();
    let id = scene.push_image(
        Rect::new(0.0, 0.0, 0.0, 0.0),
        [0.0; 2],
        test_image(),
        ImageFit::Fill,
    );
    scene.push(SceneCommand::ImageRect {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        radius: [0.0; 2],
        image: id,
        uv_origin: [f32::NAN, 0.0],
        uv_x: [1.0, 0.0],
        uv_y: [0.0, 1.0],
    });
    let image = render_scene(&scene, 10, 10);

    assert_eq!(pixel(&image, 5, 5), [0, 0, 0, 0]);
}
