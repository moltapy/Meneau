//! Geometry publication at a successful commit (B01–B04, B06, B09–B12).
use meneau_core::{Color, Rect, Scene, SceneCommand, Size};
use meneau_ui::runtime::*;
use std::cell::Cell;
use std::rc::Rc;

struct Measured {
    child_height: f32,
    enabled: bool,
    color: Signal<Color>,
    painted: Rc<Cell<bool>>,
    history: Vec<BoundsSnapshot>,
}

impl View for Measured {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let painted = self.painted.clone();
        painted.set(false);
        let child = div()
            .size_full()
            .bg(self.color.clone())
            .child(div().h(self.child_height))
            .child(div().h(17.))
            .child(canvas(Size::new(4., 4.), move |_, _| painted.set(true)));
        if self.enabled {
            observe_bounds(
                "geometry",
                child,
                ui.action_with(|m, snapshot: &BoundsSnapshot, tx| {
                    assert!(m.painted.get(), "observation preceded paint");
                    m.history.push(snapshot.clone());
                    tx.notify();
                }),
            )
        } else {
            child.into_node()
        }
    }
}

fn setup() -> (AppContext, WindowContext, Entity<Measured>) {
    let mut cx = AppContext::new();
    let w = WindowContext::new(Size::new(240., 100.), 1.);
    let view = cx.new_entity(|tx| Measured {
        child_height: 20.,
        enabled: true,
        color: tx.signal(Color::WHITE),
        painted: Rc::new(Cell::new(false)),
        history: vec![],
    });
    (cx, w, view)
}
fn frame(w: &mut WindowContext, cx: &mut AppContext, view: &Entity<Measured>) -> Scene {
    cx.clear_frame_dirty();
    w.render_root(
        &AnyView::from_view(view.clone()),
        cx,
        &mut MonospaceEstimateMeasurer,
    )
}

#[test]
fn observation_occurs_after_paint_changes_next_frame_and_deduplicates() {
    let (mut cx, mut w, view) = setup();
    let _ = frame(&mut w, &mut cx, &view);
    assert!(cx.needs_redraw());
    assert!(cx.dirty_views().contains(&view.id()));
    for _ in 0..100 {
        let _ = frame(&mut w, &mut cx, &view);
        assert!(!cx.needs_redraw());
    }
    let history = &view.read(&cx).unwrap().history;
    assert_eq!(history.len(), 1);
    let first = &history[0];
    assert_eq!(first.bounds, Rect::new(0., 0., 240., 100.));
    assert_eq!(first.clip, first.bounds);
    assert_eq!(first.children.len(), 3);
    assert_eq!(first.children[0].height, 20.);
    assert_eq!(first.children[1].height, 17.);
    assert_eq!(first.children[1].y, 20.);
    view.update(&mut cx, |m, _| m.child_height = 30.);
    let _ = frame(&mut w, &mut cx, &view);
    let history = &view.read(&cx).unwrap().history;
    assert_eq!(history.len(), 2);
    assert_eq!(history[1].bounds, history[0].bounds);
    assert_eq!(history[1].children[1].y, 30.);
    w.set_viewport(Size::new(240., 100.), 1.25);
    let _ = frame(&mut w, &mut cx, &view);
    cx.set_text_scale(1.2);
    let _ = frame(&mut w, &mut cx, &view);
    let history = &view.read(&cx).unwrap().history;
    assert_eq!(history.len(), 4);
    assert_eq!(history[2].scale_factor, 1.25);
    assert_eq!(history[3].text_scale, 1.2);
}

#[test]
fn wrapper_preserves_layout_and_remount_publishes_again() {
    let (mut cx, mut w, view) = setup();
    let before = frame(&mut w, &mut cx, &view);
    view.update(&mut cx, |m, _| m.enabled = false);
    let after = frame(&mut w, &mut cx, &view);
    assert_eq!(before.commands(), after.commands());
    view.update(&mut cx, |m, _| m.enabled = true);
    let _ = frame(&mut w, &mut cx, &view);
    assert_eq!(view.read(&cx).unwrap().history.len(), 2);
}

#[test]
fn paint_only_does_not_republish_and_window_identity_is_local() {
    let (mut cx, mut w, view) = setup();
    let _ = frame(&mut w, &mut cx, &view);
    let _ = frame(&mut w, &mut cx, &view);
    let frames = w.layout_frames();
    let color = view.read(&cx).unwrap().color.clone();
    assert!(color.set(Color::BLACK, &mut cx));
    let scene = frame(&mut w, &mut cx, &view);
    assert_eq!(frames, w.layout_frames());
    assert!(
        scene
            .commands()
            .iter()
            .any(|c| matches!(c,SceneCommand::FillRect{color,..} if *color==Color::BLACK))
    );
    assert_eq!(view.read(&cx).unwrap().history.len(), 1);
    let mut other = WindowContext::new(w.viewport(), w.scale_factor());
    let _ = frame(&mut other, &mut cx, &view);
    assert_eq!(view.read(&cx).unwrap().history.len(), 2);
    let _ = frame(&mut w, &mut cx, &view);
    assert_eq!(view.read(&cx).unwrap().history.len(), 2);
    w.unmount(&mut cx);
    let _ = frame(&mut w, &mut cx, &view);
    assert_eq!(view.read(&cx).unwrap().history.len(), 3);
}

#[test]
fn same_entity_in_two_columns_has_independent_bounds_and_action_lifetimes() {
    use std::cell::RefCell;
    struct Pane {
        actions: RefCell<Vec<UiAction>>,
        positions: Vec<f32>,
    }
    impl View for Pane {
        fn view(&self, ui: &Ui<Self>) -> Node {
            self.actions.borrow_mut().push(ui.action(|_, _| {}));
            observe_bounds(
                "pane",
                div().w(80.).h(80.),
                ui.action_with(|m, bounds: &BoundsSnapshot, _| {
                    m.positions.push(bounds.bounds.x);
                }),
            )
        }
    }
    struct Split(Entity<Pane>, bool);
    impl View for Split {
        fn view(&self, ui: &Ui<Self>) -> Node {
            let row = div().size_full().flex_row().child(ui.child(&self.0));
            if self.1 {
                row.child(ui.child(&self.0)).into_node()
            } else {
                row.into_node()
            }
        }
    }
    let mut app = AppContext::new();
    let pane = app.new_entity(|_| Pane {
        actions: RefCell::default(),
        positions: Vec::new(),
    });
    let split = app.new_entity(|_| Split(pane.clone(), true));
    let root = AnyView::from_view(split.clone());
    let mut w = WindowContext::new(Size::new(160., 80.), 1.);
    let _ = w.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer);
    let actions = pane.read(&app).unwrap().actions.borrow().clone();
    assert_eq!(pane.read(&app).unwrap().positions, [0., 80.]);
    let _ = w.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer);
    assert_eq!(pane.read(&app).unwrap().positions, [0., 80.]);
    split.update(&mut app, |m, tx| {
        m.1 = false;
        tx.notify();
    });
    let _ = w.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer);
    assert_eq!(actions[0].dispatch(&(), &w, &mut app), Ok(()));
    assert_eq!(
        actions[1].dispatch(&(), &w, &mut app),
        Err(ActionError::Unmounted)
    );
    split.update(&mut app, |m, tx| {
        m.1 = true;
        tx.notify();
    });
    let _ = w.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer);
    assert_eq!(pane.read(&app).unwrap().positions, [0., 80., 80.]);
    assert_eq!(
        actions[1].dispatch(&(), &w, &mut app),
        Err(ActionError::Unmounted)
    );
}
