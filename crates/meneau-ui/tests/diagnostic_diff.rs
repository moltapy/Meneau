#![cfg(any(feature = "diagnostics", feature = "semantic-driver"))]

use meneau_core::{
    Color, CommittedScene, ImageData, ImageFit, PaintEdit, PaintValue, Rect, Scene, SceneCommand,
};
use meneau_ui::runtime::diagnostics::{DiagnosticDiff, FrameDiagnostics, SceneSummary};

#[test]
fn equal_command_count_distinguishes_color_and_referenced_image_pixels() {
    let capture = |color: Color, channel: u8| {
        let mut scene = Scene::new();
        let rect = Rect::new(0., 0., 32., 32.);
        scene.push(SceneCommand::FillRect {
            rect,
            color,
            radius: [0.; 2],
        });
        scene.push_image(
            rect,
            [0.; 2],
            ImageData::from_rgba8(1, 1, vec![0, 0, channel, 255]).unwrap(),
            ImageFit::Fill,
        );
        SceneSummary::capture(&scene)
    };
    let a = capture(Color::BLACK, 7);
    assert_eq!(a, capture(Color::BLACK, 7));
    let b = capture(Color::WHITE, 9);
    let diff = FrameDiagnostics::scene_diff(&a, &b);
    assert!(format!("{diff:?}").contains("Fill #ffffffff"));
    assert_eq!(diff.iter().map(|d| d.index).collect::<Vec<_>>(), [0, 1]);
}
#[test]
fn sparse_patch_update_agrees_with_fresh_summary_across_block_boundaries() {
    let mut scene = Scene::new();
    for i in 0..200 {
        scene.push(SceneCommand::FillRect {
            rect: Rect::new(i as f32, 0., 1., 8.),
            color: Color::BLACK,
            radius: [0.; 2],
        });
    }
    let mut committed = CommittedScene::new(scene);
    let before = SceneSummary::capture(committed.scene());
    let patch = committed
        .prepare_patch([64, 65, 127, 150].map(|i| PaintEdit {
            slot: committed.slot(i).unwrap(),
            value: PaintValue::Background(Color::WHITE),
        }))
        .unwrap();
    let _ = committed.apply_patch(patch.clone()).unwrap();
    let after = before.patched(committed.scene(), &patch);
    assert_eq!(after, SceneSummary::capture(committed.scene()));
    assert_eq!(FrameDiagnostics::scene_diff(&before, &after).len(), 4);
}
