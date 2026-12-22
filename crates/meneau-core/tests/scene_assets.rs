use meneau_core::prelude::*;

fn image_scene(color: [u8; 4]) -> Scene {
    let mut scene = Scene::new();
    scene.push_image(
        Rect::new(0.0, 0.0, 10.0, 10.0),
        [0.0, 0.0],
        ImageData::from_rgba8(1, 1, color).expect("image"),
        ImageFit::Fill,
    );
    scene
}

#[test]
fn a_command_names_the_asset_of_the_scene_it_came_from() {
    let left = image_scene([255, 0, 0, 255]);
    let right = image_scene([0, 0, 255, 255]);

    // Both scenes store their image in the first table slot, so the commands
    // match by slot.
    assert!(left.commands()[0].same_slot(&right.commands()[0]));

    // Command equality names the asset, and the two assets live in different
    // scene namespaces, so the commands are not equal.
    assert_ne!(left.commands()[0], right.commands()[0]);

    // The scenes do not draw the same thing either.
    assert_ne!(left, right);
    assert!(!left.draws_same(&right));
}

#[test]
fn two_scenes_painted_from_the_same_content_draw_the_same_thing() {
    let left = image_scene([255, 0, 0, 255]);
    let right = image_scene([255, 0, 0, 255]);

    assert!(left.commands()[0].same_slot(&right.commands()[0]));
    assert_ne!(left.commands()[0], right.commands()[0]);
    assert_eq!(left, right);
    assert!(left.draws_same(&right));
}

#[test]
fn a_scene_compares_a_command_against_another_scene_by_what_it_draws() {
    let left = image_scene([255, 0, 0, 255]);
    let right = image_scene([255, 0, 0, 255]);
    let other = image_scene([0, 0, 255, 255]);

    assert!(left.command_eq(&left.commands()[0], &right, &right.commands()[0]));
    assert!(!left.command_eq(&left.commands()[0], &other, &other.commands()[0]));
}
