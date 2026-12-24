//! Integration tests for 0.3.1 listener-relative pointer coordinates (`local_position`, `bounds`,
//! `is_inside`), `Transaction::capture_drag` + `Div::on_capture_end`, clipped `Surface` region
//! origin stability, semantic synthetic click coordinates, and `LocalFileDropEvent`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use meneau_core::{
    A11yAction, A11yActionKind, A11yNode, Accessibility, AccessibilityRole, ClickCount,
    FileDropEvent, InputEvent, Insets, Length, Modifiers, Point, PointerButton, PointerContact,
    PointerEvent, PointerId, Rect, ScrollDelta, Size,
};
use meneau_ui::runtime::{
    AnyView, AppContext, CaptureEndReason, ClickEvent, HitRegion, IntoNode, LocalFileDropEvent,
    MonospaceEstimateMeasurer, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Node, Painter,
    ScrollEvent, Surface, SurfaceContext, SurfaceError, SurfaceEvent, Ui, View, WindowContext, div,
    surface,
};

fn find_a11y_label(nodes: &[A11yNode], label: &str) -> Option<meneau_core::ElementId> {
    for node in nodes {
        if node.label.as_deref() == Some(label) {
            return Some(node.id);
        }
        if let Some(found) = find_a11y_label(&node.children, label) {
            return Some(found);
        }
    }
    None
}

#[derive(Clone, Debug, PartialEq)]
struct SeenCoords {
    tag: &'static str,
    position: Point,
    local: Point,
    bounds: Rect,
    inside: bool,
}

