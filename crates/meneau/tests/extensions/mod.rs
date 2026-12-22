use meneau::prelude::*;
mod column_anchor;
mod measured;
mod mini_glyph;
mod model3d;
mod preview;
mod terminal;

struct Harness<V: View> {
    app: AppContext,
    window: WindowContext,
    model: Entity<V>,
}

impl<V: View> Harness<V> {
    fn new(size: Size, dpi: f32, build: impl FnOnce(&mut AppContext) -> V) -> Self {
        let mut app = AppContext::new();
        let model = build(&mut app);
        let model = app.new_entity(|_| model);
        Self {
            app,
            window: WindowContext::new(size, dpi),
            model,
        }
    }
    fn read(&self) -> &V {
        self.model.read(&self.app).unwrap()
    }
    fn change(&mut self, update: impl FnOnce(&mut V)) {
        self.model
            .update(&mut self.app, |m, cx| {
                update(m);
                cx.notify();
            })
            .unwrap();
    }
    fn frame(&mut self) -> Scene {
        self.app.clear_frame_dirty();
        self.window.render_root(
            &AnyView::from_view(self.model.clone()),
            &mut self.app,
            &mut meneau::runtime::MonospaceEstimateMeasurer,
        )
    }
    fn input(&mut self, event: InputEvent) {
        self.window.dispatch_input(event, &mut self.app);
    }
    fn button(&mut self, button: PointerButton, position: Point, pressed: bool) {
        let pointer_id = PointerId::MOUSE;
        let click_count = ClickCount::SINGLE;
        self.input(InputEvent::Pointer(if pressed {
            PointerEvent::Pressed {
                pointer_id,
                button,
                position,
                click_count,
                contact: Default::default(),
            }
        } else {
            PointerEvent::Released {
                pointer_id,
                button,
                position,
                click_count,
                contact: Default::default(),
            }
        }));
    }
    fn motion(&mut self, position: Point) {
        self.input(InputEvent::Pointer(PointerEvent::Moved {
            pointer_id: PointerId::MOUSE,
            position,
            contact: Default::default(),
        }));
    }
    fn escape(&mut self) {
        self.input(InputEvent::Key {
            key: InputKey::Escape,
            state: KeyState::Pressed,
            modifiers: Modifiers::NONE,
            repeat: false,
        });
    }
}
