//! Integration tests for 0.3.1 imperative `Transaction::{animate, animate_with, spring}`
//! and declarative `Div::transition`, virtual-clock determinism, preemption, `MotionPreference::Reduced`,
//! lifecycle cancellation, and zero-layout `PaintSlotId` fast-path preservation.

use std::time::{Duration, Instant};

use meneau_core::{
    ClickCount, Color, Corners, InputEvent, Point, PointerButton, PointerContact, PointerEvent,
    PointerId, Rect, SceneCommand, Size,
};
use meneau_ui::{
    AnimationSpec, Easing, MotionPreference, SpringConfig, Transition,
    runtime::{
        AnimationId, AnyView, AppContext, BoundsSnapshot, Entity, IntoNode,
        MonospaceEstimateMeasurer, Node, ScrollViewModel, Signal, TaskScope, Ui, View,
        VirtualClock, WindowContext, div, observe_bounds, scroll_view, text,
    },
};

fn click(window: &mut WindowContext, cx: &mut AppContext, x: f32, y: f32) {
    for ev in [
        PointerEvent::Pressed {
            pointer_id: PointerId::MOUSE,
            position: Point::new(x, y),
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: PointerContact::NONE,
        },
        PointerEvent::Released {
            pointer_id: PointerId::MOUSE,
            position: Point::new(x, y),
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: PointerContact::NONE,
        },
    ] {
        window.dispatch_input(InputEvent::Pointer(ev), cx);
    }
}

#[test]
fn virtual_clock_linear_tween_matches_exact_timeline_and_stops_waking_when_done() {
    struct OpacityApp {
        alpha: Signal<f32>,
    }

    impl View for OpacityApp {
        fn view(&self, ui: &Ui<Self>) -> Node {
            div()
                .size_full()
                .child(
                    div()
                        .key("start")
                        .w(60.0)
                        .h(30.0)
                        .on_activate(ui.action(|this, tx| {
                            // Intentionally drop AnimationId to verify non-cancelling handle semantics!
                            let _id: AnimationId = tx
                                .animate(&this.alpha, 1.0, Duration::from_millis(200))
                                .unwrap();
                            assert!(tx.is_animating(&this.alpha));
                        })),
                )
                .child(div().w(80.0).h(40.0).opacity(self.alpha.clone()))
                .into_node()
        }
    }

    let t0 = Instant::now();
    let clock = VirtualClock::new(t0);
    let mut cx = AppContext::with_clock(clock.clone());
    let mut window = WindowContext::new(Size::new(200.0, 120.0), 1.0);
    let alpha = cx.signal(0.0_f32);
    let view = cx.new_entity(|_| OpacityApp {
        alpha: alpha.clone(),
    });
    let root = AnyView::from_view(view);

    let f0 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f0.token);

    click(&mut window, &mut cx, 10.0, 10.0);
    // Commit the pointer hover/press interaction frame at t=0 before stepping animation ticks.
    let f_click = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f_click.token);
    assert_eq!(alpha.get(&cx), Some(0.0));

    let checkpoints = [
        (25_u64, 0.125_f32),
        (25, 0.25),
        (50, 0.5),
        (50, 0.75),
        (50, 1.0),
        (300, 1.0),
    ];
    for (step_ms, expected) in checkpoints {
        clock.advance(Duration::from_millis(step_ms));
        let deadline = cx.update_foreground(clock.now());
        let val = alpha.get(&cx).unwrap();
        assert!(
            (val - expected).abs() < 1e-4,
            "expected {expected}, got {val}"
        );
        // Same-timestamp update_foreground is idempotent (M02).
        let _ = cx.update_foreground(clock.now());
        assert_eq!(alpha.get(&cx), Some(val));

        if expected < 1.0 {
            assert!(deadline.is_some());
            let frame =
                window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
            window.acknowledge_frame(&mut cx, frame.token);
            // M25: Zero-layout, zero-view-rebuild PaintSlot fast path!
            assert_eq!(frame.report.views_rebuilt, 0);
            assert_eq!(frame.report.nodes_laid_out, 0);
            assert_eq!(frame.report.layout_passes, 0);
            assert_eq!(frame.report.full_scene_clones, 0);
            assert_eq!(frame.report.paint_slots_changed, 1);
            assert!(frame.report.fallback.is_none());
        } else {
            // M18: Completed animation returns None deadline (no perpetual wake!).
            assert!(deadline.is_none());
        }
    }
}