#[test]
fn three_level_capture_and_bubble_localize_to_current_target_bounds() {
    struct Nested {
        log: Rc<RefCell<Vec<SeenCoords>>>,
    }

    impl View for Nested {
        fn view(&self, ui: &Ui<Self>) -> Node {
            let log1 = self.log.clone();
            let log2 = self.log.clone();
            let log3 = self.log.clone();
            let log4 = self.log.clone();
            let log5 = self.log.clone();
            let log6 = self.log.clone();

            div()
                .size_full()
                .items_start()
                .child(
                    div()
                        .key("outer")
                        .w(300.0)
                        .h(200.0)
                        .p(20.0)
                        .on_mouse_down_capture(ui.action_with(move |_, ev: &MouseDownEvent, _| {
                            log1.borrow_mut().push(SeenCoords {
                                tag: "outer_down_capture",
                                position: ev.position,
                                local: ev.local_position,
                                bounds: ev.bounds,
                                inside: ev.is_inside(),
                            });
                        }))
                        .on_click(ui.action_with(move |_, ev: &ClickEvent, _| {
                            log2.borrow_mut().push(SeenCoords {
                                tag: "outer_click_bubble",
                                position: ev.position,
                                local: ev.local_position,
                                bounds: ev.bounds,
                                inside: ev.is_inside(),
                            });
                        }))
                        .child(
                            div()
                                .key("middle")
                                .w(200.0)
                                .h(140.0)
                                .p(15.0)
                                .on_mouse_down_capture(ui.action_with(
                                    move |_, ev: &MouseDownEvent, _| {
                                        log3.borrow_mut().push(SeenCoords {
                                            tag: "middle_down_capture",
                                            position: ev.position,
                                            local: ev.local_position,
                                            bounds: ev.bounds,
                                            inside: ev.is_inside(),
                                        });
                                    },
                                ))
                                .on_scroll(ui.action_with(move |_, ev: &ScrollEvent, _| {
                                    log4.borrow_mut().push(SeenCoords {
                                        tag: "middle_scroll",
                                        position: ev.position,
                                        local: ev.local_position,
                                        bounds: ev.bounds,
                                        inside: ev.is_inside(),
                                    });
                                }))
                                .child(
                                    div()
                                        .key("inner")
                                        .w(100.0)
                                        .h(80.0)
                                        .accessibility(
                                            Accessibility::new(AccessibilityRole::Button)
                                                .label("Inner"),
                                        )
                                        .on_mouse_down(ui.action_with(
                                            move |_, ev: &MouseDownEvent, _| {
                                                log5.borrow_mut().push(SeenCoords {
                                                    tag: "inner_down_bubble",
                                                    position: ev.position,
                                                    local: ev.local_position,
                                                    bounds: ev.bounds,
                                                    inside: ev.is_inside(),
                                                });
                                            },
                                        ))
                                        .on_click(ui.action_with(move |_, ev: &ClickEvent, _| {
                                            log6.borrow_mut().push(SeenCoords {
                                                tag: "inner_click",
                                                position: ev.position,
                                                local: ev.local_position,
                                                bounds: ev.bounds,
                                                inside: ev.is_inside(),
                                            });
                                        })),
                                ),
                        ),
                )
                .into_node()
        }
    }

    for scale in [1.0_f32, 1.25, 1.5, 2.0] {
        let mut cx = AppContext::new();
        let mut window = WindowContext::new(Size::new(320.0, 240.0), scale);
        let log = Rc::new(RefCell::new(Vec::new()));
        let entity = cx.new_entity(|_| Nested { log: log.clone() });
        let root = AnyView::from_view(entity);

        let f0 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        window.acknowledge_frame(&mut cx, f0.token);

        // Outer origin = (0, 0), Middle origin = (20, 20), Inner origin = (35, 35).
        // Click at logical (60, 75).
        let pt = Point::new(60.0, 75.0);
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Pressed {
                pointer_id: PointerId::MOUSE,
                position: pt,
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::NONE,
            }),
            &mut cx,
        );
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Released {
                pointer_id: PointerId::MOUSE,
                position: pt,
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: PointerContact::NONE,
            }),
            &mut cx,
        );
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Moved {
                pointer_id: PointerId::MOUSE,
                position: pt,
                contact: PointerContact::NONE,
            }),
            &mut cx,
        );
        window.dispatch_input(
            InputEvent::Scroll(ScrollDelta::Pixels { x: 0.0, y: -12.0 }),
            &mut cx,
        );

        let entries = log.borrow().clone();
        assert_eq!(entries.len(), 6);
        assert_eq!(entries[0].tag, "outer_down_capture");
        assert_eq!(entries[0].local, Point::new(60.0, 75.0));
        assert_eq!(entries[0].bounds, Rect::new(0.0, 0.0, 300.0, 200.0));

        assert_eq!(entries[1].tag, "middle_down_capture");
        assert_eq!(entries[1].local, Point::new(40.0, 55.0));
        assert_eq!(entries[1].bounds, Rect::new(20.0, 20.0, 200.0, 140.0));

        assert_eq!(entries[2].tag, "inner_down_bubble");
        assert_eq!(entries[2].local, Point::new(25.0, 40.0));
        assert_eq!(entries[2].bounds, Rect::new(35.0, 35.0, 100.0, 80.0));

        assert_eq!(entries[3].tag, "inner_click");
        assert_eq!(entries[3].local, Point::new(25.0, 40.0));

        assert_eq!(entries[4].tag, "outer_click_bubble");
        assert_eq!(entries[4].local, Point::new(60.0, 75.0));

        assert_eq!(entries[5].tag, "middle_scroll");
        assert_eq!(entries[5].local, Point::new(40.0, 55.0));
        assert!(entries.iter().all(|e| e.inside));

        // Semantic A11y Click synthesizes target center -> local_position == (50, 40) on inner (100x80).
        log.borrow_mut().clear();
        let tree = window.accessibility().unwrap();
        let inner_id = find_a11y_label(std::slice::from_ref(&tree.root), "Inner").unwrap();
        assert!(window.accessibility_action(
            A11yAction {
                target: inner_id,
                kind: A11yActionKind::Click,
            },
            &mut cx,
        ));
        let a11y_clicks = log.borrow().clone();
        assert_eq!(a11y_clicks[0].tag, "inner_click");
        assert_eq!(a11y_clicks[0].local, Point::new(50.0, 40.0));
    }
}

