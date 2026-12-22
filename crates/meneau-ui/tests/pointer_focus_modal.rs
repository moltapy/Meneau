//! Integration tests for pointer capture, focus scopes, modal overlays,
//! key sequences, file drops, and accessibility actions.

#![cfg(feature = "editing")]

use meneau_core::{
    A11yAction, A11yActionKind as Kind, AccessibilityRole as Role, ClickCount, Color,
    FileDropEvent, InputBatchId, InputEvent, InputKey, KeyState, Modifiers, Point,
    PointerButton as Button, PointerContact, PointerEvent, PointerId, Size,
};
use meneau_ui::{KeyChord, KeyConditions, KeySequence, WhenExpr, runtime::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

type HarnessBuilder = Box<dyn Fn(&Ui<HarnessView>) -> Div>;
struct HarnessView(HarnessBuilder);
impl View for HarnessView {
    fn view(&self, ui: &Ui<Self>) -> Node {
        (self.0)(ui).into_node()
    }
}

struct Harness {
    w: WindowContext,
    cx: AppContext,
    root: AnyView,
    model: Entity<HarnessView>,
}
impl Harness {
    fn new(mut cx: AppContext, build: impl Fn(&Ui<HarnessView>) -> Div + 'static) -> Self {
        let model = cx.new_entity(|_| HarnessView(Box::new(build)));
        let root = AnyView::from_view(model.clone());
        let mut h = Self {
            w: WindowContext::new(Size::new(400., 300.), 1.),
            cx,
            root,
            model,
        };
        h.frame();
        h
    }
    fn frame(&mut self) {
        // External fixture cells have no signal subscriptions. Advertise their changes explicitly.
        self.model.update(&mut self.cx, |_, cx| cx.notify());
        let _ = self
            .w
            .render_root(&self.root, &mut self.cx, &mut MonospaceEstimateMeasurer);
    }
    fn input(&mut self, e: InputEvent) {
        self.w.dispatch_input(e, &mut self.cx);
    }
    fn pointer(&mut self, down: bool, pointer_id: PointerId, button: Button, position: Point) {
        let click_count = ClickCount::SINGLE;
        let contact = PointerContact::NONE;
        self.input(InputEvent::Pointer(if down {
            PointerEvent::Pressed {
                pointer_id,
                position,
                button,
                click_count,
                contact,
            }
        } else {
            PointerEvent::Released {
                pointer_id,
                position,
                button,
                click_count,
                contact,
            }
        }));
    }
    fn press(&mut self) {
        self.pointer(true, PointerId::MOUSE, Button::Left, Point::new(200., 150.));
    }
    fn release(&mut self) {
        self.pointer(
            false,
            PointerId::MOUSE,
            Button::Left,
            Point::new(200., 150.),
        );
    }
    fn drag(&mut self) {
        self.input(InputEvent::Pointer(PointerEvent::Moved {
            pointer_id: PointerId::MOUSE,
            position: Point::new(235., 150.),
            contact: PointerContact::NONE,
        }));
    }
    fn key(&mut self, key: InputKey, shift: bool) {
        self.input(InputEvent::Key {
            key,
            state: KeyState::Pressed,
            modifiers: Modifiers {
                shift,
                ..Modifiers::NONE
            },
            repeat: false,
        });
    }
}

fn card(key: Rc<Cell<u64>>, clicks: Rc<Cell<u32>>) -> Harness {
    Harness::new(AppContext::new(), move |ui| {
        let clicks = clicks.clone();
        div()
            .size_full()
            .interact_key(key.get())
            .on_activate(ui.action(move |_, _| clicks.set(clicks.get() + 1)))
    })
}
#[test]
fn replacement_at_same_bounds_does_not_receive_press() {
    let key = Rc::new(Cell::new(1));
    let clicks = Rc::new(Cell::new(0));
    let mut h = card(key.clone(), clicks.clone());
    h.press();
    key.set(2);
    h.frame();
    h.release();
    assert_eq!(clicks.get(), 0);
    h.press();
    h.frame();
    h.release();
    assert_eq!(clicks.get(), 1);
}
#[test]
fn mismatched_button_does_not_complete_press() {
    let clicks = Rc::new(Cell::new(0));
    let mut h = card(Rc::new(Cell::new(1)), clicks.clone());
    h.press();
    h.pointer(
        false,
        PointerId::MOUSE,
        Button::Right,
        Point::new(200., 150.),
    );
    h.pointer(
        false,
        PointerId::new(2),
        Button::Left,
        Point::new(200., 150.),
    );
    assert_eq!(clicks.get(), 0);
    h.release();
    assert_eq!(clicks.get(), 1);
    h.press();
    h.w.focus_lost(&mut h.cx);
    h.release();
    assert_eq!(clicks.get(), 1);
}
#[test]
fn clipped_corner_does_not_click_child() {
    for (radius, width) in [(60., 0.), (60., 1.), (30., 4.)] {
        let clicks = Rc::new(Cell::new(0));
        let count = clicks.clone();
        let mut h = Harness::new(AppContext::new(), move |ui| {
            let count = count.clone();
            div()
                .size_full()
                .clip()
                .rounded(radius)
                .border(width, Color::BLACK)
                .child(
                    div().size_full().clip().child(
                        div()
                            .size_full()
                            .on_activate(ui.action(move |_, _| count.set(count.get() + 1))),
                    ),
                )
        });
        for p in [
            Point::new(1., 1.),
            Point::new(399., 299.),
            Point::new(200., 150.),
        ] {
            for down in [true, false] {
                h.pointer(down, PointerId::MOUSE, Button::Left, p);
            }
        }
        assert_eq!(clicks.get(), 1);
    }
}
#[test]
fn m_splitter_cancel() {
    let mut cx = AppContext::new();
    let model = cx.new_entity(|cx| SplitterModel::new(0.5, cx));
    let owner = model.clone();
    let mut h = Harness::new(cx, move |_| {
        div()
            .size_full()
            .child(splitter(&owner, div(), div()).size_full())
    });
    for blur in [false, true] {
        h.press();
        h.frame();
        assert!(model.read(&h.cx).unwrap().is_dragging());
        assert!(h.w.is_interactive_resizing());
        if blur {
            h.w.focus_lost(&mut h.cx);
        } else {
            h.input(InputEvent::Pointer(PointerEvent::Cancelled {
                pointer_id: PointerId::MOUSE,
            }));
        }
        assert!(!model.read(&h.cx).unwrap().is_dragging());
        assert!(!h.w.is_interactive_resizing());
        assert!(!h.w.has_pointer_capture());
    }
}
type Ends = Rc<RefCell<Vec<CaptureEndReason>>>;
struct CapturePad(UiAction<SurfaceEvent>);
impl Surface for CapturePad {
    type State = ();
    type Prepared = ();
    fn prepare(&self, _: &mut (), cx: &mut SurfaceContext<'_>) -> Result<(), SurfaceError> {
        cx.register_region(HitRegion::new("pad", cx.bounds()).on_input(self.0.clone()))
    }
    fn draw(&self, _: &(), _: &mut Painter<'_>) -> Result<(), SurfaceError> {
        Ok(())
    }
}
fn capturing(ends: Ends, release_on_move: bool, mounted: Rc<Cell<bool>>) -> Harness {
    let lease = Rc::new(Cell::new(None));
    Harness::new(AppContext::new(), move |ui| {
        let ends = ends.clone();
        let lease = lease.clone();
        let release = lease.clone();
        div()
            .size_full()
            .on_action(ui.action_with(move |_, _: &Save, tx| {
                tx.release_pointer_capture(release.take().unwrap()).unwrap();
            }))
            .when(mounted.get(), |d| {
                d.child(
                    surface(
                        "capture-pad",
                        CapturePad(ui.action_with(move |_, ev: &SurfaceEvent, tx| match ev {
                            SurfaceEvent::PointerDown(_) => {
                                lease.set(Some(tx.capture_pointer("pad".into()).unwrap()));
                            }
                            SurfaceEvent::PointerMove(_) if release_on_move => {
                                if let Some(current) = lease.take() {
                                    tx.release_pointer_capture(current).unwrap();
                                }
                            }
                            SurfaceEvent::CaptureEnded(reason) => {
                                ends.borrow_mut().push(*reason);
                            }
                            _ => {}
                        })),
                    )
                    .size(Size::new(400., 300.)),
                )
            })
    })
}
#[test]
fn m_foreign_up() {
    let ends = Ends::default();
    let mut h = capturing(ends.clone(), false, Rc::new(Cell::new(true)));
    h.press();
    h.pointer(
        false,
        PointerId::new(2),
        Button::Left,
        Point::new(200., 150.),
    );
    h.pointer(
        false,
        PointerId::MOUSE,
        Button::Right,
        Point::new(200., 150.),
    );
    h.input(InputEvent::Pointer(PointerEvent::Cancelled {
        pointer_id: PointerId::new(2),
    }));
    assert!(h.w.has_pointer_capture());
    assert!(ends.borrow().is_empty());
    h.release();
    h.release();
    assert_eq!(*ends.borrow(), [CaptureEndReason::Released]);
}
#[test]
fn m_release_from_callback() {
    let ends = Ends::default();
    let mut h = capturing(ends.clone(), true, Rc::new(Cell::new(true)));
    h.press();
    h.drag();
    assert!(!h.w.has_pointer_capture());
    h.drag();
    h.release();
    assert_eq!(*ends.borrow(), [CaptureEndReason::Released]);
}
#[test]
fn replacement_from_callback_and_unmount_end_once() {
    let ends = Ends::default();
    let mounted = Rc::new(Cell::new(true));
    let mut h = capturing(ends.clone(), false, mounted.clone());
    h.press();
    h.press();
    assert!(h.w.has_pointer_capture());
    mounted.set(false);
    h.frame();
    h.frame();
    h.release();
    assert_eq!(
        *ends.borrow(),
        [CaptureEndReason::Replaced, CaptureEndReason::Unmounted]
    );

    let drag_ends = Ends::default();
    let mut h2 = Harness::new(AppContext::new(), |_| div().size_full());
    let first = drag_ends.clone();
    let next = drag_ends.clone();
    h2.w.capture_drag(
        move |_, w, _| {
            let next = next.clone();
            w.capture_drag(|_, _, _| {}, move |r, _| next.borrow_mut().push(r));
        },
        move |r, _| first.borrow_mut().push(r),
    );
    h2.drag();
    assert!(h2.w.has_pointer_capture());
    h2.w.unmount(&mut h2.cx);
    assert_eq!(
        *drag_ends.borrow(),
        [CaptureEndReason::Replaced, CaptureEndReason::Unmounted]
    );
}
#[derive(Clone)]
struct Save;
impl KeyAction for Save {
    fn action_name(&self) -> &'static str {
        "save"
    }
    fn boxed_clone(&self) -> Box<dyn KeyAction> {
        Box::new(self.clone())
    }
}
#[test]
fn m_key_text() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let log = events.clone();
    let mut h = Harness::new(AppContext::new(), move |ui| {
        let (t, i, u, d, a) = (
            log.clone(),
            log.clone(),
            log.clone(),
            log.clone(),
            log.clone(),
        );
        div()
            .size_full()
            .key_context("Editor")
            .on_key_down_capture(ui.action_with(|_, ev: &KeyDownEvent, tx| {
                if ev.key == InputKey::Character('x') {
                    tx.prevent_default().unwrap();
                }
            }))
            .on_key_up(ui.action_with(move |_, _, _| u.borrow_mut().push("up".into())))
            .on_text_input(
                ui.action_with(move |_, ev: &TextInputEvent, _| {
                    t.borrow_mut().push(ev.text.clone())
                }),
            )
            .on_ime(ui.action_with(move |_, ev: &ImeUpdate, _| {
                if let ImeUpdate::Commit(s) = ev {
                    i.borrow_mut().push(s.clone());
                }
            }))
            .on_file_drop(ui.action_with(move |_, ev: &FileDropEvent, _| {
                if matches!(ev, FileDropEvent::Dropped { .. }) {
                    d.borrow_mut().push("drop".into());
                }
            }))
            .on_action::<Save>(ui.action_with(move |_, _, _| a.borrow_mut().push("save".into())))
    });
    let chord = |c| KeyChord::unmodified(InputKey::Character(c));
    h.w.keymap().bind_sequence_in_when(
        "Editor",
        KeySequence::new([chord('s'), chord('v')]),
        WhenExpr::condition("ready"),
        Box::new(Save),
    );
    h.w.set_key_conditions(KeyConditions::new(["ready"]));
    for (n, c) in ['x', '@', 'a', 's', 'v'].into_iter().enumerate() {
        let batch = InputBatchId(n as u64);
        let modifiers = Modifiers {
            control: c == '@',
            alt: c == '@',
            ..Modifiers::NONE
        };
        h.w.dispatch_input_batch(
            batch,
            InputEvent::Key {
                key: InputKey::Character(c),
                state: KeyState::Pressed,
                modifiers,
                repeat: c == 'a',
            },
            &mut h.cx,
        );
        if n == 0 {
            h.w.dispatch_ime(ImeUpdate::Commit("\u{4e2d}\u{6587}".into()), &mut h.cx);
        }
        h.w.dispatch_input_batch(batch, InputEvent::Text(c.to_string()), &mut h.cx);
    }
    h.input(InputEvent::Key {
        key: InputKey::Character('a'),
        state: KeyState::Released,
        modifiers: Modifiers::NONE,
        repeat: false,
    });
    h.input(InputEvent::FileDrop(FileDropEvent::Dropped {
        path: "test".into(),
    }));
    assert_eq!(
        *events.borrow(),
        ["\u{4e2d}\u{6587}", "@", "a", "save", "up", "drop"]
    );
}

