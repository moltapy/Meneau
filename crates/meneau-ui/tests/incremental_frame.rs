//! INC01-15 exercise the public compatibility API, including zero-edit frames.
use meneau_core::{Color, Damage, FrameReport, Scene, SceneCommand, Size};
use meneau_ui::runtime::*;
use std::{cell::Cell, rc::Rc};

struct Panel {
    renders: Rc<Cell<usize>>,
    build: Box<dyn Fn() -> Div>,
}
impl View for Panel {
    fn view(&self, _: &Ui<Self>) -> Node {
        self.renders.set(self.renders.get() + 1);
        (self.build)().into_node()
    }
}
struct Fixture {
    root: AnyView,
    w: WindowContext,
    renders: Rc<Cell<usize>>,
}
impl Fixture {
    fn new(cx: &mut AppContext, build: impl Fn() -> Div + 'static) -> Self {
        let renders = Rc::new(Cell::new(0));
        let root = AnyView::from_view(cx.new_entity(|_| Panel {
            renders: renders.clone(),
            build: Box::new(build),
        }));
        let w = WindowContext::new(Size::new(128., 10020.), 1.);
        Self { root, w, renders }
    }
    fn render(&mut self, cx: &mut AppContext) -> Scene {
        cx.clear_frame_dirty();
        self.w
            .render_root(&self.root, cx, &mut MonospaceEstimateMeasurer)
    }
    fn update(&mut self, cx: &mut AppContext, edits: u64) -> Scene {
        let scene = self.render(cx);
        let report = self.w.last_frame_report().unwrap();
        check(report, edits);
        assert_eq!(self.renders.get(), 1);
        assert_eq!(self.w.layout_frames(), 1);
        scene
    }
}
fn check(r: &FrameReport, edits: u64) {
    assert_eq!(r.views_rebuilt, 0);
    assert_eq!(r.layout_passes, 0);
    assert_eq!(r.nodes_laid_out, 0);
    assert_eq!(r.text_lines_shaped, 0);
    assert_eq!(r.scene_bytes_copied, 0);
    assert_eq!(r.full_scene_clones, 0);
    assert_eq!(r.fallback, None);
    assert_eq!(r.paint_slots_changed, edits);
    assert_eq!(r.damage == Damage::None, edits == 0);
}
fn check_color(scene: &Scene, expected: Color) {
    assert!(
        scene
            .iter_commands()
            .any(|cmd| matches!(cmd,SceneCommand::FillRect{color,..} if *color==expected))
    );
}
#[test]
fn direct_and_memo_all_properties_100_frames() {
    for derived in [false, true] {
        let mut app = AppContext::new();
        let c = app.signal(Color::BLACK);
        let a = app.signal(0.);
        let color = c.clone();
        let alpha = a.clone();
        let (color, alpha): (Reactive<Color>, Reactive<f32>) = if derived {
            (
                app.memo(move |cx| color.get(cx).unwrap()).into(),
                app.memo(move |cx| alpha.get(cx).unwrap()).into(),
            )
        } else {
            (color.into(), alpha.into())
        };
        let mut f = Fixture::new(&mut app, move || {
            div()
                .size_full()
                .bg(color.clone())
                .border(1., Color::WHITE)
                .border_color(color.clone())
                .opacity(alpha.clone())
        });
        let before = f.render(&mut app);
        let _ = before.commands();
        let edits = app.new_entity(|_| ());
        for n in 1..=100 {
            let expected = Color::rgb(n, 2, 3);
            let opacity = n as f32 / 100.;
            edits.update(&mut app, |_, tx| {
                c.set(expected, tx.app());
                a.set(opacity, tx.app());
            });
            let scene = f.update(&mut app, 3);
            check_color(&scene, expected);
            assert!(scene.iter_commands().any(
                |cmd| matches!(cmd,SceneCommand::StrokeEdgesRect{color,..} if *color==expected)
            ));
            assert!(
                scene
                    .iter_commands()
                    .any(|cmd| matches!(cmd,SceneCommand::PushOpacity{alpha} if *alpha==opacity))
            );
            check_color(&before, Color::BLACK);
        }
    }
}
#[test]
fn same_value_write_and_transaction_restore_are_no_ops() {
    let mut app = AppContext::new();
    let c = app.signal(Color::BLACK);
    let bg = c.clone();
    let mut f = Fixture::new(&mut app, move || div().size_full().bg(bg.clone()));
    let _ = f.render(&mut app);
    assert!(!c.set(Color::BLACK, &mut app));
    check_color(&f.update(&mut app, 0), Color::BLACK);
    let tx = app.new_entity(|_| ());
    tx.update(&mut app, |_, tx| {
        c.set(Color::WHITE, tx.app());
        c.set(Color::BLACK, tx.app());
    });
    check_color(&f.update(&mut app, 0), Color::BLACK);
    let unrelated = app.signal(false);
    unrelated.set(true, &mut app);
    check_color(&f.update(&mut app, 0), Color::BLACK);
}

