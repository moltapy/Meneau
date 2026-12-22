use meneau_core::{
    Color, CommittedScene, PaintEdit, PaintValue, Rect, Scene, SceneCommand, SceneCopyScope,
};
use meneau_render::{CpuRenderer, Renderer};
use meneau_text::CosmicTextEngine;

fn scene(color: Color) -> Scene {
    let mut result = Scene::new();
    result.push(SceneCommand::FillRect {
        rect: Rect::new(2., 3., 14., 16.),
        radius: [0.; 2],
        color,
    });
    result
}

#[test]
fn both_backends_stream_fragments_without_materialization() {
    let mut cpu = CpuRenderer::new(20, 20).unwrap();
    let mut gpu = Renderer::new(20, 20).expect("GPU adapter required");
    let mut fonts = CosmicTextEngine::new();
    let mut c = CommittedScene::new(scene(Color::WHITE));
    let old = c.snapshot();
    let scope = SceneCopyScope::begin();
    let patch = c
        .prepare_patch([PaintEdit {
            slot: c.slot(0).unwrap(),
            value: PaintValue::Background(Color::BLACK),
        }])
        .unwrap();
    let _ = c.apply_patch(patch).unwrap();
    for (s, expected) in [(&old, Color::WHITE), (c.scene(), Color::BLACK)] {
        let a = cpu.render(s, &mut fonts).unwrap();
        let b = gpu.render(s, &mut fonts).unwrap();
        let reference = cpu.render(&scene(expected), &mut fonts).unwrap();
        assert_eq!(a.pixels(), reference.pixels());
        assert_eq!(b.pixels(), reference.pixels());
    }
    let stats = scope.finish();
    assert_eq!(stats.commands_materializations, 0);
    assert_eq!(stats.scene_bytes_copied, 0);
    assert_eq!(stats.whole_scene_scale_calls, 0);
}
