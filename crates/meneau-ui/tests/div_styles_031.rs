//! Integration tests for 0.3.1 `Div` & overlay/scroll container gradients and layered shadows.

use meneau_core::{
    BoxShadow, Color, ConicGradient, Corners, FallbackReason, Gradient, InputEvent, Insets, Length,
    LinearGradient, Point, PointerContact, PointerEvent, PointerId, RadialGradient, SceneCommand,
    Size,
};
use meneau_ui::runtime::{
    AnyView, AppContext, Entity, IntoNode, MonospaceEstimateMeasurer, Node, ScrollViewModel,
    Signal, ToastKind, Ui, View, WindowContext, dialog, div, modal, scroll_view, toast,
};

#[test]
fn div_linear_radial_conic_gradients_hover_override_and_paint_slot_preservation() {
    struct RealGradientView {
        solid_sig: Signal<Color>,
        grad_sig: Signal<Gradient>,
    }

    impl View for RealGradientView {
        fn view(&self, ui: &Ui<Self>) -> Node {
            let linear = LinearGradient::new(Point::ZERO, Point::new(1.0, 1.0))
                .with_stop(0.0, Color::rgb(255, 0, 0))
                .with_stop(1.0, Color::rgb(0, 0, 255));
            let radial = RadialGradient::new(Point::new(0.5, 0.5), Point::new(0.5, 0.5))
                .with_stop(0.0, Color::WHITE)
                .with_stop(1.0, Color::BLACK);
            let conic = ConicGradient::new(Point::new(0.5, 0.5), 0.0)
                .with_stop(0.0, Color::rgb(0, 200, 100))
                .with_stop(1.0, Color::rgb(100, 0, 200));
            let hover_grad = LinearGradient::new(Point::ZERO, Point::new(1.0, 0.0))
                .with_stop(0.0, Color::rgb(250, 250, 0))
                .with_stop(1.0, Color::rgb(250, 120, 0));

            div()
                .size_full()
                .flex_col()
                .child(
                    div()
                        .key("hoverable")
                        .w(100.0)
                        .h(40.0)
                        .bg(Color::BLACK)
                        .bg_gradient(linear)
                        .hover_bg_gradient(hover_grad)
                        .on_activate(ui.action(|_, _| {})),
                )
                .child(
                    div()
                        .w(100.0)
                        .h(40.0)
                        .rounded_corners(Corners::new(12.0, 4.0, 8.0, 0.0))
                        .bg_gradient(radial),
                )
                .child(div().w(100.0).h(40.0).rounded(6.0).bg_gradient(conic))
                .child(
                    div()
                        .w(100.0)
                        .h(40.0)
                        .bg_gradient_signal(self.grad_sig.clone()),
                )
                .child(div().w(100.0).h(40.0).bg(self.solid_sig.clone()))
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let mut window = WindowContext::new(Size::new(200.0, 260.0), 1.0);
    let solid_sig = cx.signal(Color::rgb(10, 20, 30));
    let grad_sig = cx.signal(Gradient::from(
        LinearGradient::new(Point::ZERO, Point::new(0.0, 1.0))
            .with_stop(0.0, Color::rgb(1, 2, 3))
            .with_stop(1.0, Color::rgb(4, 5, 6)),
    ));
    let view = cx.new_entity(|_| RealGradientView {
        solid_sig: solid_sig.clone(),
        grad_sig: grad_sig.clone(),
    });
    let root = AnyView::from_view(view);

    let f0 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f0.token);

    let grad_count = f0
        .scene
        .commands()
        .iter()
        .filter(|c| matches!(c, SceneCommand::GradientRect { .. }))
        .count();
    assert_eq!(grad_count, 4);
    assert!(
        f0.scene
            .commands()
            .iter()
            .any(|c| matches!(c, SceneCommand::PushRoundedClip { .. }))
    );

    // S08: Solid Signal<Color> update MUST keep the zero-layout, zero-rebuild PaintSlot fast path!
    solid_sig.set(Color::rgb(40, 50, 60), &mut cx);
    let f_solid = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f_solid.token);
    assert_eq!(f_solid.report.views_rebuilt, 0);
    assert_eq!(f_solid.report.layout_passes, 0);
    assert_eq!(f_solid.report.paint_slots_changed, 1);
    assert!(f_solid.report.fallback.is_none());

    // S07: Reactive Signal<Gradient> update refreshes via UnsupportedBinding fallback.
    grad_sig.set(
        Gradient::from(
            LinearGradient::new(Point::ZERO, Point::new(1.0, 0.0))
                .with_stop(0.0, Color::rgb(90, 80, 70))
                .with_stop(1.0, Color::rgb(60, 50, 40)),
        ),
        &mut cx,
    );
    let f_grad = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f_grad.token);
    assert_eq!(
        f_grad.report.fallback,
        Some(FallbackReason::UnsupportedBinding)
    );

    // S06: Hovering over "hoverable" overrides with hover_bg_gradient; leaving restores base gradient.
    window.dispatch_input(
        InputEvent::Pointer(PointerEvent::Moved {
            pointer_id: PointerId::MOUSE,
            position: Point::new(20.0, 20.0),
            contact: PointerContact::NONE,
        }),
        &mut cx,
    );
    let f_hover = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f_hover.token);
    assert_ne!(f_hover.scene, f_grad.scene);

    window.dispatch_input(
        InputEvent::Pointer(PointerEvent::Moved {
            pointer_id: PointerId::MOUSE,
            position: Point::new(190.0, 250.0),
            contact: PointerContact::NONE,
        }),
        &mut cx,
    );
    let f_leave = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f_leave.token);
    assert_eq!(f_leave.scene, f_grad.scene);
}

