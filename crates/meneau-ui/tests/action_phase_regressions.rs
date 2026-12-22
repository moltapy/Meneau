//! Transaction capabilities must reflect the actual dispatch phase and focus scope.
use meneau_core::{
    Accessibility, AccessibilityRole, ClickCount, InputEvent, InputKey, KeyState, Modifiers, Point,
    PointerButton, PointerEvent, PointerId, Size,
};
use meneau_ui::runtime::*;

fn key(w: &mut WindowContext, cx: &mut AppContext, key: InputKey) {
    w.dispatch_input(
        InputEvent::Key {
            key,
            state: KeyState::Pressed,
            modifiers: Modifiers::NONE,
            repeat: false,
        },
        cx,
    );
}
fn press(w: &mut WindowContext, cx: &mut AppContext) {
    let position = Point::new(8., 8.);
    let button = PointerButton::Left;
    let pointer_id = PointerId::MOUSE;
    let click_count = ClickCount::SINGLE;
    w.dispatch_input(
        InputEvent::Pointer(PointerEvent::Pressed {
            position,
            button,
            pointer_id,
            click_count,
            contact: Default::default(),
        }),
        cx,
    );
    w.dispatch_input(
        InputEvent::Pointer(PointerEvent::Released {
            position,
            button,
            pointer_id,
            click_count,
            contact: Default::default(),
        }),
        cx,
    );
}
fn mount<V: View>(w: &mut WindowContext, cx: &mut AppContext, e: &Entity<V>) {
    let _ = w.render_root(
        &AnyView::from_view(e.clone()),
        cx,
        &mut MonospaceEstimateMeasurer,
    );
}
fn window() -> WindowContext {
    WindowContext::new(Size::new(160., 120.), 1.)
}

#[derive(Default)]
struct Dialog {
    depth: u8,
    focus: FocusId,
    outer: FocusId,
    inner: FocusId,
    first: FocusId,
    second: FocusId,
    result: Option<Result<(), ActionError>>,
}
impl View for Dialog {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let mut base = div().size_full().track_focus(self.focus);
        if self.depth > 0 {
            let mut dialog = div()
                .size_full()
                .track_focus(self.outer)
                .accessibility(Accessibility::new(AccessibilityRole::Dialog).modal(true))
                .child(div().h(30.).track_focus(self.first))
                .child(div().h(30.).track_focus(self.second))
                .on_key_down_capture(ui.action_with(|m, key: &KeyDownEvent, tx| {
                    if key.key == InputKey::Escape {
                        m.result = Some(tx.focus(m.outer));
                    }
                }));
            if self.depth > 1 {
                dialog = dialog.child(
                    div()
                        .h(30.)
                        .track_focus(self.inner)
                        .accessibility(Accessibility::new(AccessibilityRole::Dialog).modal(true))
                        .on_key_down_capture(ui.action_with(|m, key: &KeyDownEvent, tx| {
                            if key.key == InputKey::Escape {
                                m.result = Some(tx.focus(m.outer));
                            }
                        })),
                );
            }
            base = base.child(dialog);
        }
        base.into_node()
    }
}