#[test]
fn m_modal_tab() {
    let (background, fallback, first, last) = (
        FocusId::new(),
        FocusId::new(),
        FocusId::new(),
        FocusId::new(),
    );
    let level = Rc::new(Cell::new(0));
    let deleted = Rc::new(Cell::new(false));
    let (l, d) = (level.clone(), deleted.clone());
    let mut h = Harness::new(AppContext::new(), move |ui| {
        let (close1, close2) = (l.clone(), l.clone());
        div()
            .size_full()
            .flex_col()
            .when(!d.get(), |v| {
                v.child(
                    div()
                        .track_focus(background)
                        .h(25.)
                        .on_text_input(ui.action_with(|_, _, _| panic!("background")))
                        .on_ime(ui.action_with(|_, _, _| panic!("background"))),
                )
            })
            .child(div().track_focus(fallback).h(25.))
            .child(
                modal(
                    l.get() >= 1,
                    "Outer",
                    div()
                        .flex_col()
                        .child(div().track_focus(first).h(20.))
                        .child(div().track_focus(last).h(20.)),
                )
                .on_close(move |_, _| close1.set(0)),
            )
            .child(
                modal(l.get() == 2, "Empty", div())
                    .show_close_button(false)
                    .z_index(101)
                    .on_close(move |_, _| close2.set(1)),
            )
    });
    h.w.focus(background);
    level.set(1);
    h.frame();
    let close_btn = h.w.focused().unwrap();
    assert!(![first, last, background, fallback].contains(&close_btn));
    h.w.focus(background);
    assert_eq!(h.w.focused(), Some(close_btn));
    h.key(InputKey::Tab, false);
    assert_eq!(h.w.focused(), Some(first));
    h.key(InputKey::Tab, true);
    assert_eq!(h.w.focused(), Some(close_btn));
    h.key(InputKey::Tab, true);
    assert_eq!(h.w.focused(), Some(last));
    h.key(InputKey::Tab, false);
    assert_eq!(h.w.focused(), Some(close_btn));
    h.key(InputKey::Tab, false);
    assert_eq!(h.w.focused(), Some(first));
    h.input(InputEvent::Text("x".into()));
    h.w.dispatch_ime(ImeUpdate::Commit("x".into()), &mut h.cx);
    h.key(InputKey::Tab, false);
    assert_eq!(h.w.focused(), Some(last));
    level.set(2);
    h.frame();
    let empty = h.w.focused().unwrap();
    assert!(![first, last, background, fallback].contains(&empty));
    h.key(InputKey::Tab, false);
    assert_eq!(h.w.focused(), Some(empty));
    deleted.set(true);
    h.frame();
    h.key(InputKey::Escape, false);
    h.frame();
    assert_eq!(h.w.focused(), Some(last));
    h.key(InputKey::Escape, false);
    h.frame();
    assert_eq!(h.w.focused(), Some(fallback));
    deleted.set(false);
    h.frame();
    h.w.focus(background);
    level.set(1);
    h.frame();
    h.key(InputKey::Escape, false);
    h.frame();
    assert_eq!(h.w.focused(), Some(background));
}

