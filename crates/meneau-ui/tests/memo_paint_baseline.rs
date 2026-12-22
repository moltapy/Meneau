//! The frozen M0 inputs and output checks with M2's incremental work budget.

use meneau_core::{Color, Scene, SceneCommand, Size, px};
use meneau_ui::runtime::{
    AnyView, AppContext, Div, Entity, IntoNode, MonospaceEstimateMeasurer, Node, Reactive,
    SharedString, Ui, View, WindowContext, div, text,
};

struct Parent {
    build: Box<dyn Fn() -> Div>,
    renders: std::cell::Cell<usize>,
}

impl View for Parent {
    fn view(&self, _: &Ui<Self>) -> Node {
        self.renders.set(self.renders.get() + 1);
        (self.build)().into_node()
    }
}

struct Fixture {
    cx: AppContext,
    window: WindowContext,
    view: Entity<Parent>,
    root: AnyView,
}

impl Fixture {
    fn new(mut cx: AppContext, build: impl Fn() -> Div + 'static) -> Self {
        let view = cx.new_entity(|_| Parent {
            build: Box::new(build),
            renders: std::cell::Cell::new(0),
        });
        Self {
            cx,
            window: WindowContext::new(Size::new(240., 160.), 1.),
            root: AnyView::from_view(view.clone()),
            view,
        }
    }

    fn frame(&mut self, expected: usize) -> Scene {
        self.cx.clear_frame_dirty();
        let scene =
            self.window
                .render_root(&self.root, &mut self.cx, &mut MonospaceEstimateMeasurer);
        let renders = self.view.read(&self.cx).unwrap().renders.get();
        let layouts = self.window.layout_frames();
        println!("renders={renders} layouts={layouts} {:?}", scene.commands());
        assert_eq!(renders, expected);
        assert_eq!(layouts, expected as u64);
        scene
    }
}

fn fill(scene: &Scene, expected: Color) {
    assert!(
        scene.commands().iter().any(|cmd| matches!(cmd,
            SceneCommand::FillRect { color, .. } if *color == expected
        )),
        "missing fill {expected:?}"
    );
}

fn border(scene: &Scene, expected: Color) {
    assert!(scene.commands().iter().any(|cmd| matches!(cmd,
        SceneCommand::StrokeEdgesRect { color, widths, .. } if *color == expected && !widths.is_zero()
    )), "missing border {expected:?}");
}

fn color(step: u8) -> Color {
    Color::rgb(step, 42, 80)
}

fn background(derived: bool, updates: u8) {
    let mut cx = AppContext::new();
    let source = cx.signal(color(0));
    let input = source.clone();
    let binding: Reactive<Color> = if derived {
        cx.memo(move |cx| input.get(cx).unwrap()).into()
    } else {
        input.into()
    };
    let mut fixture = Fixture::new(cx, move || div().size_full().bg(binding.clone()));
    fill(&fixture.frame(1), color(0));
    for step in 1..=updates {
        assert!(source.set(color(step), &mut fixture.cx));
        assert!(fixture.cx.needs_redraw());
        let expected = 1;
        fill(&fixture.frame(expected), color(step));
    }
}

#[test]
fn signal_bg() {
    background(false, 1);
}

#[test]
fn memo_bg() {
    background(true, 1);
}

#[test]
fn signal_bg_100_updates() {
    background(false, 100);
}

#[test]
fn memo_bg_100_updates() {
    background(true, 100);
}

fn border_update(derived: bool) {
    let mut cx = AppContext::new();
    let source = cx.signal(Color::WHITE);
    let input = source.clone();
    let binding: Reactive<Color> = if derived {
        cx.memo(move |cx| input.get(cx).unwrap()).signal().into()
    } else {
        input.into()
    };
    let mut fixture = Fixture::new(cx, move || {
        div()
            .size_full()
            .border(1., Color::BLACK)
            .border_color(binding.clone())
    });
    border(&fixture.frame(1), Color::WHITE);
    assert!(source.set(Color::BLACK, &mut fixture.cx));
    border(&fixture.frame(1), Color::BLACK);
}

#[test]
fn signal_border_color() {
    border_update(false);
}

#[test]
fn memo_border_color() {
    border_update(true);
}

fn opacity_update(derived: bool) {
    let mut cx = AppContext::new();
    let source = cx.signal(0.5f32);
    let input = source.clone();
    let binding: Reactive<f32> = if derived {
        cx.memo(move |cx| input.get(cx).unwrap()).into()
    } else {
        input.into()
    };
    let mut fixture = Fixture::new(cx, move || {
        div().size_full().bg(Color::WHITE).opacity(binding.clone())
    });
    let check = |scene: Scene, expected| {
        assert!(scene.commands().iter().any(|cmd| matches!(cmd,
            SceneCommand::PushOpacity { alpha } if *alpha == expected
        )));
    };
    check(fixture.frame(1), 0.5);
    assert!(source.set(0.25, &mut fixture.cx));
    check(fixture.frame(1), 0.25);
}

#[test]
fn signal_opacity() {
    opacity_update(false);
}

#[test]
fn memo_opacity() {
    opacity_update(true);
}