#[test]
fn preemption_user_set_stale_cancel_spring_retarget_and_reduced_motion() {
    struct ControlView {
        pos: Signal<f32>,
        first_id: Option<AnimationId>,
        second_id: Option<AnimationId>,
    }

    impl View for ControlView {
        fn view(&self, ui: &Ui<Self>) -> Node {
            div()
                .size_full()
                .flex_row()
                .child(div().w(30.0).h(30.0).on_activate(ui.action(|this, tx| {
                    this.first_id = Some(
                        tx.animate_with(
                            &this.pos,
                            100.0,
                            AnimationSpec::new(Duration::from_millis(100))
                                .delay(Duration::from_millis(20))
                                .easing(Easing::Linear),
                        )
                        .unwrap(),
                    );
                })))
                .child(div().w(30.0).h(30.0).on_activate(ui.action(|this, tx| {
                    // Reverse preempt to 0.0 over 100ms, then try cancelling stale first_id!
                    this.second_id = Some(
                        tx.animate(&this.pos, 0.0, Duration::from_millis(100))
                            .unwrap(),
                    );
                    if let Some(stale) = this.first_id {
                        assert_eq!(tx.cancel_animation(stale), Ok(false));
                    }
                })))
                .child(div().w(30.0).h(30.0).on_activate(ui.action(|this, tx| {
                    let _ = tx.spring(
                        &this.pos,
                        50.0,
                        SpringConfig::new().stiffness(200.0).damping(24.0),
                    );
                })))
                .into_node()
        }
    }

    let t0 = Instant::now();
    let clock = VirtualClock::new(t0);
    let mut cx = AppContext::with_clock(clock.clone());
    let mut window = WindowContext::new(Size::new(200.0, 80.0), 1.0);
    let pos = cx.signal(0.0_f32);
    let view = cx.new_entity(|_| ControlView {
        pos: pos.clone(),
        first_id: None,
        second_id: None,
    });
    let root = AnyView::from_view(view.clone());

    let f0 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f0.token);

    // M04: Start delayed tween (20ms delay + 100ms linear to 100.0).
    click(&mut window, &mut cx, 10.0, 10.0);
    clock.advance(Duration::from_millis(15));
    cx.update_foreground(clock.now());
    assert_eq!(pos.get(&cx), Some(0.0));

    // At 20ms + 50ms = 70ms -> midpoint 50.0!
    clock.advance(Duration::from_millis(55));
    cx.update_foreground(clock.now());
    assert!((pos.get(&cx).unwrap() - 50.0).abs() < 1e-3);

    // M08 + M10: Preempt back toward 0.0; stale first_id cancel returns Ok(false) and keeps new animation!
    click(&mut window, &mut cx, 45.0, 10.0);
    assert!((pos.get(&cx).unwrap() - 50.0).abs() < 1e-3);
    clock.advance(Duration::from_millis(50));
    cx.update_foreground(clock.now());
    assert!((pos.get(&cx).unwrap() - 25.0).abs() < 1e-3);

    // M11: User Signal::set immediately cancels in-flight animation and is never overwritten!
    pos.set(77.0, &mut cx);
    clock.advance(Duration::from_millis(50));
    assert!(cx.update_foreground(clock.now()).is_none());
    assert_eq!(pos.get(&cx), Some(77.0));

    // M09 + M17: Start spring toward 50.0; step 40ms, then switch AppContext to MotionPreference::Reduced -> snaps immediately to 50.0!
    click(&mut window, &mut cx, 75.0, 10.0);
    clock.advance(Duration::from_millis(40));
    cx.update_foreground(clock.now());
    let mid_spring = pos.get(&cx).unwrap();
    assert!(mid_spring < 77.0 && mid_spring > 50.0);

    cx.set_motion_preference(MotionPreference::Reduced);
    assert_eq!(pos.get(&cx), Some(50.0));
    assert!(cx.update_foreground(clock.now()).is_none());

    // ScrollViewModel smooth_scroll_to also respects MotionPreference::Reduced by snapping immediately!
    struct ScrollHarness(Entity<ScrollViewModel>);
    impl View for ScrollHarness {
        fn view(&self, _: &Ui<Self>) -> Node {
            scroll_view(&self.0)
                .w(100.0)
                .h(100.0)
                .child(div().w(100.0).h(500.0))
                .into_node()
        }
    }
    let scroll = cx.new_entity(ScrollViewModel::new);
    let scroll_root = AnyView::from_view(cx.new_entity(|_| ScrollHarness(scroll.clone())));
    let fs = window.render_root_incremental(&scroll_root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, fs.token);
    scroll.update(&mut cx, |s, ecx| {
        s.smooth_scroll_to(180.0, ecx);
    });
    assert!((scroll.read(&cx).unwrap().offset_y() - 180.0).abs() < 1e-4);
    assert!(!scroll.read(&cx).unwrap().is_animating());
}

