//! Contract IDs V01–V12. The tests use only public runtime entry points.
use meneau_core::{Color, Scene, SceneCommand, Size};
use meneau_ui::runtime::*;

fn window() -> WindowContext {
    WindowContext::new(Size::new(160., 80.), 1.25)
}
fn frame(w: &mut WindowContext, cx: &mut AppContext, root: &AnyView) -> Scene {
    cx.clear_frame_dirty();
    w.render_root(root, cx, &mut MonospaceEstimateMeasurer)
}
fn painted(scene: &Scene, color: Color) -> bool {
    scene
        .commands()
        .iter()
        .any(|c| matches!(c,SceneCommand::FillRect{color:c,..} if *c==color))
}

struct Child {
    source: Signal<u8>,
    doubled: Memo<u8>,
    ordinary: u8,
    enabled: bool,
}
impl View for Child {
    fn view(&self, ui: &Ui<Self>) -> Node {
        assert_eq!(ui.viewport(), Size::new(160., 80.));
        assert_eq!(ui.scale_factor(), 1.25);
        assert_eq!(ui.text_scale(), 1.);
        let color = if self.enabled {
            let source = ui.get(&self.source).unwrap();
            let double = ui.memo(&self.doubled).unwrap();
            assert_eq!(ui.read_signal(&self.doubled.signal()), Some(double));
            Color::rgb(source, double, self.ordinary)
        } else {
            Color::BLACK
        };
        div().size_full().bg(color).into_node()
    }
}
struct Parent<C: View>(Entity<C>);
impl<C: View> View for Parent<C> {
    fn view(&self, ui: &Ui<Self>) -> Node {
        div().size_full().child(ui.child(&self.0)).into_node()
    }
}

#[test]
fn nested_views_track_signals_cached_memos_and_unsubscribe_empty_sets() {
    let mut cx = AppContext::new();
    let mut w = window();
    let source = cx.signal(7u8);
    let input = source.clone();
    let doubled = cx.memo(move |cx| 2 * input.get(cx).unwrap());
    let child = cx.new_entity(|_| Child {
        source: source.clone(),
        doubled,
        ordinary: 42,
        enabled: true,
    });
    let parent = cx.new_entity(|_| Parent(child.clone()));
    let outer = cx.new_entity(|_| Parent(parent.clone()));
    let root = AnyView::from_view(outer);
    assert!(painted(
        &frame(&mut w, &mut cx, &root),
        Color::rgb(7, 14, 42)
    ));
    assert_eq!(child.read(&cx).unwrap().ordinary, 42);
    source.set(8, &mut cx);
    assert!(cx.dirty_views().contains(&child.id()));
    assert!(!cx.dirty_views().contains(&parent.id()));
    assert!(painted(
        &frame(&mut w, &mut cx, &root),
        Color::rgb(8, 16, 42)
    ));
    child.update(&mut cx, |c, tx| {
        c.enabled = false;
        tx.notify()
    });
    assert!(painted(&frame(&mut w, &mut cx, &root), Color::BLACK));
    source.set(9, &mut cx);
    assert!(
        !cx.dirty_views().contains(&child.id()),
        "empty reads must unsubscribe"
    );
    let direct = AnyView::from_view(child);
    assert!(painted(&frame(&mut w, &mut cx, &direct), Color::BLACK));
}

struct Model(String);
struct Reader(Option<Entity<Model>>);
impl View for Reader {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let borrowed: Option<&Model> = self.0.as_ref().and_then(|source| ui.read(source));
        let color = match borrowed {
            Some(model) => {
                assert_eq!(model.0, "借用");
                Color::WHITE
            }
            None => Color::BLACK,
        };
        div().size_full().bg(color).into_node()
    }
}

fn reader(cx: &mut AppContext, source: &Entity<Model>) -> Entity<Reader> {
    cx.new_entity(|_| Reader(Some(source.clone())))
}

