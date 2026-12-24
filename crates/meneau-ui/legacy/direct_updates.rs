#[test]
fn g18_direct_updates_preserve_click_listeners_and_match_pixels() {
    use meneau_core::{
        ClickCount, DevicePixels, DevicePoint, InputEvent, PointerButton, PointerContact,
        PointerEvent, PointerId,
    };
    use meneau_ui::runtime::{
        AnyView, AppContext, IntoNode, Node, Signal, Ui, View, WindowContext, div,
    };
    use std::{cell::Cell, rc::Rc};
    struct Bound {
        alpha: Signal<f32>,
        bg: Signal<Color>,
        clicks: Rc<Cell<u32>>,
    }
    impl View for Bound {
        fn view(&self, ui: &Ui<Self>) -> Node {
            div()
                .size_full()
                .opacity(self.alpha.clone())
                .bg(self.bg.clone())
                .border(2., RED)
                .border_color(self.bg.clone())
                .on_activate(ui.action(|this, _| this.clicks.set(this.clicks.get() + 1)))
                .into_node()
        }
    }
    let mut cx = AppContext::new();
    let mut win = WindowContext::new(Size::new(40., 40.), 1.);
    let alpha = cx.signal(1f32);
    let bg = cx.signal(Color::TRANSPARENT);
    let clicks = Rc::new(Cell::new(0));
    let root = AnyView::from_view(cx.new_entity(|_| Bound {
        alpha: alpha.clone(),
        bg: bg.clone(),
        clicks: clicks.clone(),
    }));
    let mut fonts = CosmicTextEngine::new();
    let mut cpu = CpuRenderer::new(40, 40).unwrap();
    let _ = win.render_root(&root, &mut cx, &mut fonts);
    for (value, color, expected) in [(0.5, RED, [255, 0, 0, 128]), (1., BLUE, [0, 0, 255, 255])] {
        alpha.set(value, &mut cx);
        bg.set(color, &mut cx);
        cx.clear_frame_dirty();
        let scene = win.render_root(&root, &mut cx, &mut fonts);
        let image = cpu.render(&scene, &mut fonts).unwrap();
        for x in [1, 20] {
            assert_eq!(
                image.pixel_at(DevicePoint(DevicePixels(x), DevicePixels(20))),
                Some(expected)
            );
        }
    }
    assert_eq!(win.layout_frames(), 1);
    let position = Point::new(20., 20.);
    for pointer in [
        PointerEvent::Pressed {
            position,
            pointer_id: PointerId::MOUSE,
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: PointerContact::NONE,
        },
        PointerEvent::Released {
            position,
            pointer_id: PointerId::MOUSE,
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: PointerContact::NONE,
        },
    ] {
        win.dispatch_input(InputEvent::Pointer(pointer), &mut cx);
    }
    assert_eq!(clicks.get(), 1);
}
