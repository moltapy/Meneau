//! Compile and exercise the public widget surface from a consumer crate.
use meneau::core::{Color, Element, LayoutNode, Rect, Scene, SceneCommand, Size};
use meneau::prelude::*;
use meneau::runtime::UiElement;

struct Swatch;
impl UiElement for Swatch {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn request_layout(&mut self, _: &mut WindowContext, _: &mut AppContext) -> (Element, ()) {
        (Element::container().size(16., 16.), ())
    }
    fn prepaint(
        &mut self,
        _: Rect,
        _: &LayoutNode,
        _: &mut (),
        _: &mut WindowContext,
        _: &mut AppContext,
    ) {
    }
    fn paint(
        &mut self,
        rect: Rect,
        _: &LayoutNode,
        _: &mut (),
        _: &mut (),
        _: &mut WindowContext,
        _: &mut AppContext,
        scene: &mut Scene,
    ) {
        scene.push(SceneCommand::FillRect {
            rect,
            color: Color::BLACK,
            radius: [0.; 2],
        });
    }
}

struct Panel;
impl View for Panel {
    fn view(&self, ui: &Ui<Self>) -> Node {
        div()
            .on_activate(ui.action(|_, _| {}))
            .child(Swatch)
            .into_node()
    }
}

#[test]
fn custom_leaf_inside_interactive_div() {
    let mut app = AppContext::new();
    let root = AnyView::from_view(app.new_entity(|_| Panel));
    let mut win = WindowContext::new(Size::new(32., 32.), 1.);
    let scene = win.render_root(
        &root,
        &mut app,
        &mut meneau::runtime::MonospaceEstimateMeasurer,
    );
    assert_eq!(scene.len(), 1);
}

#[test]
fn read_only_bindings_follow_the_source() {
    let mut app = AppContext::new();
    let input = app.signal(2);
    let source = input.clone();
    let memo = app.memo(move |cx| source.get(cx).unwrap_or_default() * 3);
    let handle: ReadSignal<i32> = memo.signal();
    let bindings: [Reactive<i32>; 2] = [handle.clone().into(), memo.into()];
    input.set(4, &mut app);
    app.flush_effects();
    assert_eq!(handle.get(&app), Some(12));
    for binding in bindings {
        assert_eq!(binding.signal_id(), Some(handle.id()));
        assert_eq!(binding.resolve(&app, 0), 12);
    }
}