#[test]
fn g12_runtime_tree_diff_actions_modal_and_stale_ids() {
    let mut cx = AppContext::new();
    let field = cx.new_entity(|cx| TextFieldModel::new("initial", cx));
    let area = cx.new_entity(|cx| TextAreaModel::new("multi", cx));
    let theme = cx.theme();
    let key = Rc::new(Cell::new(1));
    let open = Rc::new(Cell::new(false));
    let clicks = Rc::new(Cell::new(0));
    let (k, o, c, f) = (key.clone(), open.clone(), clicks.clone(), field.clone());
    let mut h = Harness::new(cx, move |ui| {
        let count = c.clone();
        div()
            .size_full()
            .flex_col()
            .child(
                button("Run", theme)
                    .interact_key(k.get())
                    .on_activate(ui.action(move |_, _| count.set(count.get() + 1))),
            )
            .child(text_field(&f).w(190.).placeholder("Title"))
            .child(text_area(&area).w(190.).h(60.))
            .child(checkbox("Remember", true, theme))
            .child(list_row("Item", true, theme))
            .child(text("Status"))
            .child(modal(o.get(), "Dialog", text("Modal only")))
    });
    let before = h.w.accessibility().unwrap().clone();
    let get = |role| before.iter().find(|n| n.role == role).unwrap();
    let button = get(Role::Button);
    assert_eq!(button.label.as_deref(), Some("Run"));
    assert!(get(Role::ListItem).selected);
    assert_eq!(get(Role::CheckBox).checked, Some(true));
    assert!(get(Role::MultilineTextInput).editable);
    assert!(
        before
            .iter()
            .any(|n| n.role == Role::Label && n.label.as_deref() == Some("Status"))
    );
    let click = A11yAction {
        target: button.id,
        kind: Kind::Click,
    };
    assert!(h.w.accessibility_action(click.clone(), &mut h.cx));
    let target = get(Role::TextInput).id;
    for kind in [Kind::Focus, Kind::SetValue("updated".into())] {
        assert!(h.w.accessibility_action(A11yAction { target, kind }, &mut h.cx));
    }
    h.frame();
    assert!(h.w.ime_allowed() && h.w.ime_cursor_rect().is_some());
    assert_eq!(field.read(&h.cx).unwrap().text(), "updated");
    let after = h.w.accessibility().unwrap().clone();
    assert_eq!(after.focus, target);
    let diff = after.diff(&before).unwrap();
    assert!(!diff.is_full());
    assert!(
        diff.nodes()
            .iter()
            .any(|n| n.id == target && n.value.as_deref() == Some("updated"))
    );
    h.frame();
    assert!(h.w.accessibility().unwrap().diff(&after).is_none());
    open.set(true);
    h.frame();
    assert!(!h.w.ime_allowed());
    let tree = h.w.accessibility().unwrap();
    assert!(tree.iter().any(|n| n.modal && n.role == Role::Dialog));
    assert!(tree.find(target).is_none());
    assert!(!h.w.accessibility_action(click.clone(), &mut h.cx));
    open.set(false);
    key.set(2);
    h.frame();
    assert!(!h.w.accessibility_action(click.clone(), &mut h.cx));
    key.set(1);
    h.frame();
    assert!(!h.w.accessibility_action(click, &mut h.cx));
    assert_eq!(clicks.get(), 1);
    h.w.unmount(&mut h.cx);
    assert!(h.w.accessibility().is_none());
}

