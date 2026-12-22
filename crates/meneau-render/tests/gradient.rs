use meneau_core::{
    BlendMode, Color, ConicGradient, LinearGradient, Point, RadialGradient, Rect, Scene,
    SceneCommand,
};
use meneau_render::{CpuRenderer, Image};
use meneau_text::CosmicTextEngine;

const RED: Color = Color::rgb(255, 0, 0);
const BLUE: Color = Color::rgb(0, 0, 255);

fn horizontal_gradient() -> LinearGradient {
    LinearGradient::new(Point::new(0.0, 0.0), Point::new(1.0, 0.0))
        .with_stop(0.0, RED)
        .with_stop(1.0, BLUE)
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
fn interpolates_stops_across_the_gradient_axis() {
    let mut scene = Scene::new();
    scene.push_gradient(
        Rect::new(0.0, 0.0, 64.0, 8.0),
        [0.0; 2],
        horizontal_gradient(),
    );
    let image = render_scene(&scene, 64, 16);

    let left = pixel(&image, 1, 4);
    let middle = pixel(&image, 32, 4);
    let right = pixel(&image, 62, 4);
    assert!(left[0] > 235 && left[2] < 20, "left: {left:?}");
    assert!(right[2] > 235 && right[0] < 20, "right: {right:?}");
    assert!(
        middle[0] > 100 && middle[0] < 160 && middle[2] > 100 && middle[2] < 160,
        "middle: {middle:?}"
    );
    assert_eq!(left[3], 255);
    assert_eq!(pixel(&image, 32, 12), [0, 0, 0, 0]);
}

#[test]
fn follows_rounded_corners_and_scene_clips() {
    let mut scene = Scene::new();
    scene.push_gradient(
        Rect::new(0.0, 0.0, 40.0, 20.0),
        [10.0, 10.0],
        horizontal_gradient(),
    );
    let image = render_scene(&scene, 40, 20);

    assert_eq!(pixel(&image, 0, 0), [0, 0, 0, 0]);
    assert_ne!(pixel(&image, 20, 10), [0, 0, 0, 0]);

    let mut clipped = Scene::new();
    clipped.push_clip(Rect::new(10.0, 0.0, 20.0, 20.0));
    clipped.push_gradient(
        Rect::new(0.0, 0.0, 40.0, 20.0),
        [0.0; 2],
        horizontal_gradient(),
    );
    clipped.pop_clip();
    let image = render_scene(&clipped, 40, 20);
    assert_eq!(pixel(&image, 5, 10), [0, 0, 0, 0]);
    assert_ne!(pixel(&image, 15, 10), [0, 0, 0, 0]);
    assert_eq!(pixel(&image, 35, 10), [0, 0, 0, 0]);
}

#[test]
fn skips_a_gradient_id_from_another_scene() {
    let mut owner = Scene::new();
    let id = owner.push_gradient(
        Rect::new(0.0, 0.0, 4.0, 4.0),
        [0.0; 2],
        horizontal_gradient(),
    );
    let mut foreign = Scene::new();
    foreign.push_gradient(
        Rect::new(0.0, 0.0, 8.0, 16.0),
        [0.0; 2],
        horizontal_gradient(),
    );
    foreign.push(SceneCommand::GradientRect {
        rect: Rect::new(8.0, 0.0, 8.0, 16.0),
        radius: [0.0; 2],
        gradient: id,
    });
    let image = render_scene(&foreign, 16, 16);
    assert_ne!(pixel(&image, 4, 8), [0, 0, 0, 0]);
    assert_eq!(pixel(&image, 12, 8), [0, 0, 0, 0]);
}

#[test]
fn a_radial_gradient_spreads_from_its_center() {
    let mut scene = Scene::new();
    scene.push_gradient(
        Rect::new(0.0, 0.0, 32.0, 32.0),
        [0.0; 2],
        RadialGradient::new(Point::new(0.5, 0.5), Point::new(0.5, 0.5))
            .with_stop(0.0, RED)
            .with_stop(1.0, BLUE),
    );
    let image = render_scene(&scene, 32, 32);

    let center = pixel(&image, 16, 16);
    let edge = pixel(&image, 0, 16);
    assert!(center[0] > 235 && center[2] < 20, "center: {center:?}");
    assert!(edge[2] > 235 && edge[0] < 20, "edge: {edge:?}");
}

#[test]
fn a_conic_gradient_sweeps_around_its_center() {
    let mut scene = Scene::new();
    scene.push_gradient(
        Rect::new(0.0, 0.0, 32.0, 32.0),
        [0.0; 2],
        ConicGradient::new(Point::new(0.5, 0.5), 0.0)
            .with_stop(0.0, RED)
            .with_stop(0.25, Color::rgb(0, 255, 0))
            .with_stop(0.5, BLUE)
            .with_stop(0.75, Color::WHITE)
            .with_stop(1.0, RED),
    );
    let image = render_scene(&scene, 32, 32);

    // The sweep starts at the top and runs clockwise, so every side of the
    // box holds the color of its own quarter of the sweep.
    let top = pixel(&image, 16, 0);
    let right = pixel(&image, 31, 16);
    let bottom = pixel(&image, 16, 31);
    let left = pixel(&image, 0, 16);
    assert!(top[0] > 200 && top[1] < 60, "top: {top:?}");
    assert!(right[1] > 200 && right[2] < 60, "right: {right:?}");
    assert!(bottom[2] > 200 && bottom[0] < 60, "bottom: {bottom:?}");
    assert!(
        left[0] > 200 && left[1] > 200 && left[2] > 200,
        "left: {left:?}"
    );
}

#[test]
fn a_multiply_blend_darkens_the_backdrop() {
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 16.0, 16.0),
        color: Color::rgb(200, 200, 200),
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::PushBlend {
        mode: BlendMode::Multiply,
    });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 8.0, 8.0),
        color: Color::rgb(128, 128, 128),
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::PopBlend);
    let image = render_scene(&scene, 16, 16);

    let inside = pixel(&image, 4, 4);
    // Two hundred times one hundred and twenty eight over two hundred and
    // fifty five is about a hundred.
    assert!(inside[0] > 92 && inside[0] < 108, "inside: {inside:?}");
    assert_eq!(inside[3], 255);
}
