//! S05–S08. Normal routing, ancestor policy and capture cleanup.
use meneau_core::{
    Accessibility, AccessibilityRole, ClickCount, InputEvent, InputKey, KeyState, Modifiers, Point,
    PointerButton, PointerEvent, PointerId, ScrollDelta, Size, px,
};
use meneau_ui::runtime::*;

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
struct Host {
    focus: FocusId,
    events: Vec<SurfaceEvent>,
    hidden: bool,
    disabled: bool,
    modal: bool,
    overlay: bool,
    lease: Option<PointerCaptureLease>,
}
impl View for Host {
    fn view(&self, ui: &Ui<Self>) -> Node {
        if self.hidden {
            return div().into_node();
        }
        let action = ui.action_with(|host, e, tx| {
            if matches!(e, SurfaceEvent::PointerDown(_)) {
                assert_eq!(
                    tx.capture_pointer("other".into()),
                    Err(ActionError::InvalidCaptureOwner)
                );
                tx.focus(host.focus).unwrap();
                host.lease = Some(tx.capture_pointer("pad".into()).unwrap());
            }
            if matches!(e, SurfaceEvent::CaptureEnded(_)) {
                host.lease = None;
            }
            if matches!(e, SurfaceEvent::KeyDown(key) if key.key == InputKey::Escape)
                && let Some(lease) = host.lease
            {
                tx.release_pointer_capture(lease).unwrap();
                assert_eq!(
                    tx.release_pointer_capture(lease),
                    Err(ActionError::StaleCapture)
                );
            }
            host.events.push(e.clone());
        });
        let pad = surface("test", Pad(self.focus, action)).size(Size::new(90., 90.));
        let mut root = div().size_full().child(
            div()
                .w(px(50.))
                .h(px(50.))
                .clip()
                .rounded(px(12.))
                .accessibility(
                    Accessibility::new(AccessibilityRole::Generic).disabled(self.disabled),
                )
                .child(pad),
        );
        if self.overlay {
            root = root.child(
                div()
                    .absolute()
                    .z_index(8)
                    .w(px(30.))
                    .h(px(30.))
                    .stop_mouse_down(),
            );
        }
        if self.modal {
            root = root.child(
                div().accessibility(Accessibility::new(AccessibilityRole::Dialog).modal(true)),
            );
        }
        root.into_node()
    }
}

fn button(pressed: bool, pos: f32) -> InputEvent {
    let position = Point::new(pos, pos);
    let button = PointerButton::Left;
    let click_count = ClickCount::SINGLE;
    let pointer_id = PointerId::MOUSE;
    InputEvent::Pointer(if pressed {
        PointerEvent::Pressed {
            pointer_id,
            position,
            button,
            click_count,
            contact: Default::default(),
        }
    } else {
        PointerEvent::Released {
            pointer_id,
            position,
            button,
            click_count,
            contact: Default::default(),
        }
    })
}

fn setup(host: Host) -> (AppContext, WindowContext, Entity<Host>) {
    let mut app = AppContext::new();
    let view = app.new_entity(|_| host);
    let mut window = WindowContext::new(Size::new(120., 100.), 1.);
    frame(&mut window, &mut app, &view);
    (app, window, view)
}
fn frame(window: &mut WindowContext, app: &mut AppContext, view: &Entity<Host>) {
    let _ = window.render_root(
        &AnyView::from_view(view.clone()),
        app,
        &mut MonospaceEstimateMeasurer,
    );
    assert!(window.surface_errors().is_empty());
}

#[test]
fn ancestor_clip_rounded_corners_scope_disabled_and_z_order() {
    for (host, position) in [
        (Host::default(), 70.),
        (Host::default(), 1.),
        (
            Host {
                modal: true,
                ..Default::default()
            },
            20.,
        ),
        (
            Host {
                disabled: true,
                ..Default::default()
            },
            20.,
        ),
        (
            Host {
                overlay: true,
                ..Default::default()
            },
            20.,
        ),
    ] {
        let (mut app, mut window, view) = setup(host);
        window.dispatch_input(button(true, position), &mut app);
        assert!(view.read(&app).unwrap().events.is_empty());
    }
}