#[test]
fn layered_shadows_stack_in_css_order_and_expand_offscreen_cull_bounds() {
    struct ShadowView {
        scroll: Entity<ScrollViewModel>,
    }

    impl View for ShadowView {
        fn view(&self, _: &Ui<Self>) -> Node {
            let s_replaced = BoxShadow::new(Color::rgb(99, 99, 99), Point::ZERO, 2.0, 0.0);
            let s_top = BoxShadow::new(Color::rgb(10, 0, 0), Point::new(0.0, 2.0), 4.0, 0.0);
            let s_mid = BoxShadow::new(Color::rgb(0, 20, 0), Point::new(0.0, 6.0), 12.0, 0.0);
            let s_back = BoxShadow::new(Color::rgb(0, 0, 30), Point::new(0.0, 12.0), 24.0, 2.0);
            // Body is completely above clipped container (top = -50, h = 30 -> -50..-20),
            // but its shadow has y-offset +40 and blur 10 -> reaches y = +10 inside clip!
            let s_reaching_into_clip =
                BoxShadow::new(Color::rgb(77, 88, 99), Point::new(0.0, 40.0), 10.0, 0.0);

            let panel_grad = LinearGradient::new(Point::ZERO, Point::new(1.0, 1.0))
                .with_stop(0.0, Color::rgb(20, 24, 32))
                .with_stop(1.0, Color::rgb(32, 38, 48));

            div()
                .size_full()
                .child(
                    // S09 + S10: .shadow() replaces prior shadow; .shadows() + .add_shadow() stack in CSS reverse order.
                    div()
                        .w(80.0)
                        .h(40.0)
                        .shadow(s_replaced)
                        .shadow(s_top)
                        .shadows([s_top, s_mid])
                        .add_shadow(s_back),
                )
                .child(
                    // S12: .clear_shadows() removes all shadows.
                    div().w(40.0).h(20.0).shadow(s_replaced).clear_shadows(),
                )
                .child(
                    // S11: Clipped container with offscreen child whose shadow extends into visible clip.
                    div().w(100.0).h(60.0).clip().child(
                        div()
                            .absolute()
                            .inset(Insets {
                                top: Length::px(-50.0),
                                right: Length::AUTO,
                                bottom: Length::AUTO,
                                left: Length::px(10.0),
                            })
                            .w(40.0)
                            .h(30.0)
                            .shadow(s_reaching_into_clip),
                    ),
                )
                .child(
                    scroll_view(&self.scroll)
                        .w(80.0)
                        .h(40.0)
                        .bg_gradient(panel_grad.clone())
                        .shadows([s_top]),
                )
                .child(
                    toast("Saved")
                        .kind(ToastKind::Success)
                        .panel_bg_gradient(panel_grad.clone())
                        .panel_shadows([s_mid]),
                )
                .child(
                    modal(true, "Modal", div().w(60.0).h(40.0))
                        .panel_bg_gradient(panel_grad.clone())
                        .panel_shadows([s_back]),
                )
                .child(
                    dialog("Confirm")
                        .panel_bg_gradient(panel_grad)
                        .panel_shadows([s_top]),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let mut window = WindowContext::new(Size::new(320.0, 280.0), 1.0);
    let scroll = cx.new_entity(ScrollViewModel::new);
    let view = cx.new_entity(|_| ShadowView { scroll });
    let root = AnyView::from_view(view);

    let f0 = window.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.acknowledge_frame(&mut cx, f0.token);

    let shadow_colors: Vec<Color> = f0
        .scene
        .commands()
        .iter()
        .filter_map(|cmd| match cmd {
            SceneCommand::ShadowRect { color, .. } => Some(*color),
            _ => None,
        })
        .collect();

    // First 3 shadows come from the 3-layer card in reverse CSS order: back (blue=30), mid (green=20), top (red=10).
    assert_eq!(
        &shadow_colors[..3],
        &[
            Color::rgb(0, 0, 30),
            Color::rgb(0, 20, 0),
            Color::rgb(10, 0, 0),
        ]
    );
    // Replaced/cleared shadow (99, 99, 99) never appears!
    assert!(!shadow_colors.contains(&Color::rgb(99, 99, 99)));
    // Offscreen child whose shadow extends into clip (77, 88, 99) IS emitted!
    assert!(shadow_colors.contains(&Color::rgb(77, 88, 99)));
}
