use meneau_core::{
    Color, CommittedScene, PaintEdit, PaintValue, Rect, Scene, SceneCommand,
    ScenePatchError as Error,
};

fn list() -> Scene {
    let mut scene = Scene::new();
    scene.push(SceneCommand::PushOpacity { alpha: 1. });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(2.5, 3.75, 10., 6.),
        radius: [0.; 2],
        color: Color::BLACK,
    });
    scene.push(SceneCommand::PopOpacity);
    scene
}

fn fill(c: &CommittedScene, color: Color) -> PaintEdit {
    PaintEdit {
        slot: c.slot(1).unwrap(),
        value: PaintValue::Background(color),
    }
}

#[test]
fn stale_slot_is_rejected() {
    let mut c = CommittedScene::new(list());
    let edit = fill(&c, Color::WHITE);
    c.replace(list()).unwrap();
    assert_eq!(c.prepare_patch([edit]).unwrap_err(), Error::StaleSlot);
    assert_ne!(c.slot(1).unwrap().generation(), edit.slot.generation());
}

#[test]
fn foreign_namespace_is_rejected() {
    let mut a = CommittedScene::new(list());
    let b = CommittedScene::new(list());
    let edit = fill(&b, Color::WHITE);
    assert_eq!(a.prepare_patch([edit]).unwrap_err(), Error::ForeignScene);
    assert_eq!(
        a.apply_patch(b.prepare_patch([edit]).unwrap()).unwrap_err(),
        Error::ForeignScene
    );
    assert_eq!(a.scene(), &list());
}

#[test]
fn wrong_slot_kind_is_rejected() {
    let c = CommittedScene::new(list());
    let mut edit = fill(&c, Color::WHITE);
    edit.value = PaintValue::BorderColor(Color::WHITE);
    assert_eq!(
        c.prepare_patch([edit]).unwrap_err(),
        Error::SlotKindMismatch
    );
    assert!(c.slot(2).is_none());
    assert!(c.slot(3).is_none());
}

#[test]
fn invalid_patch_is_atomic() {
    let mut c = CommittedScene::new(list());
    let first = fill(&c, Color::WHITE);
    for alpha in [-0.1, 1.1, f32::NAN, f32::INFINITY] {
        let invalid = PaintEdit {
            slot: c.slot(0).unwrap(),
            value: PaintValue::Opacity(alpha),
        };
        assert_eq!(
            c.prepare_patch([first, invalid]).unwrap_err(),
            Error::InvalidValue
        );
        assert_eq!(c.scene(), &list());
    }
    let patch = c.prepare_patch([first, first]).unwrap();
    assert_eq!(patch.len(), 1);
    let _ = c.apply_patch(patch.clone()).unwrap();
    let snapshot = c.snapshot();
    assert_eq!(c.apply_patch(patch).unwrap_err(), Error::StaleBase);
    assert_eq!(c.scene(), &snapshot);
}

#[test]
fn last_edit_wins_and_final_equal_is_empty() {
    let mut c = CommittedScene::new(list());
    let patch = c
        .prepare_patch([fill(&c, Color::WHITE), fill(&c, Color::BLACK)])
        .unwrap();
    assert!(patch.is_empty());
    assert!(c.apply_patch(patch).unwrap().is_none());
    assert_eq!(c.version(), 0);
}

#[test]
fn physical_mapping_rejects_stale_sources_and_updates_only_opacity() {
    for scale in [1., 1.25, 1.5, 2.] {
        let mut logical = CommittedScene::new(list());
        let mut mirror = CommittedScene::physical(logical.scene(), scale);
        assert!(mirror.tracks(logical.scene()));
        let patch = logical
            .prepare_patch([PaintEdit {
                slot: logical.slot(0).unwrap(),
                value: PaintValue::Opacity(0.),
            }])
            .unwrap();
        let _ = logical.apply_patch(patch.clone()).unwrap();
        assert!(!mirror.tracks(logical.scene()));
        let damage = mirror.apply_logical_patch(&patch).unwrap();
        assert_eq!(mirror.scene(), &logical.scene().scale(scale));
        let b = damage.bounds().unwrap();
        assert!(b.x < 2.5 * scale && b.right() > 12.5 * scale);
        assert!(mirror.tracks(logical.scene()));
        assert_eq!(
            mirror.apply_logical_patch(&patch).unwrap_err(),
            Error::StaleBase
        );
    }
}

#[test]
fn non_finite_geometry_is_full_even_inside_a_valid_clip() {
    let mut scene = Scene::new();
    scene.push_clip(Rect::new(1., 1., 10., 10.));
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(f32::NAN, 0., 4., 4.),
        color: Color::BLACK,
        radius: [0.; 2],
    });
    scene.pop_clip();
    let mut c = CommittedScene::new(scene);
    let patch = c.prepare_patch([fill(&c, Color::WHITE)]).unwrap();
    assert!(c.apply_patch(patch).unwrap().is_full());
}