#[test]
fn g12_scroll_and_keyboard_activation() {
    let mut cx = AppContext::new();
    let theme = cx.theme();
    let model = cx.new_entity(ScrollViewModel::new);
    let scroll = model.clone();
    let clicks = Rc::new(Cell::new(0));
    let log = clicks.clone();
    let mut h = Harness::new(cx, move |ui| {
        let log = log.clone();
        div()
            .size_full()
            .flex_col()
            .child(
                button("Activate", theme)
                    .on_activate(ui.action(move |_, _| log.set(log.get() + 1))),
            )
            .child(
                scroll_view(&scroll)
                    .w(200.)
                    .h(60.)
                    .child(div().h(350.).flex_shrink(0.)),
            )
    });
    h.key(InputKey::Tab, false);
    h.frame();
    let tree = h.w.accessibility().unwrap();
    assert_eq!(tree.find(tree.focus).unwrap().role, Role::Button);
    let scroller = tree.iter().find(|n| n.role == Role::ScrollView).unwrap();
    assert!(scroller.scroll.unwrap().can_scroll_y());
    let target = scroller.id;
    h.key(InputKey::Space, false);
    assert_eq!(clicks.get(), 1);
    let kind = Kind::Scroll {
        direction: meneau_core::ScrollDirection::Down,
        unit: meneau_core::ScrollUnit::Page,
    };
    assert!(h.w.accessibility_action(A11yAction { target, kind }, &mut h.cx));
    assert_eq!(model.read(&h.cx).unwrap().offset_y(), 60.);
    h.frame();
    assert!(h.w.accessibility_action(
        A11yAction {
            target,
            kind: Kind::SetScrollOffset {
                position: Point::new(0., 25.)
            }
        },
        &mut h.cx
    ));
    assert_eq!(model.read(&h.cx).unwrap().offset_y(), 25.);
}