#[test]
fn div_capture_drag_tracks_negative_and_out_of_bounds_coords_and_unmount_terminates_cleanly() {
    struct DragHarness {
        mounted: bool,
        offset_x: f32,
        moves: Rc<RefCell<Vec<(Point, bool)>>>,
        ended: Rc<RefCell<Vec<CaptureEndReason>>>,
        underneath_clicked: Rc<RefCell<bool>>,
    }

    impl View for DragHarness {
        fn view(&self, ui: &Ui<Self>) -> Node {
            let moves = self.moves.clone();
            let ended = self.ended.clone();
            let under = self.underneath_clicked.clone();

            let mut root =
                div()
                    .size_full()
                    .child(
                        div()
                            .key("underneath")
                            .w(200.0)
                            .h(200.0)
                            .on_click(ui.action_with(move |_, _: &ClickEvent, _| {
                                *under.borrow_mut() = true;
                            })),
                    );

            if self.mounted {
                let on_drag_move = ui.action_with(move |_, ev: &MouseMoveEvent, _| {
                    moves.borrow_mut().push((ev.local_position, ev.is_inside()));
                });
                let on_drag_up = ui.action_with(|_, _: &MouseUpEvent, _| {});
                root = root.child(
                    div()
                        .key("knob")
                        .absolute()
                        .inset(Insets {
                            top: Length::px(40.0),
                            right: Length::AUTO,
                            bottom: Length::AUTO,
                            left: Length::px(self.offset_x),
                        })
                        .w(50.0)
                        .h(30.0)
                        .on_mouse_down(ui.action_with(move |_, _: &MouseDownEvent, tx| {
                            tx.capture_drag(on_drag_move.clone(), on_drag_up.clone())
                                .unwrap();
                        }))
                        .on_capture_end(ui.action_with(move |_, reason: &CaptureEndReason, _| {
                            ended.borrow_mut().push(*reason);
                        })),
                );
            }
            root.into_node()
        }
    }

    let mut cx = AppContext::new();
    let mut window = WindowContext::new(Size::new(300.0, 240.0), 1.0);
    let moves = Rc::new(RefCell::new(Vec::new()));
    let ended = Rc::new(RefCell::new(Vec::new()));
    let underneath_clicked = Rc::new(RefCell::new(false));
    let view = cx.new_entity(|_| DragHarness {
        mounted: true,
        offset_x: 50.0,
        moves: moves.clone(),
        ended: ended.clone(),
        underneath_clicked: underneath_clicked.clone(),
    });
    let root = AnyView::from_view(view.clone());

    let f0 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f0.token);

    // Press inside knob at (60, 50) -> knob bounds are (50, 40, 50, 30).
    window.dispatch_input(
        InputEvent::Pointer(PointerEvent::Pressed {
            pointer_id: PointerId::MOUSE,
            position: Point::new(60.0, 50.0),
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: PointerContact::NONE,
        }),
        &mut cx,
    );

    // Drag outside left/top -> negative local coordinates (-40, -30), is_inside == false.
    window.dispatch_input(
        InputEvent::Pointer(PointerEvent::Moved {
            pointer_id: PointerId::MOUSE,
            position: Point::new(10.0, 10.0),
            contact: PointerContact::NONE,
        }),
        &mut cx,
    );
    // Relayout knob to x = 80 during active capture -> subsequent move uses updated bounds!
    view.update(&mut cx, |v, ecx| {
        v.offset_x = 80.0;
        ecx.notify();
    });
    let f1 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f1.token);

    window.dispatch_input(
        InputEvent::Pointer(PointerEvent::Moved {
            pointer_id: PointerId::MOUSE,
            position: Point::new(200.0, 100.0),
            contact: PointerContact::NONE,
        }),
        &mut cx,
    );

    assert_eq!(
        *moves.borrow(),
        vec![
            (Point::new(-40.0, -30.0), false),
            (Point::new(120.0, 60.0), false),
        ]
    );

    // Unmount knob while capture is active -> fires CaptureEndReason::Unmounted and never clicks underneath!
    view.update(&mut cx, |v, ecx| {
        v.mounted = false;
        ecx.notify();
    });
    let f2 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f2.token);
    assert_eq!(*ended.borrow(), vec![CaptureEndReason::Unmounted]);

    window.dispatch_input(
        InputEvent::Pointer(PointerEvent::Released {
            pointer_id: PointerId::MOUSE,
            position: Point::new(20.0, 20.0),
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: PointerContact::NONE,
        }),
        &mut cx,
    );
    assert!(!*underneath_clicked.borrow());
}