#[test]
fn retained_div_transition_survives_rebuilds_rolls_back_discarded_frames_and_flags_unkeyed() {
    struct CardView {
        toggled: bool,
    }

    impl View for CardView {
        fn view(&self, _: &Ui<Self>) -> Node {
            let bg = if self.toggled {
                Color::rgb(200, 100, 0)
            } else {
                Color::rgb(0, 100, 200)
            };
            let opacity = if self.toggled { 0.4 } else { 1.0 };

            div()
                .size_full()
                .child(
                    div()
                        .key("card")
                        .w(100.0)
                        .h(50.0)
                        .bg(bg)
                        .opacity(opacity)
                        .transition(
                            Transition::new(Duration::from_millis(100))
                                .background()
                                .opacity(),
                        ),
                )
                .child(
                    // Unkeyed Div with .transition(...) snaps immediately and increments diagnostic counter!
                    div()
                        .w(20.0)
                        .h(20.0)
                        .bg(bg)
                        .transition(Transition::new(Duration::from_millis(100)).background()),
                )
                .into_node()
        }
    }

    let t0 = Instant::now();
    let clock = VirtualClock::new(t0);
    let mut cx = AppContext::with_clock(clock.clone());
    let mut window = WindowContext::new(Size::new(220.0, 120.0), 1.0);
    let card = cx.new_entity(|_| CardView { toggled: false });
    let root = AnyView::from_view(card.clone());

    let f0 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f0.token);
    assert!(window.unkeyed_transition_count() >= 1);

    // Toggle state and render candidate frame, then RETRY (discard) it -> state rolls back cleanly (M23)!
    card.update(&mut cx, |c, ecx| {
        c.toggled = true;
        ecx.notify();
    });
    let discarded = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.retry_frame(&mut cx, discarded.token);

    // Advance virtual clock while unacknowledged/retried: no ghost transition may have been started!
    clock.advance(Duration::from_millis(50));
    assert_eq!(cx.update_foreground(clock.now()), None);

    // Now render and acknowledge the frame for real -> transition begins at t = 50ms from initial 1.0!
    let f1 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f1.token);
    let start_alpha = f1.scene.commands().iter().find_map(|c| match c {
        SceneCommand::PushOpacity { alpha } => Some(*alpha),
        _ => None,
    });
    assert!((start_alpha.unwrap() - 1.0).abs() < 1e-4);

    // Advance 50ms -> interpolated midway via PaintSlot fast path with ZERO view rebuilds & ZERO layout!
    clock.advance(Duration::from_millis(50));
    cx.update_foreground(clock.now());
    let f_mid = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f_mid.token);
    assert_eq!(f_mid.report.views_rebuilt, 0);
    assert_eq!(f_mid.report.layout_passes, 0);
    assert!(f_mid.report.paint_slots_changed >= 2);

    let mid_alpha = f_mid.scene.commands().iter().find_map(|c| match c {
        SceneCommand::PushOpacity { alpha } => Some(*alpha),
        _ => None,
    });
    assert!((mid_alpha.unwrap() - 0.7).abs() < 1e-3);

    // Midpoint retarget + retry: toggle back to `false` (target 1.0) in a candidate frame and
    // RETRY that frame, then revert `toggled = true` before re-rendering. The active in-flight
    // `1.0 -> 0.4` tween MUST NOT have been preempted or frozen at `0.7`!
    card.update(&mut cx, |c, ecx| {
        c.toggled = false;
        ecx.notify();
    });
    let mid_retried =
        window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.retry_frame(&mut cx, mid_retried.token);
    card.update(&mut cx, |c, ecx| {
        c.toggled = true;
        ecx.notify();
    });
    clock.advance(Duration::from_millis(25));
    assert!(cx.update_foreground(clock.now()).is_some());
    let f_three_quarters =
        window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f_three_quarters.token);
    let tq_alpha = f_three_quarters
        .scene
        .commands()
        .iter()
        .find_map(|c| match c {
            SceneCommand::PushOpacity { alpha } => Some(*alpha),
            _ => None,
        });
    assert!((tq_alpha.unwrap() - 0.55).abs() < 1e-3);

    // Advance past 100ms -> exact final target (opacity 0.4, bg (200, 100, 0)).
    clock.advance(Duration::from_millis(35));
    assert!(cx.update_foreground(clock.now()).is_none());
    let f_end = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f_end.token);
    let end_alpha = f_end.scene.commands().iter().find_map(|c| match c {
        SceneCommand::PushOpacity { alpha } => Some(*alpha),
        _ => None,
    });
    assert!((end_alpha.unwrap() - 0.4).abs() < 1e-4);
}