#[test]
fn g12_disabled_and_clipped_nodes_cannot_activate() {
    let mut h = Harness::new(AppContext::new(), |ui| {
        div()
            .size_full()
            .clip()
            .rounded(60.)
            .child(
                div()
                    .w(3.)
                    .h(3.)
                    .on_activate(ui.action(|_, _| panic!("clipped"))),
            )
            .child(
                div()
                    .w(220.)
                    .h(60.)
                    .accessibility(meneau_core::Accessibility::new(Role::Button).disabled(true))
                    .on_activate(ui.action(|_, _| panic!("disabled"))),
            )
    });
    let mut buttons =
        h.w.accessibility()
            .unwrap()
            .iter()
            .filter(|n| n.role == Role::Button);
    let button = buttons.next().unwrap();
    assert!(button.disabled && !button.clickable);
    assert!(buttons.next().is_none());
    let target = button.id;
    drop(buttons);
    assert!(!h.w.accessibility_action(
        A11yAction {
            target,
            kind: Kind::Click
        },
        &mut h.cx
    ));
}

#[test]
fn g09_matching_cancel_and_focus_lost_are_distinct() {
    let ends = Ends::default();
    let mut h = capturing(ends.clone(), false, Rc::new(Cell::new(true)));
    h.press();
    h.input(InputEvent::Pointer(PointerEvent::Left {
        pointer_id: PointerId::MOUSE,
    }));
    assert!(h.w.has_pointer_capture());
    h.w.focus_lost(&mut h.cx);
    let cancel = InputEvent::Pointer(PointerEvent::Cancelled {
        pointer_id: PointerId::MOUSE,
    });
    h.input(cancel.clone());
    h.press();
    h.input(cancel);
    h.release();
    assert_eq!(
        *ends.borrow(),
        [CaptureEndReason::FocusLost, CaptureEndReason::Cancelled]
    );
}

#[test]
fn direct_action_drains_capture_before_return() {
    let ends = Ends::default();
    let mut h = capturing(ends.clone(), false, Rc::new(Cell::new(true)));
    h.press();
    assert!(h.w.has_pointer_capture());
    assert!(h.w.dispatch_action(&Save, &mut h.cx));
    assert!(!h.w.has_pointer_capture());
    assert_eq!(*ends.borrow(), [CaptureEndReason::Released]);
}

#[test]
fn stops_compose_in_both_orders() {
    for first in [true, false] {
        for activate in [true, false] {
            let log = Rc::new(RefCell::new(Vec::new()));
            let events = log.clone();
            let mut h = Harness::new(AppContext::new(), move |ui| {
                let stop = |d: Div| d.stop_mouse_down().stop_scroll().stop_click();
                let (a, b, c) = (events.clone(), events.clone(), events.clone());
                let mut d = div().size_full();
                if first {
                    d = stop(d);
                }
                d = d
                    .on_mouse_down(ui.action_with(move |_, _, _| a.borrow_mut().push(1)))
                    .on_scroll(ui.action_with(move |_, _, _| b.borrow_mut().push(3)));
                d = if activate {
                    d.on_activate(ui.action(move |_, _| c.borrow_mut().push(2)))
                } else {
                    d.on_click(ui.action_with(move |_, _, _| c.borrow_mut().push(2)))
                };
                if !first {
                    d = stop(d);
                }
                div()
                    .size_full()
                    .on_activate(ui.action(|_, _| panic!("click bubbled")))
                    .on_mouse_down(ui.action_with(|_, _, _| panic!("press bubbled")))
                    .on_scroll(ui.action_with(|_, _, _| panic!("scroll bubbled")))
                    .child(d)
            });
            h.press();
            h.release();
            h.drag();
            h.input(InputEvent::Scroll(meneau_core::ScrollDelta::Pixels {
                x: 0.,
                y: -50.,
            }));
            assert_eq!(*log.borrow(), [1, 2, 3]);
        }
    }
}