#[test]
fn one_signal_updates_both_fill_and_border() {
    let mut cx = AppContext::new();
    let source = cx.signal(Color::WHITE);
    let input = source.clone();
    let mut fixture = Fixture::new(cx, move || {
        div()
            .size_full()
            .rounded_corners([1., 2., 3., 4.])
            .bg(input.clone())
            .border(2., Color::WHITE)
            .border_color(input.clone())
    });
    let check = |scene: Scene, expected| {
        assert!(scene.commands().iter().any(|cmd| matches!(cmd,
            SceneCommand::FillCornersRect { color, .. } if *color == expected
        )));
        border(&scene, expected);
    };
    check(fixture.frame(1), Color::WHITE);
    assert!(source.set(Color::BLACK, &mut fixture.cx));
    check(fixture.frame(1), Color::BLACK);
}

#[test]
fn memo_chain() {
    let mut cx = AppContext::new();
    let source = cx.signal(2u8);
    let input = source.clone();
    let twice = cx.memo(move |cx| input.get(cx).unwrap() * 2);
    let output = cx.memo(move |cx| color(twice.get(cx).unwrap() + 1));
    let mut fixture = Fixture::new(cx, move || div().size_full().bg(output.signal()));
    fill(&fixture.frame(1), color(5));
    assert!(source.set(5, &mut fixture.cx));
    fill(&fixture.frame(1), color(11));
}

#[test]
fn memo_diamond() {
    let mut cx = AppContext::new();
    let source = cx.signal(2u8);
    let left = source.clone();
    let right = source.clone();
    let twice = cx.memo(move |cx| left.get(cx).unwrap() * 2);
    let plus = cx.memo(move |cx| right.get(cx).unwrap() + 1);
    let output = cx.memo(move |cx| color(twice.get(cx).unwrap() + plus.get(cx).unwrap()));
    let mut fixture = Fixture::new(cx, move || div().size_full().bg(output.signal()));
    fill(&fixture.frame(1), color(7));
    assert!(source.set(5, &mut fixture.cx));
    fill(&fixture.frame(1), color(16));
}

#[test]
fn memo_equal_output() {
    let mut cx = AppContext::new();
    let source = cx.signal(2u8);
    let input = source.clone();
    let parity = cx.memo(move |cx| color(input.get(cx).unwrap() % 2));
    let binding = parity.signal();
    let mut fixture = Fixture::new(cx, move || div().size_full().bg(binding.clone()));
    fill(&fixture.frame(1), color(0));
    assert!(source.set(4, &mut fixture.cx));
    assert!(!fixture.cx.dirty_signals().contains(&parity.signal().id()));
    fill(&fixture.frame(1), color(0));
}

#[test]
fn signal_equal_write_requests_no_frame() {
    let mut cx = AppContext::new();
    let source = cx.signal(Color::WHITE);
    let input = source.clone();
    let mut fixture = Fixture::new(cx, move || div().size_full().bg(input.clone()));
    fill(&fixture.frame(1), Color::WHITE);
    assert!(!source.set(Color::WHITE, &mut fixture.cx));
    assert!(!fixture.cx.needs_redraw());
    assert!(fixture.cx.dirty_signals().is_empty());
    assert_eq!(fixture.view.read(&fixture.cx).unwrap().renders.get(), 1);
    assert_eq!(fixture.window.layout_frames(), 1);
}

#[test]
fn text_binding() {
    let mut cx = AppContext::new();
    let source = cx.signal(SharedString::from("before"));
    let input = source.clone();
    let mut fixture = Fixture::new(cx, move || div().size_full().child(text(input.clone())));
    let check = |scene: Scene, expected: &str| {
        let run = scene
            .commands()
            .iter()
            .find_map(|cmd| match cmd {
                SceneCommand::Text { text } => scene.text(*text),
                _ => None,
            })
            .unwrap();
        println!("text={}", run.text);
        assert_eq!(run.text.as_ref(), expected);
    };
    check(fixture.frame(1), "before");
    assert!(source.set("after".into(), &mut fixture.cx));
    check(fixture.frame(2), "after");
}

fn geometry(scene: &Scene, w: f32, h: f32, expected: Color) {
    assert!(scene.commands().iter().any(|cmd| matches!(cmd,
        SceneCommand::FillRect { rect, color, .. }
            if rect.width == w && rect.height == h && *color == expected
    )));
}

fn dimensions(change_width: bool) {
    let mut cx = AppContext::new();
    let source = cx.signal(px(60.));
    let input = source.clone();
    let mut fixture = Fixture::new(cx, move || {
        let child = if change_width {
            div().w(input.clone()).h(60.)
        } else {
            div().w(60.).h(input.clone())
        };
        div().size_full().child(child.bg(Color::WHITE))
    });
    geometry(&fixture.frame(1), 60., 60., Color::WHITE);
    assert!(source.set(px(80.), &mut fixture.cx));
    let (w, h) = if change_width { (80., 60.) } else { (60., 80.) };
    geometry(&fixture.frame(2), w, h, Color::WHITE);
}

#[test]
fn width_binding() {
    dimensions(true);
}

#[test]
fn height_binding() {
    dimensions(false);
}

#[test]
fn simultaneous_layout_and_paint() {
    let mut cx = AppContext::new();
    let width = cx.signal(px(60.));
    let background = cx.signal(Color::BLACK);
    let w = width.clone();
    let bg = background.clone();
    let mut fixture = Fixture::new(cx, move || {
        div()
            .size_full()
            .child(div().w(w.clone()).h(40.).bg(bg.clone()))
    });
    geometry(&fixture.frame(1), 60., 40., Color::BLACK);
    assert!(background.set(Color::WHITE, &mut fixture.cx));
    assert!(width.set(px(80.), &mut fixture.cx));
    geometry(&fixture.frame(2), 80., 40., Color::WHITE);
}