#[test]
fn triple_memo_diamond_switches_equal_branches() {
    let mut app = AppContext::new();
    let switch = app.signal(false);
    let left = app.signal(0u8);
    let right = app.signal(0u8);
    let (flag, l, r) = (switch.clone(), left.clone(), right.clone());
    let branch = app.memo(move |cx| {
        if flag.get(cx).unwrap() {
            r.get(cx).unwrap()
        } else {
            l.get(cx).unwrap()
        }
    });
    let other = branch.clone();
    let a = app.memo(move |cx| branch.get(cx).unwrap() + 1);
    let b = app.memo(move |cx| other.get(cx).unwrap() + 2);
    let color = app.memo(move |cx| Color::rgb(a.get(cx).unwrap(), b.get(cx).unwrap(), 0));
    let mut f = Fixture::new(&mut app, move || div().size_full().bg(color.clone()));
    let _ = f.render(&mut app);
    switch.set(true, &mut app);
    check_color(&f.update(&mut app, 0), Color::rgb(1, 2, 0));
    left.set(4, &mut app);
    check_color(&f.update(&mut app, 0), Color::rgb(1, 2, 0));
    for n in 1..=100 {
        right.set(n, &mut app);
        check_color(&f.update(&mut app, 1), Color::rgb(n + 1, n + 2, 0));
    }
}

#[test]
fn ten_thousand_nodes_one_changed_leaf() {
    let (nodes, updates): (usize, u8) = if cfg!(miri) { (64, 8) } else { (10_000, 100) };
    let mut app = AppContext::new();
    let c = app.signal(Color::BLACK);
    let color = c.clone();
    let mut f = Fixture::new(&mut app, move || {
        let mut root = div()
            .size_full()
            .child(div().w(10.).h(1.).bg(color.clone()));
        for _ in 1..nodes {
            root = root.child(div().w(10.).h(1.).bg(Color::BLACK));
        }
        root
    });
    let before = f.render(&mut app);
    assert_eq!(before.len(), nodes);
    assert!(f.w.last_frame_report().unwrap().nodes_laid_out >= nodes as u64);
    for n in 1..=updates {
        let expected = Color::rgb(n, 0, 0);
        c.set(expected, &mut app);
        let scene = f.update(&mut app, 1);
        check_color(&scene, expected);
        assert_eq!(scene.len(), nodes);
    }
}

#[test]
fn selectable_text_does_not_schedule_another_manual_frame() {
    let mut app = AppContext::new();
    let selection = app.new_entity(TextSelectionModel::new);
    let mut f = Fixture::new(&mut app, move || {
        div()
            .size_full()
            .child(text("selectable").selectable(&selection))
            .child(rich_text().push_str("rich").selectable(&selection))
    });
    let _ = f.render(&mut app);
    for _ in 0..10 {
        let _ = f.update(&mut app, 0);
    }
}