#[test]
fn large_tree_paint_slot_animations_run_with_zero_layout_and_unmount_cancels() {
    let total_nodes: usize = if cfg!(miri) { 48 } else { 10_000 };
    let animated_count: usize = if cfg!(miri) { 8 } else { 100 };

    struct GridBenchmark {
        signals: Vec<Signal<Color>>,
        total: usize,
    }

    impl View for GridBenchmark {
        fn view(&self, ui: &Ui<Self>) -> Node {
            let mut root =
                div()
                    .size_full()
                    .flex_wrap()
                    .child(
                        div()
                            .key("go")
                            .w(20.0)
                            .h(10.0)
                            .on_activate(ui.action(|this, tx| {
                                for sig in &this.signals {
                                    let _ = tx.animate(
                                        sig,
                                        Color::rgb(200, 220, 240),
                                        Duration::from_millis(100),
                                    );
                                }
                            })),
                    );
            for i in 0..self.total {
                let cell = if i < self.signals.len() {
                    div().w(4.0).h(4.0).bg(self.signals[i].clone())
                } else {
                    div().w(4.0).h(4.0).bg(Color::rgb(20, 20, 20))
                };
                root = root.child(cell.child(text("")));
            }
            root.into_node()
        }
    }

    let t0 = Instant::now();
    let clock = VirtualClock::new(t0);
    let mut cx = AppContext::with_clock(clock.clone());
    let win_scope = cx.open_window_scope();
    let mut window = WindowContext::new(Size::new(640.0, 480.0), 1.0);
    window.bind_scope(win_scope);

    let signals: Vec<Signal<Color>> = (0..animated_count)
        .map(|_| cx.signal(Color::rgb(20, 40, 60)))
        .collect();
    let grid: Entity<GridBenchmark> = cx.new_entity(|_| GridBenchmark {
        signals: signals.clone(),
        total: total_nodes,
    });
    let root = AnyView::from_view(grid);

    let f0 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f0.token);

    click(&mut window, &mut cx, 5.0, 5.0);
    let f_click = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f_click.token);

    clock.advance(Duration::from_millis(50));
    assert!(cx.update_foreground(clock.now()).is_some());

    let f1 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f1.token);
    assert_eq!(f1.report.views_rebuilt, 0);
    assert_eq!(f1.report.nodes_laid_out, 0);
    assert_eq!(f1.report.layout_passes, 0);
    assert_eq!(f1.report.full_scene_clones, 0);
    assert_eq!(f1.report.paint_slots_changed, animated_count as u64);

    // M14: Closing window scope cancels all window/view-scoped animations immediately!
    window.unmount(&mut cx);
    cx.close_window_scope(win_scope);
    clock.advance(Duration::from_millis(25));
    assert!(cx.update_foreground(clock.now()).is_none());
    let _ = TaskScope::App;
}

