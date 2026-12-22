use meneau_core::{
    Color, CommittedScene, ImageData, ImageFit, PaintEdit, PaintValue, Rect, Scene, SceneCommand,
    SceneCopyScope,
};

fn list(n: usize) -> Scene {
    let mut scene = Scene::new();
    for i in 0..n {
        scene.push(SceneCommand::FillRect {
            rect: Rect::new(i as f32, 2., 3., 4.),
            color: Color::BLACK,
            radius: [0.; 2],
        });
    }
    scene.push_image(
        Rect::new(1., 2., 3., 4.),
        [0.; 2],
        ImageData::from_rgba8(1, 1, [255; 4]).unwrap(),
        ImageFit::Fill,
    );
    scene
}

fn update(c: &mut CommittedScene, index: usize) {
    let patch = c
        .prepare_patch([PaintEdit {
            slot: c.slot(index).unwrap(),
            value: PaintValue::Background(Color::WHITE),
        }])
        .unwrap();
    let _ = c.apply_patch(patch).unwrap();
}

#[test]
fn unchanged_fragments_share_storage() {
    let (count, target) = if cfg!(miri) {
        (256usize, 137usize)
    } else {
        (10_000usize, 555usize)
    };
    let mut c = CommittedScene::new(list(count));
    let old = c.snapshot();
    let scope = SceneCopyScope::begin();
    update(&mut c, target);
    let stats = scope.finish();
    assert_eq!(stats.patch_fragments_replaced, 1);
    assert_eq!(stats.scene_bytes_copied, 0);
    assert_eq!(stats.full_scene_clones, 0);
    assert_eq!(stats.commands_materializations, 0);
    assert_eq!(stats.whole_scene_scale_calls, 0);
    for (i, (a, b)) in old
        .iter_commands()
        .zip(c.scene().iter_commands())
        .enumerate()
    {
        assert_eq!(std::ptr::eq(a, b), i != target);
    }
}

#[test]
fn unchanged_resource_tables_are_shared() {
    let mut c = CommittedScene::new(list(1));
    let old = c.snapshot();
    update(&mut c, 0);
    assert_eq!(old.images().as_ptr(), c.scene().images().as_ptr());
    let mut copy = c.snapshot();
    let scope = SceneCopyScope::begin();
    copy.push_image(
        Rect::new(1., 2., 3., 4.),
        [0.; 2],
        ImageData::from_rgba8(1, 1, [1; 4]).unwrap(),
        ImageFit::Fill,
    );
    let stats = scope.finish();
    assert_eq!(stats.resource_table_copies, 1);
    assert!(stats.scene_bytes_copied > 0);
    assert_eq!(c.scene().images().len(), 1);
    assert_eq!(copy.images().len(), 2);
}

#[test]
fn commands_materialization_is_measured() {
    let c = CommittedScene::new(list(2));
    let scope = SceneCopyScope::begin();
    let first = c.scene().commands();
    assert_eq!(first.as_ptr(), c.scene().commands().as_ptr());
    let stats = scope.finish();
    assert_eq!(stats.commands_materializations, 1);
    assert_eq!(
        stats.scene_bytes_copied,
        std::mem::size_of_val(first) as u64
    );
    let scope = SceneCopyScope::begin();
    let _ = list(3).clone();
    let _ = c.scene().scale(1.5);
    let stats = scope.finish();
    assert_eq!(stats.full_scene_clones, 2);
    assert_eq!(stats.whole_scene_scale_calls, 1);
    assert!(stats.scene_bytes_copied > 0);
}

#[test]
fn clone_after_materialization_does_not_copy_cache() {
    let c = CommittedScene::new(list(1));
    let first = c.scene().commands();
    let scope = SceneCopyScope::begin();
    let second = c.scene().clone();
    assert_eq!(scope.finish().scene_bytes_copied, 0);
    let scope = SceneCopyScope::begin();
    assert_ne!(first.as_ptr(), second.commands().as_ptr());
    assert_eq!(scope.finish().commands_materializations, 1);
}

#[test]
fn patch_after_materialization_keeps_old_snapshot_valid() {
    let mut c = CommittedScene::new(list(1));
    let old = c.snapshot();
    let first = old.commands();
    c.scene().commands();
    let scope = SceneCopyScope::begin();
    update(&mut c, 0);
    assert_eq!(scope.finish().scene_bytes_copied, 0);
    assert_ne!(first, c.scene().commands());
    assert_eq!(old, list(1));
}

#[test]
fn nested_measurements_keep_window_work_isolated() {
    let c = CommittedScene::new(list(3));
    let outer = SceneCopyScope::begin();
    let inner = SceneCopyScope::begin();
    c.scene().commands();
    assert_eq!(inner.finish().commands_materializations, 1);
    let _ = c.snapshot();
    assert_eq!(outer.finish(), Default::default());
}

#[test]
fn paint_only_never_materializes_commands() {
    let mut c = CommittedScene::new(list(256));
    let scope = SceneCopyScope::begin();
    update(&mut c, 42);
    let stats = scope.finish();
    assert_eq!(stats.commands_materializations, 0);
    assert_eq!(stats.scene_bytes_copied, 0);
}

#[test]
fn paint_only_never_scales_whole_scene() {
    let mut c = CommittedScene::new(list(256));
    let scope = SceneCopyScope::begin();
    update(&mut c, 7);
    let stats = scope.finish();
    assert_eq!(stats.whole_scene_scale_calls, 0);
    assert_eq!(stats.full_scene_clones, 0);
}

#[test]
fn old_snapshot_is_immutable() {
    let mut c = CommittedScene::new(list(16));
    let old = c.snapshot();
    update(&mut c, 3);
    assert_eq!(old, list(16));
    assert_ne!(old, *c.scene());
}