#[test]
fn activation_filters_other_buttons_but_click_keeps_them() {
    let activations = Rc::new(Cell::new(0));
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let (a, c) = (activations.clone(), clicks.clone());
    let mut h = Harness::new(AppContext::new(), move |ui| {
        let (a, c) = (a.clone(), c.clone());
        div()
            .size_full()
            .on_click(ui.action_with(move |_, ev: &ClickEvent, _| c.borrow_mut().push(ev.button)))
            .child(
                div()
                    .size_full()
                    .tab_stop()
                    .on_activate(ui.action(move |_, _| a.set(a.get() + 1))),
            )
    });
    for b in [Button::Middle, Button::Right, Button::Left] {
        for down in [true, false] {
            h.pointer(down, PointerId::MOUSE, b, Point::new(100., 100.));
        }
    }
    assert_eq!(activations.get(), 1);
    assert_eq!(
        *clicks.borrow(),
        [Button::Middle, Button::Right, Button::Left]
    );
    h.key(InputKey::Enter, false);
    h.key(InputKey::Space, false);
    assert_eq!(activations.get(), 3);
}

#[test]
fn notifications_reject_prevent_default_and_clipboard_errors_survive() {
    struct Unsupported;
    impl meneau_core::Clipboard for Unsupported {}
    let calls = Rc::new(Cell::new(0));
    let log = calls.clone();
    let mut h = Harness::new(AppContext::new(), move |ui| {
        let log = log.clone();
        let check = move |tx: &mut Transaction<'_, HarnessView>| {
            assert_eq!(tx.prevent_default(), Err(ActionError::InvalidPhase));
            assert!(matches!(
                tx.read_clipboard_text_result(),
                Ok(Err(meneau_core::DesktopError::Unsupported))
            ));
            assert!(tx.read_clipboard_text().unwrap().is_none());
            log.set(log.get() + 1);
        };
        let (a, b, c) = (check.clone(), check.clone(), check.clone());
        div()
            .size_full()
            .on_text_input(ui.action_with(move |_, _, tx| a(tx)))
            .on_ime(ui.action_with(move |_, _, tx| b(tx)))
            .on_file_drop(ui.action_with(move |_, _, tx| c(tx)))
            .on_action(ui.action_with(move |_, _: &Save, tx| check(tx)))
    });
    h.w.set_clipboard(Box::new(Unsupported));
    h.input(InputEvent::Text("a".into()));
    h.w.dispatch_ime(ImeUpdate::Enabled, &mut h.cx);
    h.input(InputEvent::FileDrop(FileDropEvent::Cancelled));
    h.w.dispatch_action(&Save, &mut h.cx);
    assert_eq!(calls.get(), 4);
}

#[test]
fn child_can_prevent_scroll_view_default() {
    let mut cx = AppContext::new();
    let scroll = cx.new_entity(ScrollViewModel::new);
    let owner = scroll.clone();
    let prevent = Rc::new(Cell::new(true));
    let flag = prevent.clone();
    let mut h = Harness::new(cx, move |ui| {
        let flag = flag.clone();
        div().size_full().child(
            scroll_view(&owner)
                .w_full()
                .h_full()
                .child(
                    div()
                        .w_full()
                        .h(1200.)
                        .on_scroll(ui.action_with(move |_, _, tx| {
                            if flag.get() {
                                tx.prevent_default().unwrap();
                            }
                        })),
                ),
        )
    });
    h.drag();
    for blocked in [true, false] {
        prevent.set(blocked);
        h.input(InputEvent::Scroll(meneau_core::ScrollDelta::Pixels {
            x: 0.,
            y: -50.,
        }));
        assert_eq!(
            scroll.read(&h.cx).unwrap().offset_y(),
            if blocked { 0. } else { 50. }
        );
    }
}

#[test]
fn typed_accessibility_action_updates_mounted_owner() {
    let count = Rc::new(Cell::new(0));
    let log = count.clone();
    let mut h = Harness::new(AppContext::new(), move |ui| {
        let log = log.clone();
        div()
            .size_full()
            .accessibility(meneau_core::Accessibility::new(Role::TextInput))
            .on_accessibility_action(
                true,
                ui.action_with(move |_, ev: &Kind, tx| {
                    assert!(matches!(ev,Kind::SetValue(v) if v=="abc"));
                    log.set(log.get() + 1);
                    tx.notify();
                }),
            )
    });
    let target =
        h.w.accessibility()
            .unwrap()
            .iter()
            .find(|n| n.role == Role::TextInput)
            .unwrap()
            .id;
    assert!(h.w.accessibility_action(
        A11yAction {
            target,
            kind: Kind::SetValue("abc".into())
        },
        &mut h.cx
    ));
    assert_eq!(count.get(), 1);
}

#[test]
fn pending_focus_and_live_modal_restore_are_reconciled() {
    let [a, b, first, last, missing] = std::array::from_fn(|_| FocusId::new());
    let open = Rc::new(Cell::new(false));
    let restore = Rc::new(Cell::new(a));
    let (visible, back) = (open.clone(), restore.clone());
    let mut h = Harness::new(AppContext::new(), move |ui| {
        let show = visible.clone();
        div()
            .size_full()
            .track_focus(a)
            .on_action(ui.action_with(move |_, _: &Save, tx| {
                show.set(true);
                tx.request_focus(last).unwrap();
                tx.notify();
            }))
            .child(div().h(30.).track_focus(b))
            .child(
                modal(
                    visible.get(),
                    "Dialog",
                    div()
                        .flex_col()
                        .child(div().h(22.).track_focus(first))
                        .child(div().h(22.).track_focus(last).on_action(ui.action_with(
                            move |_, _: &Save, tx| {
                                assert_eq!(
                                    tx.request_focus(a),
                                    Err(ActionError::InvalidFocusOwner)
                                );
                                tx.request_focus(missing).unwrap();
                                tx.stop_propagation().unwrap();
                            },
                        ))),
                )
                .restore_focus(back.get()),
            )
    });
    h.w.focus(a);
    assert!(h.w.dispatch_action(&Save, &mut h.cx));
    h.frame();
    assert_eq!(h.w.focused(), Some(last));
    restore.set(b);
    assert!(h.w.dispatch_action(&Save, &mut h.cx));
    h.frame();
    assert_eq!(
        h.w.take_last_action_error(),
        Some((h.model.id(), ActionError::InvalidFocusOwner))
    );
    open.set(false);
    h.frame();
    assert_eq!(h.w.focused(), Some(b));
}