#[test]
fn delayed_zero_duration_tween_waits_full_delay_before_committing_and_supports_cancel_and_reduced_motion()
 {
    struct DelayedSnapView {
        value: Signal<f32>,
        active_id: Option<AnimationId>,
        last_animating: Option<bool>,
    }

    impl View for DelayedSnapView {
        fn view(&self, ui: &Ui<Self>) -> Node {
            div()
                .size_full()
                .flex_row()
                .child(div().w(40.0).h(40.0).on_activate(ui.action(|this, tx| {
                    this.active_id = Some(
                        tx.animate_with(
                            &this.value,
                            100.0,
                            AnimationSpec::new(Duration::ZERO).delay(Duration::from_millis(120)),
                        )
                        .unwrap(),
                    );
                    this.last_animating = Some(tx.is_animating(&this.value));
                })))
                .child(div().w(40.0).h(40.0).on_activate(ui.action(|this, tx| {
                    if let Some(id) = this.active_id.take() {
                        assert_eq!(tx.cancel_animation(id), Ok(true));
                    }
                    this.last_animating = Some(tx.is_animating(&this.value));
                })))
                .child(div().w(40.0).h(40.0).on_activate(ui.action(|this, tx| {
                    this.last_animating = Some(tx.is_animating(&this.value));
                })))
                .into_node()
        }
    }

    let t0 = Instant::now();
    let clock = VirtualClock::new(t0);
    let mut cx = AppContext::with_clock(clock.clone());
    let mut window = WindowContext::new(Size::new(160.0, 60.0), 1.0);
    let value = cx.signal(10.0_f32);
    let view = cx.new_entity(|_| DelayedSnapView {
        value: value.clone(),
        active_id: None,
        last_animating: None,
    });
    let root = AnyView::from_view(view.clone());

    let f0 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f0.token);

    // 1. Start zero-duration tween with 120ms delay.
    click(&mut window, &mut cx, 10.0, 10.0);
    assert!(cx.update_foreground(clock.now()).is_some());
    assert_eq!(value.get(&cx), Some(10.0));
    assert!(view.read(&cx).unwrap().active_id.is_some());
    assert_eq!(view.read(&cx).unwrap().last_animating, Some(true));

    // At t = 119ms: still holding `from` (10.0) and still active!
    clock.advance(Duration::from_millis(119));
    let d119 = cx.update_foreground(clock.now());
    assert!(d119.is_some());
    assert_eq!(value.get(&cx), Some(10.0));
    click(&mut window, &mut cx, 95.0, 10.0);
    assert_eq!(view.read(&cx).unwrap().last_animating, Some(true));

    // At t = 120ms: delay expires, commits `to` (100.0) once and clears deadline!
    clock.advance(Duration::from_millis(1));
    let d120 = cx.update_foreground(clock.now());
    assert_eq!(d120, None);
    assert_eq!(value.get(&cx), Some(100.0));
    click(&mut window, &mut cx, 95.0, 10.0);
    assert_eq!(view.read(&cx).unwrap().last_animating, Some(false));

    // 2. Reset to 10.0, start again, and cancel before 120ms -> never commits 100.0!
    value.set(10.0, &mut cx);
    click(&mut window, &mut cx, 10.0, 10.0);
    clock.advance(Duration::from_millis(60));
    assert!(cx.update_foreground(clock.now()).is_some());
    assert_eq!(value.get(&cx), Some(10.0));

    click(&mut window, &mut cx, 55.0, 10.0);
    assert_eq!(view.read(&cx).unwrap().last_animating, Some(false));
    clock.advance(Duration::from_millis(100));
    assert_eq!(cx.update_foreground(clock.now()), None);
    assert_eq!(value.get(&cx), Some(10.0));

    // 3. Under `MotionPreference::Reduced`, delayed zero-duration snaps immediately at t = 0!
    cx.set_motion_preference(MotionPreference::Reduced);
    click(&mut window, &mut cx, 10.0, 10.0);
    assert_eq!(value.get(&cx), Some(100.0));
    assert_eq!(view.read(&cx).unwrap().last_animating, Some(false));
    assert_eq!(cx.update_foreground(clock.now()), None);
}