#[test]
fn modal_root_focus_report_matches_state() {
    let mut app = AppContext::new();
    let mut w = window();
    let model = app.new_entity(|_| Dialog::default());
    let depth = |w: &mut WindowContext, app: &mut AppContext, n| {
        model.update(app, |m, tx| {
            m.depth = n;
            m.result = None;
            tx.notify();
        });
        mount(w, app, &model);
    };
    mount(&mut w, &mut app, &model);
    w.focus(model.read(&app).unwrap().focus);
    depth(&mut w, &mut app, 1);
    assert!(w.is_focused(model.read(&app).unwrap().first));
    key(&mut w, &mut app, InputKey::Escape);
    assert_eq!(model.read(&app).unwrap().result, Some(Ok(())));
    assert!(w.is_focused(model.read(&app).unwrap().outer));
    mount(&mut w, &mut app, &model);
    assert!(w.is_focused(model.read(&app).unwrap().outer));
    key(&mut w, &mut app, InputKey::Tab);
    assert!(w.is_focused(model.read(&app).unwrap().first));
    key(&mut w, &mut app, InputKey::Tab);
    assert!(w.is_focused(model.read(&app).unwrap().second));
    depth(&mut w, &mut app, 2);
    key(&mut w, &mut app, InputKey::Escape);
    assert_eq!(
        model.read(&app).unwrap().result,
        Some(Err(ActionError::InvalidFocusOwner))
    );
    assert!(w.is_focused(model.read(&app).unwrap().inner));
    depth(&mut w, &mut app, 1);
    assert!(w.is_focused(model.read(&app).unwrap().second));
    depth(&mut w, &mut app, 0);
    assert!(w.is_focused(model.read(&app).unwrap().focus));
}

#[test]
fn modal_root_focus_survives_next_frame() {
    let mut app = AppContext::new();
    let mut w = window();
    let model = app.new_entity(|_| Dialog {
        depth: 1,
        ..Dialog::default()
    });
    mount(&mut w, &mut app, &model);
    key(&mut w, &mut app, InputKey::Escape);
    assert!(w.is_focused(model.read(&app).unwrap().outer));
    mount(&mut w, &mut app, &model);
    assert!(w.is_focused(model.read(&app).unwrap().outer));
}

#[test]
fn modal_root_preserves_tab_order() {
    let mut app = AppContext::new();
    let mut w = window();
    let model = app.new_entity(|_| Dialog {
        depth: 1,
        ..Dialog::default()
    });
    mount(&mut w, &mut app, &model);
    key(&mut w, &mut app, InputKey::Escape);
    key(&mut w, &mut app, InputKey::Tab);
    assert!(w.is_focused(model.read(&app).unwrap().first));
    key(&mut w, &mut app, InputKey::Tab);
    assert!(w.is_focused(model.read(&app).unwrap().second));
}

#[test]
fn modal_focus_restores_on_dismiss() {
    let mut app = AppContext::new();
    let mut w = window();
    let model = app.new_entity(|_| Dialog::default());
    mount(&mut w, &mut app, &model);
    w.focus(model.read(&app).unwrap().focus);
    model.update(&mut app, |m, tx| {
        m.depth = 1;
        tx.notify();
    });
    mount(&mut w, &mut app, &model);
    assert!(w.is_focused(model.read(&app).unwrap().first));
    model.update(&mut app, |m, tx| {
        m.depth = 0;
        tx.notify();
    });
    mount(&mut w, &mut app, &model);
    assert!(w.is_focused(model.read(&app).unwrap().focus));
}

#[test]
fn key_capture_prevents_default() {
    let mut app = AppContext::new();
    let mut w = window();
    let child = app.new_entity(|_| 0usize);
    let model = app.new_entity(|_| Phases {
        child: child.clone(),
        first: FocusId::new(),
        other: FocusId::new(),
        calls: 0,
    });
    mount(&mut w, &mut app, &model);
    w.focus(model.read(&app).unwrap().first);
    key(&mut w, &mut app, InputKey::Tab);
    assert_eq!(child.read(&app), Some(&1));
    assert!(w.is_focused(model.read(&app).unwrap().first));
}