#[test]
fn horizontal_requests_survive_first_layout_and_width_growth() {
    let mut cx = AppContext::new();
    let scroll = cx.new_entity(ScrollViewModel::new);
    scroll.update(&mut cx, |m, e| m.scroll_to_x(100., e));
    let owner = scroll.clone();
    let width = Rc::new(Cell::new(600.));
    let mut h = Harness::new(cx, move |ui| {
        let (model, grow) = (owner.clone(), width.clone());
        div()
            .size_full()
            .on_action(ui.action_with(move |_, _: &Save, tx| {
                grow.set(1200.);
                tx.update(&model, |m, tx| m.scroll_to_x_in(500., tx))
                    .unwrap();
                tx.notify();
            }))
            .child(
                scroll_view(&owner)
                    .allow_horizontal(true)
                    .w(400.)
                    .h(250.)
                    .child(div().w(width.get()).h(200.)),
            )
    });
    assert_eq!(scroll.read(&h.cx).unwrap().offset_x(), 100.);
    assert!(h.w.dispatch_action(&Save, &mut h.cx));
    h.frame();
    assert_eq!(scroll.read(&h.cx).unwrap().offset_x(), 500.);
}

#[test]
fn scroll_without_ancestor_default_rejects_prevention() {
    let mut h = Harness::new(AppContext::new(), |ui| {
        div().size_full().on_scroll(ui.action_with(|_, _, tx| {
            assert_eq!(tx.prevent_default(), Err(ActionError::InvalidPhase));
        }))
    });
    h.drag();
    assert!(h.w.dispatch_input(
        InputEvent::Scroll(meneau_core::ScrollDelta::Pixels { x: 0., y: -20. }),
        &mut h.cx
    ));
}

#[test]
fn direct_action_restores_after_panic_and_drains_cancelled_ime() {
    let focus = FocusId::new();
    let panic_once = Rc::new(Cell::new(true));
    let cancelled = Rc::new(Cell::new(0));
    let log = cancelled.clone();
    let mut h = Harness::new(AppContext::new(), move |ui| {
        let (panic_once, log) = (panic_once.clone(), log.clone());
        div()
            .size_full()
            .track_focus(focus)
            .on_action(ui.action_with(move |_, _: &Save, tx| {
                if panic_once.replace(false) {
                    panic!("first command");
                }
                tx.blur().unwrap();
            }))
            .on_ime(ui.action_with(move |_, ev: &ImeUpdate, _| {
                if matches!(ev, ImeUpdate::Disabled) {
                    log.set(log.get() + 1);
                }
            }))
    });
    h.w.focus(focus);
    h.w.set_ime(true, None);
    h.w.dispatch_ime(
        ImeUpdate::Preedit {
            text: "a".into(),
            cursor: Some((1, 1)),
        },
        &mut h.cx,
    );
    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| h
            .w
            .dispatch_action(&Save, &mut h.cx)))
        .is_err()
    );
    assert!(h.w.dispatch_action(&Save, &mut h.cx));
    assert_eq!(cancelled.get(), 1);
}

#[test]
fn capture_prevention_suppresses_editor_backspace() {
    let mut cx = AppContext::new();
    let field = cx.new_entity(|e| TextFieldModel::new("abc", e));
    let input = field.clone();
    let mut h = Harness::new(cx, move |ui| {
        div()
            .size_full()
            .on_key_down_capture(ui.action_with(|_, _, tx| tx.prevent_default().unwrap()))
            .child(text_field(&input).w_full())
    });
    h.w.focus(field.read(&h.cx).unwrap().focus_id());
    h.key(InputKey::Backspace, false);
    assert_eq!(field.read(&h.cx).unwrap().text(), "abc");
}