#[test]
fn rounded_clipped_div_border_transition_synchronizes_clip_with_displayed_presentation_color() {
    struct ClippedBorderCard {
        active: bool,
        observed_clip: Option<Rect>,
    }

    impl View for ClippedBorderCard {
        fn view(&self, ui: &Ui<Self>) -> Node {
            let border = if self.active {
                Color::WHITE
            } else {
                Color::TRANSPARENT
            };
            div()
                .size_full()
                .child(
                    div()
                        .key("card")
                        .w(100.0)
                        .h(60.0)
                        .rounded(8.0)
                        .clip()
                        .bg(Color::rgb(30, 30, 30))
                        .border(4.0, border)
                        .transition(Transition::new(Duration::from_millis(100)).border_color())
                        .child(observe_bounds(
                            "inner",
                            div().size_full(),
                            ui.action_with(|this, snap: &BoundsSnapshot, _| {
                                this.observed_clip = Some(snap.clip);
                            }),
                        )),
                )
                .into_node()
        }
    }

    fn find_rounded_clip(cmds: &[SceneCommand]) -> Option<(Rect, Corners)> {
        cmds.iter().find_map(|c| match c {
            SceneCommand::PushRoundedClip { rect, radii } => Some((*rect, *radii)),
            _ => None,
        })
    }

    let t0 = Instant::now();
    let clock = VirtualClock::new(t0);
    let mut cx = AppContext::with_clock(clock.clone());
    let mut window = WindowContext::new(Size::new(200.0, 120.0), 1.0);
    let card = cx.new_entity(|_| ClippedBorderCard {
        active: false,
        observed_clip: None,
    });
    let root = AnyView::from_view(card.clone());

    // Frame 0: border is TRANSPARENT -> clip is full un-inset (0, 0, 100, 60) with radius 8.0.
    let f0 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f0.token);
    assert_eq!(
        find_rounded_clip(f0.scene.commands()),
        Some((Rect::new(0.0, 0.0, 100.0, 60.0), Corners::all(8.0)))
    );
    assert_eq!(
        card.read(&cx).unwrap().observed_clip,
        Some(Rect::new(0.0, 0.0, 100.0, 60.0))
    );

    // Toggle `active = true` (target border = WHITE). At t = 0, displayed border alpha is STILL 0,
    // so neither prepaint child clip bounds nor scene rounded clip may inset prematurely!
    card.update(&mut cx, |c, ecx| {
        c.active = true;
        ecx.notify();
    });
    let f1 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f1.token);
    assert_eq!(
        find_rounded_clip(f1.scene.commands()),
        Some((Rect::new(0.0, 0.0, 100.0, 60.0), Corners::all(8.0)))
    );
    assert_eq!(
        card.read(&cx).unwrap().observed_clip,
        Some(Rect::new(0.0, 0.0, 100.0, 60.0))
    );

    // Advance 50ms -> displayed border alpha becomes > 0, triggering geometry rebuild to 0.5px inset!
    clock.advance(Duration::from_millis(50));
    assert!(cx.update_foreground(clock.now()).is_some());
    let f2 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f2.token);
    assert_eq!(
        find_rounded_clip(f2.scene.commands()),
        Some((Rect::new(0.5, 0.5, 99.0, 59.0), Corners::all(7.5)))
    );
    assert_eq!(
        card.read(&cx).unwrap().observed_clip,
        Some(Rect::new(0.5, 0.5, 99.0, 59.0))
    );

    // Advance to completion (100ms) -> border reaches opaque WHITE and clip stays inset!
    clock.advance(Duration::from_millis(60));
    assert_eq!(cx.update_foreground(clock.now()), None);
    let f3 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f3.token);
    assert_eq!(
        find_rounded_clip(f3.scene.commands()),
        Some((Rect::new(0.5, 0.5, 99.0, 59.0), Corners::all(7.5)))
    );
}
