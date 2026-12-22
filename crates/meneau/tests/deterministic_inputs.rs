#![cfg(feature = "ui-testing")]
use meneau::{
    prelude::*,
    testing::{TestOptions, TestSession},
};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, Mutex},
    time::Duration,
};

struct Editor(FocusId, Rc<RefCell<Vec<String>>>);
impl View for Editor {
    fn view(&self, ui: &Ui<Self>) -> Node {
        div()
            .size_full()
            .track_focus(self.0)
            .on_key_down(ui.action_with(|this, event: &KeyDownEvent, _| {
                this.1.borrow_mut().push(format!("{:?}", event.key))
            }))
            .on_ime(ui.action_with(|this, event: &ImeUpdate, _| {
                if let ImeUpdate::Commit(value) = event {
                    this.1.borrow_mut().push(value.clone())
                }
            }))
            .child(text("你好, Meneau").color(Color::WHITE))
            .into_node()
    }
}

#[test]
fn keyboard_ime_and_fixed_glyph_pixels_replay() {
    let run = || {
        let mut s =
            TestSession::with_options(TestOptions::new().with_viewport(Size::new(140., 50.)))
                .unwrap();
        let focus = FocusId::new();
        let log = Rc::new(RefCell::new(vec![]));
        let id = s.mount(Editor(focus, log.clone())).unwrap();
        s.focus(id, focus).unwrap();
        s.pump(id).unwrap();
        s.dispatch(
            id,
            InputEvent::Key {
                key: InputKey::Home,
                modifiers: Modifiers::NONE,
                state: KeyState::Pressed,
                repeat: false,
            },
        )
        .unwrap();
        for event in [
            ImeUpdate::Enabled,
            ImeUpdate::Preedit {
                text: "ni".into(),
                cursor: None,
            },
            ImeUpdate::Commit("你".into()),
            ImeUpdate::Disabled,
        ] {
            s.ime(id, event).unwrap();
        }
        assert_eq!(*log.borrow(), ["Home", "你"]);
        s.pump(id).unwrap();
        let image = s.snapshot(id).unwrap();
        let decoder = png::Decoder::new(std::io::Cursor::new(image.png()));
        let mut reader = decoder.read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut pixels).unwrap();
        assert!(pixels.as_chunks::<4>().0.iter().any(|p| p[3] > 0));
        image.png().to_owned()
    };
    assert_eq!(run(), run());
}

#[test]
fn controlled_background_order_and_virtual_time() {
    let mut s = TestSession::new().unwrap();
    let start = s.update(|cx| cx.now());
    s.advance(Duration::from_secs(77));
    assert_eq!(s.update(|cx| cx.now()), start + Duration::from_secs(77));
    let order = Arc::new(Mutex::new(vec![]));
    let _tasks = [1, 2].map(|n| {
        let out = order.clone();
        s.update(|app| {
            app.spawn_background(TaskScope::App, move |_| out.lock().unwrap().push(n))
                .unwrap()
        })
    });
    assert_eq!(s.pending_background(), 2);
    assert!(s.complete_background(1));
    assert!(s.complete_background(0));
    assert_eq!(*order.lock().unwrap(), [2, 1]);
}