#[test]
fn ui_read_returns_borrowed_model_and_entity_read_invalidates_parent() {
    let mut cx = AppContext::new();
    let mut w = window();
    let model = cx.new_entity(|_| Model("借用".into()));
    let view = reader(&mut cx, &model);
    let root = AnyView::from_view(view.clone());
    assert!(painted(&frame(&mut w, &mut cx, &root), Color::WHITE));
    model.update(&mut cx, |_, tx| tx.notify());
    assert!(cx.dirty_views().contains(&view.id()));
    view.update(&mut cx, |v, _| v.0 = None);
    assert!(painted(&frame(&mut w, &mut cx, &root), Color::BLACK));
    model.update(&mut cx, |_, tx| tx.notify());
    assert!(
        !cx.dirty_views().contains(&view.id()),
        "conditional entity read must unsubscribe"
    );
}

#[test]
fn ui_read_leased_entity_returns_none() {
    let mut cx = AppContext::new();
    let model = cx.new_entity(|_| Model("leased".into()));
    let view = reader(&mut cx, &model);
    let root = AnyView::from_view(view.clone());
    let mut w = window();
    model.update(&mut cx, |_, tx| {
        assert!(painted(&frame(&mut w, tx.app(), &root), Color::BLACK));
        tx.notify();
    });
    assert!(!cx.dirty_views().contains(&view.id()));
}

#[test]
fn ui_read_foreign_entity_returns_none() {
    let mut other = AppContext::new();
    let mut cx = AppContext::new();
    let foreign = other.new_entity(|_| Model("foreign".into()));
    let local = cx.new_entity(|_| Model("local".into()));
    let view = reader(&mut cx, &foreign);
    let root = AnyView::from_view(view.clone());
    assert!(painted(&frame(&mut window(), &mut cx, &root), Color::BLACK));
    local.update(&mut cx, |_, tx| tx.notify());
    assert!(!cx.dirty_views().contains(&view.id()));
}

#[test]
fn entity_read_does_not_retain_source_or_dirty_a_reused_slot() {
    let mut cx = AppContext::new();
    let model = cx.new_entity(|_| Model("借用".into()));
    let weak = model.downgrade();
    let view = reader(&mut cx, &model);
    let root = AnyView::from_view(view.clone());
    let mut w = window();
    let _ = frame(&mut w, &mut cx, &root);
    drop(model);
    view.update(&mut cx, |v, _| v.0 = None);
    cx.collect_garbage();
    assert!(weak.upgrade(&cx).is_none());
    let reused = cx.new_entity(|_| Model("new".into()));
    reused.update(&mut cx, |_, tx| tx.notify());
    assert!(!cx.dirty_views().contains(&view.id()));
}

#[test]
fn shared_model_unmount_unlinks_only_its_own_window() {
    let mut cx = AppContext::new();
    let model = cx.new_entity(|_| Model("借用".into()));
    let view = reader(&mut cx, &model);
    let root = AnyView::from_view(view.clone());
    let (mut first, mut second) = (window(), window());
    let _ = frame(&mut first, &mut cx, &root);
    let _ = frame(&mut second, &mut cx, &root);
    first.unmount(&mut cx);
    cx.clear_frame_dirty();
    model.update(&mut cx, |_, tx| tx.notify());
    assert!(cx.dirty_views().contains(&view.id()));
    second.unmount(&mut cx);
    cx.clear_frame_dirty();
    model.update(&mut cx, |_, tx| tx.notify());
    assert!(!cx.dirty_views().contains(&view.id()));
}

#[test]
fn dropped_window_releases_mount_on_collection_even_with_a_live_model() {
    let mut cx = AppContext::new();
    let model = cx.new_entity(|_| Model("借用".into()));
    let view = reader(&mut cx, &model);
    let root = AnyView::from_view(view.clone());
    let _ = frame(&mut window(), &mut cx, &root);
    cx.collect_garbage();
    cx.clear_frame_dirty();
    model.update(&mut cx, |_, tx| tx.notify());
    assert!(!cx.dirty_views().contains(&view.id()));
}