#[test]
fn capture_prevention_suppresses_widget_defaults() {
    // 1. TextField, TextArea, and TextArea scrollbar mouse down must respect prevent_default.
    {
        let mut cx = AppContext::new();
        let field = cx.new_entity(|e| TextFieldModel::new("hello", e));
        let long_text = (0..60)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let area = cx.new_entity(|e| TextAreaModel::new(long_text, e));
        let f_ref = field.clone();
        let a_ref = area.clone();
        let mut h = Harness::new(cx, move |ui| {
            div()
                .size_full()
                .flex_col()
                .on_mouse_down_capture(ui.action_with(|_, _, tx| tx.prevent_default().unwrap()))
                .child(div().w_full().h(40.).child(text_field(&f_ref).w_full()))
                .child(div().w_full().h(80.).child(text_area(&a_ref).w_full()))
        });
        h.pointer(true, PointerId::MOUSE, Button::Left, Point::new(20., 20.));
        assert_eq!(h.w.focused(), None);
        h.pointer(true, PointerId::MOUSE, Button::Left, Point::new(20., 60.));
        assert_eq!(h.w.focused(), None);
        // Click directly on the TextArea right-edge scrollbar track; scroll_y must stay 0.
        h.pointer(true, PointerId::MOUSE, Button::Left, Point::new(395., 110.));
        assert_eq!(area.read(&h.cx).unwrap().scroll_y(), 0.0);
        assert!(!h.w.has_pointer_capture());
    }

    // 2. Slider mouse down and keyboard arrows must not change value when prevented.
    {
        let mut cx = AppContext::new();
        let slider_model = cx.new_entity(|e| SliderModel::new(50.0, 0.0, 100.0, e));
        let s_ref = slider_model.clone();
        let focus = slider_model.read(&cx).unwrap().focus_id();
        let mut h = Harness::new(cx, move |ui| {
            div()
                .size_full()
                .on_mouse_down_capture(ui.action_with(|_, _, tx| tx.prevent_default().unwrap()))
                .on_key_down_capture(ui.action_with(|_, _, tx| tx.prevent_default().unwrap()))
                .child(slider(&s_ref).w_full())
        });
        h.pointer(true, PointerId::MOUSE, Button::Left, Point::new(350., 12.));
        assert_eq!(slider_model.read(&h.cx).unwrap().value(), 50.0);
        h.w.focus(focus);
        h.key(InputKey::ArrowRight, false);
        assert_eq!(slider_model.read(&h.cx).unwrap().value(), 50.0);
    }

    // 3. Switch Space/Enter must not toggle when prevented in capture.
    {
        let cx = AppContext::new();
        let toggled = Rc::new(Cell::new(0usize));
        let t_ref = toggled.clone();
        let focus = FocusId::new();
        let mut h = Harness::new(cx, move |ui| {
            let t = t_ref.clone();
            div()
                .size_full()
                .on_key_down_capture(ui.action_with(|_, _, tx| tx.prevent_default().unwrap()))
                .child(
                    switch("Enable", false)
                        .track_focus(focus)
                        .on_change(move |_, _, _| t.set(t.get() + 1)),
                )
        });
        h.w.focus(focus);
        h.key(InputKey::Space, false);
        h.key(InputKey::Enter, false);
        assert_eq!(toggled.get(), 0);
    }

    // 4. TabBar Ctrl+W must not fire close when prevented in capture.
    {
        let mut cx = AppContext::new();
        let tabs = cx.new_entity(|e| TabBarModel::new(0, e));
        let focus = tabs.read(&cx).unwrap().focus_id();
        let closed = Rc::new(Cell::new(0usize));
        let c_ref = closed.clone();
        let t_ref = tabs.clone();
        let mut h = Harness::new(cx, move |ui| {
            let c = c_ref.clone();
            div()
                .size_full()
                .on_key_down_capture(ui.action_with(|_, _, tx| tx.prevent_default().unwrap()))
                .child(
                    tab_bar(&t_ref)
                        .tab(TabSpec::new("Tab A").id("a").closable(true))
                        .on_close(move |_, _, _| c.set(c.get() + 1)),
                )
        });
        h.w.focus(focus);
        h.input(InputEvent::Key {
            key: InputKey::Character('w'),
            state: KeyState::Pressed,
            modifiers: Modifiers::CONTROL,
            repeat: false,
        });
        assert_eq!(closed.get(), 0);
    }

    // 5. Modal Escape must honor prevent_default from a capture handler inside the modal.
    {
        let cx = AppContext::new();
        let closed = Rc::new(Cell::new(0usize));
        let c_ref = closed.clone();
        let focus = FocusId::new();
        let mut h = Harness::new(cx, move |ui| {
            let c = c_ref.clone();
            div().size_full().child(
                modal(
                    true,
                    "Confirm",
                    div()
                        .size_full()
                        .on_key_down_capture(
                            ui.action_with(|_, _, tx| tx.prevent_default().unwrap()),
                        )
                        .child(div().track_focus(focus).size_full()),
                )
                .on_close(move |_, _| c.set(c.get() + 1)),
            )
        });
        h.w.focus(focus);
        h.key(InputKey::Escape, false);
        assert_eq!(closed.get(), 0);
    }

    // 6. Explicit focus() or blur() in the same action must supersede an earlier request_focus().
    {
        let cx = AppContext::new();
        let existing = FocusId::new();
        let next_frame = FocusId::new();
        let show_next = Rc::new(Cell::new(false));
        let show_ref = show_next.clone();
        let mut h = Harness::new(cx, move |ui| {
            let show = show_ref.clone();
            let mut root =
                div()
                    .size_full()
                    .child(
                        div()
                            .size_full()
                            .track_focus(existing)
                            .on_activate(ui.action(move |_, tx| {
                                show.set(true);
                                tx.request_focus(next_frame).unwrap();
                                tx.focus(existing).unwrap();
                            })),
                    );
            if show_ref.get() {
                root = root.child(div().track_focus(next_frame));
            }
            root
        });
        h.press();
        h.release();
        h.frame();
        assert_eq!(h.w.focused(), Some(existing));
    }
}