#[test]
fn clipped_surface_region_preserves_unclipped_region_origin_and_local_file_drop() {
    struct ClippedCanvas {
        action: meneau_ui::runtime::UiAction<SurfaceEvent>,
    }

    impl Surface for ClippedCanvas {
        type State = ();
        type Prepared = ();

        fn prepare(
            &self,
            _: &mut Self::State,
            cx: &mut SurfaceContext<'_>,
        ) -> Result<Self::Prepared, SurfaceError> {
            let b = cx.bounds();
            // Region starts 20px left of surface bounds (partially scrolled out of view).
            let region_rect = Rect::new(b.x - 20.0, b.y + 10.0, 100.0, 40.0);
            cx.register_region(
                HitRegion::new("partially_clipped", region_rect).on_input(self.action.clone()),
            )?;
            Ok(())
        }

        fn draw(&self, _: &Self::Prepared, _: &mut Painter<'_>) -> Result<(), SurfaceError> {
            Ok(())
        }
    }

    type DropTrace = (Option<Point>, Rect, bool);

    struct SurfaceAndDropView {
        surface_locals: Rc<RefCell<Vec<(Point, Rect)>>>,
        drops: Rc<RefCell<Vec<DropTrace>>>,
    }

    impl View for SurfaceAndDropView {
        fn view(&self, ui: &Ui<Self>) -> Node {
            let sl = self.surface_locals.clone();
            let dl = self.drops.clone();
            let action = ui.action_with(move |_, ev: &SurfaceEvent, _| {
                if let SurfaceEvent::Click(click) = ev {
                    sl.borrow_mut().push((click.local_position, click.bounds));
                }
            });

            div()
                .size_full()
                .p(30.0)
                .child(
                    div()
                        .key("drop_zone")
                        .w(180.0)
                        .h(120.0)
                        .on_file_drop_local(ui.action_with(move |_, ev: &LocalFileDropEvent, _| {
                            dl.borrow_mut()
                                .push((ev.local_position, ev.bounds, ev.is_inside()));
                        }))
                        .child(
                            surface("surf", ClippedCanvas { action })
                                .size(Size::new(120.0, 80.0))
                                .clip(),
                        ),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let mut window = WindowContext::new(Size::new(260.0, 200.0), 1.0);
    let surface_locals = Rc::new(RefCell::new(Vec::new()));
    let drops = Rc::new(RefCell::new(Vec::new()));
    let view = cx.new_entity(|_| SurfaceAndDropView {
        surface_locals: surface_locals.clone(),
        drops: drops.clone(),
    });
    let root = AnyView::from_view(view);

    let f0 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f0.token);

    // Surface bounds = (30, 30, 120, 80). Region bounds = (10, 40, 100, 40).
    // 1. File drop before any cursor move -> local_position is None.
    window.dispatch_input(
        InputEvent::FileDrop(FileDropEvent::Dropped {
            path: PathBuf::from("no_cursor.txt"),
        }),
        &mut cx,
    );
    assert_eq!(drops.borrow()[0].0, None);
    assert!(!drops.borrow()[0].2);

    // 2. Click at x = 20, y = 50 (outside surface clip [30..150], even though inside unclipped region [10..110]) -> NOT hit!
    for ev in [
        PointerEvent::Pressed {
            pointer_id: PointerId::MOUSE,
            position: Point::new(20.0, 50.0),
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: PointerContact::NONE,
        },
        PointerEvent::Released {
            pointer_id: PointerId::MOUSE,
            position: Point::new(20.0, 50.0),
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: PointerContact::NONE,
        },
    ] {
        window.dispatch_input(InputEvent::Pointer(ev), &mut cx);
    }
    assert!(surface_locals.borrow().is_empty());

    // 3. Click at x = 45, y = 55 (inside clipped visible part) -> hit, AND local_position is relative to unclipped region (10, 40) => (35, 15)!
    for ev in [
        PointerEvent::Moved {
            pointer_id: PointerId::MOUSE,
            position: Point::new(45.0, 55.0),
            contact: PointerContact::NONE,
        },
        PointerEvent::Pressed {
            pointer_id: PointerId::MOUSE,
            position: Point::new(45.0, 55.0),
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: PointerContact::NONE,
        },
        PointerEvent::Released {
            pointer_id: PointerId::MOUSE,
            position: Point::new(45.0, 55.0),
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: PointerContact::NONE,
        },
    ] {
        window.dispatch_input(InputEvent::Pointer(ev), &mut cx);
    }
    assert_eq!(
        *surface_locals.borrow(),
        vec![(Point::new(35.0, 15.0), Rect::new(10.0, 40.0, 100.0, 40.0))]
    );

    // 4. File drop with known cursor at (45, 55) on drop_zone (30, 30, 180, 120) -> local_position = Some((15, 25)), inside = true!
    window.dispatch_input(
        InputEvent::FileDrop(FileDropEvent::Dropped {
            path: PathBuf::from("at_cursor.txt"),
        }),
        &mut cx,
    );
    assert_eq!(drops.borrow()[1].0, Some(Point::new(15.0, 25.0)));
    assert!(drops.borrow()[1].2);

    let _ = Modifiers::NONE;
}
