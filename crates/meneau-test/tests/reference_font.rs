use meneau_kernel::core::{Color, Rect, Scene, SceneTextRun};
use meneau_render::{ReferenceError, reference_image};

#[test]
fn fixed_font_keeps_baseline_and_advances_over_spaces() {
    let mut scene = Scene::new();
    scene.push_text(SceneTextRun::new(
        Rect::new(2., 2., 60., 28.),
        "H H",
        Color::BLACK,
    ));
    let image = reference_image(&scene, 64, 32, epaint_default_fonts::HACK_REGULAR).unwrap();
    let ink = |x: u32, y: u32| image.pixel(x, y).unwrap()[3] != 0;
    let columns: Vec<_> = (0..64).filter(|&x| (0..32).any(|y| ink(x, y))).collect();
    let rows: Vec<_> = (0..32).filter(|&y| (0..64).any(|x| ink(x, y))).collect();
    assert_eq!(columns, (2..10).chain(19..27).collect::<Vec<_>>());
    assert_eq!(rows, (5..15).collect::<Vec<_>>());
    assert!(matches!(
        reference_image(&scene, 64, 32, b"invalid"),
        Err(ReferenceError::Font)
    ));
}