#[test]
fn focus_keyboard_scroll_drag_outside_and_exactly_one_release() {
    let (mut app, mut window, view) = setup(Host::default());
    let key = |state| InputEvent::Key {
        key: InputKey::Character('x'),
        state,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    window.dispatch_input(key(KeyState::Pressed), &mut app);
    window.dispatch_input(button(true, 20.), &mut app);
    assert!(window.is_focused(view.read(&app).unwrap().focus));
    assert!(window.has_pointer_capture());
    frame(&mut window, &mut app, &view);
    window.dispatch_input(
        InputEvent::Pointer(PointerEvent::Moved {
            position: Point::new(100., 90.),
            pointer_id: PointerId::MOUSE,
            contact: Default::default(),
        }),
        &mut app,
    );
    window.dispatch_input(button(false, 100.), &mut app);
    assert!(!window.has_pointer_capture());
    window.dispatch_input(key(KeyState::Pressed), &mut app);
    window.dispatch_input(key(KeyState::Released), &mut app);
    window.dispatch_input(
        InputEvent::Pointer(PointerEvent::Moved {
            position: Point::new(20., 20.),
            pointer_id: PointerId::MOUSE,
            contact: Default::default(),
        }),
        &mut app,
    );
    window.dispatch_input(
        InputEvent::Scroll(ScrollDelta::Lines { x: 0., y: 1. }),
        &mut app,
    );
    let events = &view.read(&app).unwrap().events;
    assert!(
        matches!(
            events.as_slice(),
            [
                SurfaceEvent::PointerDown(_),
                SurfaceEvent::PointerMove(_),
                SurfaceEvent::PointerUp(_),
                SurfaceEvent::CaptureEnded(CaptureEndReason::Released),
                SurfaceEvent::KeyDown(_),
                SurfaceEvent::KeyUp(_),
                SurfaceEvent::PointerMove(_),
                SurfaceEvent::Scroll(_)
            ]
        ),
        "{events:?}"
    );
}

#[test]
fn keyboard_release_completes_before_dispatch_returns() {
    let (mut app, mut window, view) = setup(Host::default());
    window.dispatch_input(button(true, 20.), &mut app);
    window.dispatch_input(
        InputEvent::Key {
            key: InputKey::Escape,
            state: KeyState::Pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        },
        &mut app,
    );
    assert!(!window.has_pointer_capture());
    assert!(matches!(
        view.read(&app).unwrap().events.as_slice(),
        [
            SurfaceEvent::PointerDown(_),
            SurfaceEvent::KeyDown(_),
            SurfaceEvent::CaptureEnded(CaptureEndReason::Released)
        ]
    ));
    window.dispatch_input(button(false, 20.), &mut app);
    let events = &view.read(&app).unwrap().events;
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, SurfaceEvent::CaptureEnded(_)))
            .count(),
        1
    );
    assert!(!events.iter().any(|e| matches!(e, SurfaceEvent::Click(_))));
}

#[test]
fn detach_and_focus_loss_end_capture_once() {
    for reason in [CaptureEndReason::Unmounted, CaptureEndReason::FocusLost] {
        let (mut app, mut window, view) = setup(Host::default());
        window.dispatch_input(button(true, 20.), &mut app);
        if reason == CaptureEndReason::Unmounted {
            view.update(&mut app, |s, cx| {
                s.hidden = true;
                cx.notify();
            });
        } else {
            window.focus_lost(&mut app);
        }
        frame(&mut window, &mut app, &view);
        frame(&mut window, &mut app, &view);
        assert!(!window.has_pointer_capture());
        let events = &view.read(&app).unwrap().events;
        assert!(
            matches!(events.as_slice(),[SurfaceEvent::PointerDown(_),SurfaceEvent::CaptureEnded(r)] if *r==reason),
            "{events:?}"
        );
    }
}