struct Phases {
    child: Entity<usize>,
    first: FocusId,
    other: FocusId,
    calls: usize,
}
impl View for Phases {
    fn view(&self, ui: &Ui<Self>) -> Node {
        div()
            .size_full()
            .on_activate(ui.action(|m, tx| {
                m.calls += 1;
                assert_eq!(tx.prevent_default(), Err(ActionError::InvalidPhase));
            }))
            .child(
                div()
                    .h(40.)
                    .track_focus(self.first)
                    .on_click(ui.action_with(|m, _, tx| {
                        m.calls += 1;
                        assert_eq!(tx.prevent_default(), Err(ActionError::InvalidPhase));
                        tx.update(&m.child, |value, nested| {
                            *value += 1;
                            assert_eq!(nested.prevent_default(), Err(ActionError::InvalidPhase));
                        })
                        .unwrap();
                    }))
                    .on_key_down_capture(ui.action_with(|m, key: &KeyDownEvent, tx| {
                        if key.key == InputKey::Tab {
                            tx.update(&m.child, |value, nested| {
                                *value += 1;
                                nested.prevent_default().unwrap();
                            })
                            .unwrap();
                        }
                    })),
            )
            .child(div().h(40.).track_focus(self.other))
            .into_node()
    }
}
#[test]
fn click_prevent_default_should_be_invalid_phase() {
    let mut app = AppContext::new();
    let mut w = window();
    let child = app.new_entity(|_| 0usize);
    let model = app.new_entity(|_| Phases {
        child: child.clone(),
        first: FocusId::new(),
        other: FocusId::new(),
        calls: 0,
    });
    mount(&mut w, &mut app, &model);
    press(&mut w, &mut app);
    assert_eq!(model.read(&app).unwrap().calls, 2);
    key(&mut w, &mut app, InputKey::Tab);
    assert_eq!(child.read(&app), Some(&2));
    assert!(w.is_focused(model.read(&app).unwrap().first));
}

struct Pad(FocusId, UiAction<SurfaceEvent>);
impl Surface for Pad {
    type State = ();
    type Prepared = ();
    fn prepare(&self, _: &mut (), cx: &mut SurfaceContext<'_>) -> Result<(), SurfaceError> {
        cx.register_region(
            HitRegion::new("pad", cx.bounds())
                .focus(self.0)
                .on_input(self.1.clone()),
        )
    }
    fn draw(&self, _: &(), _: &mut Painter<'_>) -> Result<(), SurfaceError> {
        Ok(())
    }
}
#[derive(Default)]
struct PadView(FocusId, usize);
impl View for PadView {
    fn view(&self, ui: &Ui<Self>) -> Node {
        surface(
            "surface",
            Pad(
                self.0,
                ui.action_with(|m, ev, tx| match ev {
                    SurfaceEvent::PointerDown(_) => {
                        tx.prevent_default().unwrap();
                        m.1 += 1;
                    }
                    SurfaceEvent::PointerUp(_) | SurfaceEvent::Click(_) => {
                        assert_eq!(tx.prevent_default(), Err(ActionError::InvalidPhase));
                        m.1 += 1;
                    }
                    _ => {}
                }),
            ),
        )
        .size(Size::new(80., 80.))
        .into_node()
    }
}
#[test]
fn pointer_down_prevents_focus_transfer() {
    let mut app = AppContext::new();
    let mut w = window();
    let model = app.new_entity(|_| PadView::default());
    mount(&mut w, &mut app, &model);
    press(&mut w, &mut app);
    assert_eq!(model.read(&app).unwrap().1, 3);
    assert!(!w.is_focused(model.read(&app).unwrap().0));
}

#[test]
fn div_records_reentrant_action_error_on_its_window() {
    struct Button;
    impl View for Button {
        fn view(&self, ui: &Ui<Self>) -> Node {
            div()
                .size_full()
                .on_activate(ui.action(|_, _| panic!("leased model")))
                .into_node()
        }
    }
    let mut app = AppContext::new();
    let mut w = window();
    let model = app.new_entity(|_| Button);
    mount(&mut w, &mut app, &model);
    model.update(&mut app, |_, cx| press(&mut w, cx.app()));
    assert_eq!(
        w.take_last_action_error(),
        Some((model.id(), ActionError::ReentrantUpdate))
    );
    assert_eq!(w.take_last_action_error(), None);
}
