//! Unit tests for [`WindowContext`], [`Div`], [`TextElement`], and event dispatch.

use super::text_measure::measure_text_leaf;
use super::*;
use crate::runtime::{Entity, IntoNode, Node, Ui, View};
use meneau_core::{Element, InputEvent, KeyState, Length, Pixels, PointerEvent, SceneCommand, px};

#[derive(Clone, Debug)]
struct ToggleAction;

impl KeyAction for ToggleAction {
    fn action_name(&self) -> &'static str {
        "test::toggle"
    }

    fn boxed_clone(&self) -> Box<dyn KeyAction> {
        Box::new(self.clone())
    }
}

struct CounterView {
    count: i32,
    focus_id: FocusId,
    status: crate::runtime::Signal<SharedString>,
}

impl View for CounterView {
    fn view(&self, cx: &Ui<Self>) -> Node {
        let theme = cx.theme();
        let weak = Some(cx.owner.clone());
        let weak_action = Some(cx.owner.clone());
        div()
            .size_full()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .bg(theme.background)
            .key_context("counter")
            .track_focus(self.focus_id)
            .on_raw_action::<ToggleAction>(move |_, control, _, cx| {
                if let Some(entity) = weak_action.as_ref().and_then(|w| w.upgrade(cx)) {
                    entity.update(cx, |state, cx| {
                        state.count += 10;
                        cx.notify();
                    });
                }
                control.stop_propagation();
            })
            .child(
                button("Increment", theme)
                    .w(px(120.0))
                    .h(px(32.0))
                    .on_raw_click(move |_, _, _, cx| {
                        if let Some(entity) = weak.as_ref().and_then(|w| w.upgrade(cx)) {
                            entity.update(cx, |state, cx| {
                                state.count += 1;
                                let next = format!("count: {}", state.count);
                                state.status.set(SharedString::from(next), cx.app());
                                cx.notify();
                            });
                        }
                    }),
            )
            .child(text(self.status.clone()).size(14.0))
            .into_node()
    }
}

/// A leaf whose text carries a newline reserves one line per paragraph.
///
#[test]
fn a15_explicit_control_sizes_are_continuous() {
    let mut cx = AppContext::new();
    cx.set_text_scale(1.5);
    let mut window = WindowContext::new(Size::new(250., 150.), 1.);
    for h in [48., 49.] {
        let mut fixed = div().w(h).h(h).child(div());
        let style = fixed.request_layout(&mut window, &mut cx).0.style;
        assert_eq!(style.height, Length::Px(h));
        let mut control = div().w(h).h(h).sizing_policy(SizingPolicy::Control);
        let style = control.request_layout(&mut window, &mut cx).0.style;
        assert_eq!(style.min_height, Length::Px((h * 1.425).round()));
        let mut icon = div().w(h).h(h).sizing_policy(SizingPolicy::Icon);
        let style = icon.request_layout(&mut window, &mut cx).0.style;
        assert_eq!(style.width, style.height);
        assert_eq!(style.height, Length::Px((h * 1.425).round()));
    }
}
struct Probe {
    fill: super::super::Signal<Color>,
    alpha: super::super::Signal<f32>,
    label: super::super::Signal<SharedString>,
    width: super::super::Signal<Pixels>,
    height: super::super::Signal<Pixels>,
    renders: std::cell::Cell<usize>,
    focus: FocusId,
}

impl View for Probe {
    fn view(&self, _: &Ui<Self>) -> Node {
        self.renders.set(self.renders.get() + 1);
        div()
            .w(self.width.clone())
            .h(self.height.clone())
            .bg(self.fill.clone())
            .border(1., Color::WHITE)
            .border_color(self.fill.clone())
            .opacity(self.alpha.clone())
            .child(text(self.label.clone()))
            .track_focus(self.focus)
            .on_raw_mouse_down_capture(|_, _, _, cx| {
                cx.update_global::<String, _>(|s| s.push('M'));
            })
            .on_raw_mouse_down(|_, _, _, cx| {
                cx.update_global::<String, _>(|s| s.push('m'));
            })
            .on_raw_key_down(|_, _, _, cx| {
                cx.update_global::<String, _>(|s| s.push('k'));
            })
            .on_raw_key_down_capture(|_, _, _, cx| {
                cx.update_global::<String, _>(|s| s.push('K'));
            })
            .into_node()
    }
}

fn probe() -> (AppContext, WindowContext, Entity<Probe>) {
    let mut app = AppContext::new();
    let view = app.new_entity(|cx| Probe {
        fill: cx.signal(Color::WHITE),
        alpha: cx.signal(1.),
        label: cx.signal("a".into()),
        width: cx.signal(px(100.)),
        height: cx.signal(px(60.)),
        renders: Default::default(),
        focus: FocusId::new(),
    });
    (app, WindowContext::new(Size::new(200., 200.), 1.), view)
}

fn check_frames<T: PartialEq + 'static>(
    select: impl FnOnce(&Probe) -> &super::super::Signal<T>,
    value: T,
    expected: usize,
) {
    let (mut app, mut win, view) = probe();
    let root = AnyView::from_view(view.clone());
    let signal = select(view.read(&app).unwrap()).clone();
    let mut frame = |app: &mut AppContext, count: usize| {
        app.clear_frame_dirty();
        let _ = win.render_root(&root, app, &mut MonospaceEstimateMeasurer);
        assert_eq!(view.read(app).unwrap().renders.get(), count);
        assert_eq!(win.layout_frames(), count as u64);
    };
    frame(&mut app, 1);
    assert!(signal.set(value, &mut app));
    frame(&mut app, expected);
}

#[test]
fn fill_and_border_skip_parent_and_layout() {
    check_frames(|p| &p.fill, Color::BLACK, 1);
}
#[test]
fn opacity_skips_parent_and_layout() {
    check_frames(|p| &p.alpha, 0.3, 1);
}
#[test]
fn text_rebuilds_parent_and_layout() {
    check_frames(|p| &p.label, "changed".into(), 2);
}
#[test]
fn dimensions_rebuild_parent_and_layout() {
    check_frames(|p| &p.width, px(80.), 2);
    check_frames(|p| &p.height, px(80.), 2);
}

#[test]
fn both_phases_survive_on_one_div_and_repeat() {
    let (mut app, mut win, view) = probe();
    app.set_global(String::new());
    let focus = view.read(&app).unwrap().focus;
    let _ = win.render_root(
        &AnyView::from_view(view),
        &mut app,
        &mut MonospaceEstimateMeasurer,
    );
    for _ in 0..2 {
        win.dispatch_input(
            InputEvent::Pointer(PointerEvent::Pressed {
                pointer_id: Default::default(),
                position: Point::new(10., 10.),
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: Default::default(),
            }),
            &mut app,
        );
        win.focus(focus);
        win.dispatch_input(
            InputEvent::Key {
                key: InputKey::Character('k'),
                state: KeyState::Pressed,
                modifiers: Modifiers::CONTROL,
                repeat: false,
            },
            &mut app,
        );
    }
    assert_eq!(app.global::<String>().unwrap(), "MmKkMmKk");
}

#[test]
fn g18_direct_slots_keep_hit_and_semantics_without_render_or_layout() {
    use super::super::Signal;
    struct Bound {
        alpha: Signal<f32>,
        width: Signal<Pixels>,
        visible: Signal<bool>,
        color: Signal<Color>,
        renders: std::cell::Cell<usize>,
    }
    impl View for Bound {
        fn view(&self, cx: &Ui<Self>) -> Node {
            self.renders.set(self.renders.get() + 1);
            let mut root = div().size_full();
            if cx.get(&self.visible) == Some(true) {
                root = root.child(
                    div()
                        .w(self.width.clone())
                        .h(40.)
                        .bg(self.color.clone())
                        .border(1., Color::WHITE)
                        .border_color(self.color.clone())
                        .opacity(self.alpha.clone())
                        .accessibility(Accessibility::new(AccessibilityRole::Button))
                        .on_raw_click(|_, _, _, _| {}),
                );
            }
            root.into_node()
        }
    }
    let mut cx = AppContext::new();
    let alpha = cx.signal(1f32);
    let width = cx.signal(px(30.));
    let visible = cx.signal(true);
    let color = cx.signal(Color::WHITE);
    let view = cx.new_entity(|_| Bound {
        alpha: alpha.clone(),
        width: width.clone(),
        visible: visible.clone(),
        color: color.clone(),
        renders: Default::default(),
    });
    let root = AnyView::from_view(view.clone());
    let mut win = WindowContext::new(Size::new(150., 150.), 1.);
    let frame = |win: &mut WindowContext, cx: &mut AppContext| {
        cx.clear_frame_dirty();
        win.render_root(&root, cx, &mut MonospaceEstimateMeasurer)
    };
    let _ = frame(&mut win, &mut cx);
    for _ in 0..100 {
        assert!(!alpha.set(1., &mut cx));
        assert!(!cx.needs_redraw());
    }
    for i in 0..100 {
        let value = i as f32 / 100.;
        assert!(alpha.set(value, &mut cx));
        let scene = frame(&mut win, &mut cx);
        assert!(
            scene
                .commands()
                .iter()
                .any(|c| matches!(c,SceneCommand::PushOpacity{alpha} if *alpha==value))
        );
    }
    color.set(Color::BLACK, &mut cx);
    let scene = frame(&mut win, &mut cx);
    assert!(
        scene
            .commands()
            .iter()
            .any(|c| matches!(c,SceneCommand::StrokeEdgesRect{color,..} if *color==Color::BLACK))
    );
    assert_eq!(win.layout_frames(), 1);
    assert_eq!(view.read(&cx).unwrap().renders.get(), 1);
    assert!(win.accessibility().is_some());
    assert!(win.hit_nodes.iter().any(|n| n.on_click.is_some()));
    width.set(px(80.), &mut cx);
    let _ = frame(&mut win, &mut cx);
    assert_eq!(win.layout_frames(), 2);
    assert!(
        win.accessibility()
            .unwrap()
            .iter()
            .any(|n| n.rect.width == 80.)
    );
    assert!(
        win.hit_nodes
            .iter()
            .any(|n| n.on_click.is_some() && n.bounds.width == 80.)
    );
    visible.set(false, &mut cx);
    let _ = frame(&mut win, &mut cx);
    assert!(win.paint_slots.is_empty());
    assert!(
        win.accessibility()
            .is_none_or(|t| t.iter().all(|n| n.rect.width != 80.))
    );
    assert!(win.hit_nodes.iter().all(|n| n.on_click.is_none()));
}

/// Both renderers stack a multi-paragraph run paragraph by paragraph, so a
/// leaf that measured the joined text as one line would hand the run a box
/// too short for its second paragraph.
#[test]
fn a_multiline_text_leaf_measures_every_paragraph() {
    let mut measurer = MonospaceEstimateMeasurer;
    let mut joined = Element::text("abcd");
    joined.text_attributes.font_size = Some(10.0);
    joined.text_attributes.line_height = Some(14.0);
    let single = measure_text_leaf(&joined, &mut measurer, None);
    let mut stacked = Element::text("ab\ncd");
    stacked.text_attributes.font_size = Some(10.0);
    stacked.text_attributes.line_height = Some(14.0);
    let paragraphs = measure_text_leaf(&stacked, &mut measurer, None);

    assert_eq!(single.width, 24.0);
    assert_eq!(single.height, 14.0);
    assert_eq!(paragraphs.width, 12.0, "the widest paragraph is the width");
    assert_eq!(paragraphs.height, 28.0, "the paragraph heights add up");
}

#[test]
fn declarative_view_renders_scene_text_and_dispatches_click_and_actions() {
    let mut cx = AppContext::new();
    let status = cx.signal(SharedString::from("count: 0"));
    let focus_id = FocusId::new();
    let view = cx.new_entity(|_| CounterView {
        count: 0,
        focus_id,
        status,
    });
    let root = AnyView::from_view(view.clone());
    let mut window = WindowContext::new(Size::new(320.0, 200.0), 1.0);
    window.bind_key(
        Some("counter"),
        KeyChord::new(InputKey::Character('k'), Modifiers::CONTROL),
        ToggleAction,
    );
    window.focus(focus_id);

    let mut measurer = MonospaceEstimateMeasurer;
    let scene = window.render_root(&root, &mut cx, &mut measurer);
    // Both button label ("Increment") and status line ("count: 0") are first-class Scene texts!
    assert_eq!(scene.texts().len(), 2);

    // Click on the button (inside padding 12..132, 12..44).
    let pt = Point::new(40.0, 24.0);
    window.dispatch_input(
        InputEvent::Pointer(PointerEvent::Pressed {
            pointer_id: meneau_core::PointerId::default(),
            position: pt,
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: meneau_core::PointerContact::default(),
        }),
        &mut cx,
    );
    window.dispatch_input(
        InputEvent::Pointer(PointerEvent::Released {
            pointer_id: meneau_core::PointerId::default(),
            position: pt,
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: meneau_core::PointerContact::default(),
        }),
        &mut cx,
    );
    assert_eq!(view.read(&cx).map(|v| v.count), Some(1));

    // Re-focus container and fire Ctrl+K -> routes ToggleAction through key_context("counter")!
    window.focus(focus_id);
    window.dispatch_input(
        InputEvent::Key {
            key: InputKey::Character('k'),
            state: KeyState::Pressed,
            modifiers: Modifiers::CONTROL,
            repeat: false,
        },
        &mut cx,
    );
    assert_eq!(view.read(&cx).map(|v| v.count), Some(11));
}

#[test]
fn flex_row_wrapped_and_truncated_text_never_overlap_right_control() {
    struct SettingsRowView;
    impl View for SettingsRowView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            div()
                .w(px(560.0))
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(16.0))
                        .p(px(12.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex_col()
                                .gap(px(2.0))
                                .child(text("Editor Font Size").size(13.0).truncate())
                                .child(
                                    text("Code editor monospace size (Ctrl+= / Ctrl+- / Ctrl+0). Saved across restarts.")
                                        .size(12.0)
                                        .wrap(),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink(0.0)
                                .w(px(180.0))
                                .h(px(28.0))
                                .child(text("CONTROL").size(12.0)),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(16.0))
                        .p(px(12.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex_col()
                                .child(
                                    text("C:/Users/Example/Very/Long/Path/To/pyright-langserver.cmd --stdio")
                                        .size(12.0)
                                        .truncate(),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink(0.0)
                                .w(px(180.0))
                                .h(px(28.0))
                                .child(text("RIGHT_BTN").size(12.0)),
                        ),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let view = cx.new_entity(|_| SettingsRowView);
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(560.0, 240.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;
    let scene = window.render_root(&root, &mut cx, &mut measurer);

    let desc = scene
        .texts()
        .iter()
        .find(|t| t.text.contains("Saved across restarts"))
        .expect("wrapped description");
    let ctrl = scene
        .texts()
        .iter()
        .find(|t| t.text.as_ref() == "CONTROL")
        .expect("right control");
    assert!(
        desc.bounds.right() <= ctrl.bounds.x - 15.0,
        "wrapped description right={} must not overlap control x={}",
        desc.bounds.right(),
        ctrl.bounds.x
    );
    assert!(
        desc.bounds.height > 20.0,
        "wrapped description height={} should grow to at least 2 lines",
        desc.bounds.height
    );

    let path_run = scene
        .texts()
        .iter()
        .find(|t| t.text.starts_with("C:/Users/Example"))
        .expect("truncated path");
    let right_btn = scene
        .texts()
        .iter()
        .find(|t| t.text.as_ref() == "RIGHT_BTN")
        .expect("right btn");
    assert!(
        path_run.text.ends_with('…'),
        "long truncated text should end with ellipsis, got: {:?}",
        path_run.text
    );
    assert!(
        path_run.bounds.right() <= right_btn.bounds.x - 15.0,
        "truncated text right={} must not overlap right_btn x={}",
        path_run.bounds.right(),
        right_btn.bounds.x
    );
}

#[test]
fn centered_icon_button_truncates_inside_padding_when_shrunk() {
    struct NarrowPreviewButtonView;
    impl View for NarrowPreviewButtonView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            div()
                .size_full()
                .min_w(px(0.0))
                .flex_col()
                .items_center()
                .justify_center()
                .p(px(22.0))
                .clip()
                .child(
                    div()
                        .w_full()
                        .max_w(px(380.0))
                        .min_w(px(0.0))
                        .flex_col()
                        .items_center()
                        .child(
                            div()
                                .w_full()
                                .min_w(px(0.0))
                                .px(12.0)
                                .py(8.0)
                                .rounded(8.0)
                                .flex_row()
                                .items_center()
                                .justify_center()
                                .gap(px(7.0))
                                .clip()
                                .bg(Color::rgba(40, 40, 50, 255))
                                .child(
                                    div()
                                        .w(px(14.0))
                                        .h(px(14.0))
                                        .min_w(px(14.0))
                                        .flex_shrink(0.0)
                                        .bg(Color::rgba(240, 200, 80, 255)),
                                )
                                .child(
                                    text("Open Interactive Web / Localhost Dev Server")
                                        .size(12.5)
                                        .bold()
                                        .truncate(),
                                ),
                        ),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let view = cx.new_entity(|_| NarrowPreviewButtonView);
    let root = AnyView::from_view(view);
    let mut measurer = MonospaceEstimateMeasurer;

    // Narrow pane (240px -> button box 22..218, inner content 34..206).
    let mut narrow_win = WindowContext::new(Size::new(240.0, 120.0), 1.0);
    let narrow_scene = narrow_win.render_root(&root, &mut cx, &mut measurer);
    let btn_rect = narrow_scene
        .commands()
        .iter()
        .find_map(|c| match c {
            SceneCommand::FillRect { rect, color, .. }
                if *color == Color::rgba(40, 40, 50, 255) =>
            {
                Some(*rect)
            }
            _ => None,
        })
        .expect("button fill rect");
    let icon_rect = narrow_scene
        .commands()
        .iter()
        .find_map(|c| match c {
            SceneCommand::FillRect { rect, color, .. }
                if *color == Color::rgba(240, 200, 80, 255) =>
            {
                Some(*rect)
            }
            _ => None,
        })
        .expect("icon rect");
    let label_run = narrow_scene
        .texts()
        .iter()
        .find(|t| t.text.starts_with("Open Interactive"))
        .expect("button label");
    assert!(
        label_run.text.ends_with('…'),
        "narrow button label must ellipsize, got {:?}",
        label_run.text
    );
    assert!(
        icon_rect.x >= btn_rect.x + 11.5,
        "icon left={} must stay inside button left+padding={}",
        icon_rect.x,
        btn_rect.x + 12.0
    );
    assert!(
        label_run.bounds.x >= icon_rect.right() + 6.5,
        "label x={} must not overlap icon right={}",
        label_run.bounds.x,
        icon_rect.right()
    );
    assert!(
        label_run.bounds.right() <= btn_rect.right() - 11.5,
        "label right={} must stay inside button right-padding={}",
        label_run.bounds.right(),
        btn_rect.right() - 12.0
    );

    // Wide pane (520px): full label renders centered without ellipsis.
    let mut wide_win = WindowContext::new(Size::new(520.0, 120.0), 1.0);
    let wide_scene = wide_win.render_root(&root, &mut cx, &mut measurer);
    let wide_label = wide_scene
        .texts()
        .iter()
        .find(|t| t.text.as_ref() == "Open Interactive Web / Localhost Dev Server")
        .expect("full button label when wide");
    assert!(!wide_label.text.ends_with('…'));
}

#[test]
fn flex_wrap_chips_wrap_instead_of_overlapping_right_actions() {
    struct FooterChipsView;

    impl View for FooterChipsView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            let chip = |name: &'static str| {
                div()
                    .max_w_full()
                    .min_w(px(0.0))
                    .px(8.0)
                    .py(3.0)
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .child(text(name).size(12.0).truncate())
            };
            div()
                .w(px(520.0))
                .flex_row()
                .items_end()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.0))
                        .child(chip("teacup-winter.glb"))
                        .child(chip("teacup-winter.fbx"))
                        .child(chip("teacup-winter-asset.blend"))
                        .child(chip("teacup-winter-asset-preview.png")),
                )
                .child(
                    div()
                        .flex_shrink(0.0)
                        .w(px(90.0))
                        .h(px(26.0))
                        .child(text("ACTIONS").size(12.0)),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let view = cx.new_entity(|_| FooterChipsView);
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(520.0, 200.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;
    let scene = window.render_root(&root, &mut cx, &mut measurer);

    let actions = scene
        .texts()
        .iter()
        .find(|t| t.text.as_ref() == "ACTIONS")
        .expect("actions");
    let first = scene
        .texts()
        .iter()
        .find(|t| t.text.as_ref() == "teacup-winter.glb")
        .expect("first chip");
    let last = scene
        .texts()
        .iter()
        .find(|t| t.text.starts_with("teacup-winter-asset-preview"))
        .expect("last chip");

    for t in scene
        .texts()
        .iter()
        .filter(|t| t.text.as_ref() != "ACTIONS")
    {
        assert!(
            t.bounds.right() <= actions.bounds.x - 8.0,
            "chip {:?} right={} must stay strictly left of actions x={}",
            t.text,
            t.bounds.right(),
            actions.bounds.x
        );
    }
    assert!(
        last.bounds.y > first.bounds.y + 12.0,
        "4th chip y={} should wrap onto a new line below 1st chip y={}",
        last.bounds.y,
        first.bounds.y
    );
}

#[test]
fn clipped_rounded_border_paints_after_children_with_inset_clip() {
    struct ClippedDialogView;
    impl View for ClippedDialogView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            div()
                .w(px(320.0))
                .h(px(200.0))
                .rounded(16.0)
                .bg(Color::rgb(10, 11, 14))
                .border(1.0, Color::rgba(255, 255, 255, 30))
                .clip()
                .child(div().size_full().bg(Color::rgb(15, 17, 21)))
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let view = cx.new_entity(|_| ClippedDialogView);
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(320.0, 200.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;
    let scene = window.render_root(&root, &mut cx, &mut measurer);

    let cmds = scene.commands();
    let pop_idx = cmds
        .iter()
        .position(|c| matches!(c, SceneCommand::PopClip))
        .expect("clipped dialog must emit PopClip");
    let stroke_idx = cmds
        .iter()
        .position(|c| matches!(c, SceneCommand::StrokeEdgesRect { .. }))
        .expect("clipped dialog must emit StrokeEdgesRect");
    assert!(
        stroke_idx > pop_idx,
        "border must paint after clipped children pop clip (pop_idx={pop_idx}, stroke_idx={stroke_idx})"
    );
    let clip_cmd = cmds.iter().find_map(|c| match c {
        SceneCommand::PushRoundedClip { rect, radii } => Some((*rect, *radii)),
        _ => None,
    });
    let (clip_rect, clip_radii) = clip_cmd.expect("must emit PushRoundedClip");
    assert!(
        (clip_rect.x - 0.5).abs() < 1e-3 && (clip_rect.width - 319.0).abs() < 1e-3,
        "rounded clip should inset by 0.5px behind border, got {clip_rect:?}"
    );
    assert!(
        (clip_radii.top_left - 15.5).abs() < 1e-3,
        "rounded clip radius should inset to 15.5px, got {clip_radii:?}"
    );
}

#[test]
fn p0_3_window_sequence_timeout_atomic_replace_and_try_map_actions() {
    use std::str::FromStr;
    use std::time::Duration;

    use crate::input::keymap::{KeySequence, WhenExpr};
    use crate::runtime::VirtualClock;

    #[derive(Clone, Debug)]
    struct NamedAction(&'static str);
    impl KeyAction for NamedAction {
        fn action_name(&self) -> &'static str {
            self.0
        }
        fn boxed_clone(&self) -> Box<dyn KeyAction> {
            Box::new(self.clone())
        }
    }

    struct SinkView {
        focus: FocusId,
        fired: std::rc::Rc<std::cell::RefCell<Vec<&'static str>>>,
    }
    impl View for SinkView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            let fired = self.fired.clone();
            div()
                .size_full()
                .track_focus(self.focus)
                .key_context("editor")
                .on_raw_action(move |a: &NamedAction, _, _, _| {
                    fired.borrow_mut().push(a.0);
                })
                .into_node()
        }
    }

    // Build a string-action keymap (simulating TOML load) with context, multi-chord, and when.
    let mut raw: Keymap<String> = Keymap::new();
    raw.bind_sequence_in_when(
        "editor",
        KeySequence::new([
            KeyChord::from_str("Ctrl+K").unwrap(),
            KeyChord::from_str("Ctrl+C").unwrap(),
        ]),
        WhenExpr::parse("can_comment").unwrap(),
        "comment".to_owned(),
    );
    raw.bind_in(
        "editor",
        KeyChord::from_str("Ctrl+C").unwrap(),
        "copy".to_owned(),
    );

    // Unknown action fails cleanly.
    let mut bad = raw.clone();
    bad.bind(KeyChord::from_str("Ctrl+Z").unwrap(), "unknown".to_owned());
    assert!(
        bad.try_map_actions::<Box<dyn KeyAction>, _>(|name| match name.as_str() {
            "comment" => Ok(Box::new(NamedAction("comment")) as Box<dyn KeyAction>),
            "copy" => Ok(Box::new(NamedAction("copy")) as Box<dyn KeyAction>),
            other => Err(other.to_owned()),
        })
        .is_err()
    );

    let mapped = raw
        .try_map_actions::<Box<dyn KeyAction>, String>(|name| match name.as_str() {
            "comment" => Ok(Box::new(NamedAction("comment")) as Box<dyn KeyAction>),
            "copy" => Ok(Box::new(NamedAction("copy")) as Box<dyn KeyAction>),
            other => Err(other.to_owned()),
        })
        .unwrap();

    let clock = VirtualClock::new(std::time::Instant::now());
    let mut cx = AppContext::with_clock(clock.clone());
    let focus = FocusId::new();
    let fired = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let view = cx.new_entity(|_| SinkView {
        focus,
        fired: fired.clone(),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(200.0, 100.0), 1.0);
    window.replace_keymap(mapped);
    window.set_key_sequence_timeout(Some(Duration::from_millis(500)));
    assert_eq!(
        window.key_sequence_timeout(),
        Some(Duration::from_millis(500))
    );
    let conds = KeyConditions::new(["can_comment"]);
    window.set_key_conditions(conds);

    let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    window.focus(focus);

    let press = |window: &mut WindowContext, cx: &mut AppContext, ch: char| {
        window.dispatch_key_down(
            KeyDownEvent {
                key: InputKey::Character(ch),
                modifiers: Modifiers::CONTROL,
                repeat: false,
            },
            cx,
        );
    };

    // 1) Within timeout, Ctrl+K then Ctrl+C fires "comment".
    press(&mut window, &mut cx, 'k');
    clock.advance(Duration::from_millis(200));
    press(&mut window, &mut cx, 'c');
    assert_eq!(&*fired.borrow(), &["comment"]);

    // 2) After timeout expires, Ctrl+K prefix drops and Ctrl+C fires "copy".
    press(&mut window, &mut cx, 'k');
    clock.advance(Duration::from_millis(600));
    press(&mut window, &mut cx, 'c');
    assert_eq!(&*fired.borrow(), &["comment", "copy"]);

    // 3) Atomic replace_keymap clears an in-progress Ctrl+K prefix so the next Ctrl+C
    // resolves against the new keymap as a fresh chord.
    press(&mut window, &mut cx, 'k');
    let mut replacement: Keymap<Box<dyn KeyAction>> = Keymap::new();
    replacement.bind_in(
        "editor",
        KeyChord::from_str("Ctrl+C").unwrap(),
        Box::new(NamedAction("reloaded_copy")),
    );
    window.replace_keymap(replacement);
    press(&mut window, &mut cx, 'c');
    assert_eq!(&*fired.borrow(), &["comment", "copy", "reloaded_copy"]);
}

#[test]
fn unmount_inside_event_handlers_never_panics() {
    use std::cell::Cell;
    use std::rc::Rc;

    #[derive(Clone, Copy)]
    enum Mode {
        Click,
        MouseDown,
        KeyDown,
        KeyUp,
        A11yClick,
    }

    struct UnmountView {
        mode: Mode,
        focus: FocusId,
        ran: Rc<Cell<bool>>,
    }

    impl View for UnmountView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            let ran = Rc::clone(&self.ran);
            let mut d = div()
                .w(px(120.0))
                .h(px(40.0))
                .track_focus(self.focus)
                .accessibility(Accessibility::new(AccessibilityRole::Button).label("Go"));
            match self.mode {
                Mode::Click | Mode::A11yClick => {
                    d = d.on_raw_click(move |_, _, w, cx| {
                        ran.set(true);
                        w.unmount(cx);
                    });
                }
                Mode::MouseDown => {
                    d = d.on_raw_mouse_down(move |_, _, w, cx| {
                        ran.set(true);
                        w.unmount(cx);
                    });
                }
                Mode::KeyDown => {
                    d = d.on_raw_key_down(move |_, _, w, cx| {
                        ran.set(true);
                        w.unmount(cx);
                    });
                }
                Mode::KeyUp => {
                    d = d.on_raw_key_up(move |_, _, w, cx| {
                        ran.set(true);
                        w.unmount(cx);
                    });
                }
            }
            d.into_node()
        }
    }

    for mode in [
        Mode::Click,
        Mode::MouseDown,
        Mode::KeyDown,
        Mode::KeyUp,
        Mode::A11yClick,
    ] {
        let mut cx = AppContext::new();
        let focus = FocusId::new();
        let ran = Rc::new(Cell::new(false));
        let view = cx.new_entity(|_| UnmountView {
            mode,
            focus,
            ran: Rc::clone(&ran),
        });
        let root = AnyView::from_view(view);
        let mut window = WindowContext::new(Size::new(200.0, 100.0), 1.0);
        let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        window.focus(focus);

        let pt = Point::new(20.0, 20.0);
        match mode {
            Mode::Click => {
                window.dispatch_input(
                    InputEvent::Pointer(PointerEvent::Pressed {
                        pointer_id: PointerId::default(),
                        position: pt,
                        button: PointerButton::Left,
                        click_count: ClickCount::SINGLE,
                        contact: meneau_core::PointerContact::default(),
                    }),
                    &mut cx,
                );
                window.dispatch_input(
                    InputEvent::Pointer(PointerEvent::Released {
                        pointer_id: PointerId::default(),
                        position: pt,
                        button: PointerButton::Left,
                        click_count: ClickCount::SINGLE,
                        contact: meneau_core::PointerContact::default(),
                    }),
                    &mut cx,
                );
            }
            Mode::MouseDown => {
                window.dispatch_input(
                    InputEvent::Pointer(PointerEvent::Pressed {
                        pointer_id: PointerId::default(),
                        position: pt,
                        button: PointerButton::Left,
                        click_count: ClickCount::SINGLE,
                        contact: meneau_core::PointerContact::default(),
                    }),
                    &mut cx,
                );
            }
            Mode::KeyDown => {
                window.dispatch_input(
                    InputEvent::Key {
                        key: InputKey::Character('a'),
                        state: KeyState::Pressed,
                        modifiers: Modifiers::NONE,
                        repeat: false,
                    },
                    &mut cx,
                );
            }
            Mode::KeyUp => {
                window.dispatch_input(
                    InputEvent::Key {
                        key: InputKey::Character('a'),
                        state: KeyState::Released,
                        modifiers: Modifiers::NONE,
                        repeat: false,
                    },
                    &mut cx,
                );
            }
            Mode::A11yClick => {
                let target = window
                    .accessibility()
                    .expect("a11y tree")
                    .iter()
                    .find(|n| n.role == AccessibilityRole::Button)
                    .expect("button node")
                    .id;
                assert!(window.accessibility_action(
                    A11yAction {
                        target,
                        kind: A11yActionKind::Click,
                    },
                    &mut cx,
                ));
            }
        }
        assert!(ran.get());
        assert!(window.hit_nodes.is_empty());
    }
}

#[test]
fn disabled_overlay_occludes_underlying_click_and_shows_cursor() {
    use std::cell::Cell;
    use std::rc::Rc;

    struct StackedView {
        under_clicks: Rc<Cell<usize>>,
        over_clicks: Rc<Cell<usize>>,
    }

    impl View for StackedView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            let under = Rc::clone(&self.under_clicks);
            let over = Rc::clone(&self.over_clicks);
            div()
                .w(px(120.0))
                .h(px(60.0))
                .child(
                    div()
                        .absolute()
                        .inset(meneau_core::Insets::all(0.0))
                        .cursor(CursorIcon::Pointer)
                        .on_raw_click(move |_, _, _, _| {
                            under.set(under.get() + 1);
                        }),
                )
                .child(
                    div()
                        .absolute()
                        .inset(meneau_core::Insets::all(0.0))
                        .cursor(CursorIcon::NotAllowed)
                        .accessibility(Accessibility::new(AccessibilityRole::Button).disabled(true))
                        .on_raw_click(move |_, _, _, _| {
                            over.set(over.get() + 1);
                        }),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let under_clicks = Rc::new(Cell::new(0));
    let over_clicks = Rc::new(Cell::new(0));
    let view = cx.new_entity(|_| StackedView {
        under_clicks: Rc::clone(&under_clicks),
        over_clicks: Rc::clone(&over_clicks),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(200.0, 100.0), 1.0);
    let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

    let pt = Point::new(40.0, 30.0);
    window.dispatch_input(
        InputEvent::Pointer(PointerEvent::Moved {
            pointer_id: PointerId::default(),
            position: pt,
            contact: meneau_core::PointerContact::default(),
        }),
        &mut cx,
    );
    assert_eq!(window.cursor_icon(), CursorIcon::NotAllowed);

    window.dispatch_input(
        InputEvent::Pointer(PointerEvent::Pressed {
            pointer_id: PointerId::default(),
            position: pt,
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: meneau_core::PointerContact::default(),
        }),
        &mut cx,
    );
    window.dispatch_input(
        InputEvent::Pointer(PointerEvent::Released {
            pointer_id: PointerId::default(),
            position: pt,
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: meneau_core::PointerContact::default(),
        }),
        &mut cx,
    );

    assert_eq!(
        under_clicks.get(),
        0,
        "disabled overlay must block click-through to underlying clickable div"
    );
    assert_eq!(
        over_clicks.get(),
        0,
        "disabled overlay must not fire its own click handler"
    );
}

#[test]
fn reactive_transparent_border_matches_static_transparent_border_fill_rect() {
    struct StaticBorderView;
    impl View for StaticBorderView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            div()
                .w(px(120.0))
                .h(px(60.0))
                .rounded(8.0)
                .clip()
                .bg(Color::rgb(20, 30, 40))
                .border(1.0, Color::TRANSPARENT)
                .into_node()
        }
    }

    struct ReactiveBorderView {
        border: super::super::Signal<Color>,
    }
    impl View for ReactiveBorderView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            div()
                .w(px(120.0))
                .h(px(60.0))
                .rounded(8.0)
                .clip()
                .bg(Color::rgb(20, 30, 40))
                .border(1.0, Color::WHITE)
                .border_color(self.border.clone())
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let transparent = cx.signal(Color::TRANSPARENT);
    let static_view = cx.new_entity(|_| StaticBorderView);
    let reactive_view = cx.new_entity(|_| ReactiveBorderView {
        border: transparent,
    });
    let mut win_static = WindowContext::new(Size::new(200.0, 100.0), 1.0);
    let mut win_reactive = WindowContext::new(Size::new(200.0, 100.0), 1.0);
    let scene_static = win_static.render_root(
        &AnyView::from_view(static_view),
        &mut cx,
        &mut MonospaceEstimateMeasurer,
    );
    let scene_reactive = win_reactive.render_root(
        &AnyView::from_view(reactive_view),
        &mut cx,
        &mut MonospaceEstimateMeasurer,
    );

    let find_fill = |scene: &Scene| {
        scene
            .commands()
            .iter()
            .find_map(|c| match c {
                SceneCommand::FillRect { rect, radius, .. } => Some((*rect, *radius)),
                _ => None,
            })
            .expect("fill rect")
    };
    let find_clip = |scene: &Scene| {
        scene
            .commands()
            .iter()
            .find_map(|c| match c {
                SceneCommand::PushRoundedClip { rect, radii } => Some((*rect, *radii)),
                _ => None,
            })
            .expect("rounded clip")
    };

    assert_eq!(find_fill(&scene_static), find_fill(&scene_reactive));
    assert_eq!(find_clip(&scene_static), find_clip(&scene_reactive));
}

#[test]
fn reactive_border_alpha_threshold_incremental_matches_fresh_full_render() {
    struct ReactiveBorderView {
        border: super::super::Signal<Color>,
    }
    impl View for ReactiveBorderView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            div()
                .w(px(120.0))
                .h(px(60.0))
                .rounded(8.0)
                .clip()
                .bg(Color::rgb(20, 30, 40))
                .border(1.0, Color::WHITE)
                .border_color(self.border.clone())
                .child(div().size_full().bg(Color::rgb(30, 40, 50)))
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let border = cx.signal(Color::TRANSPARENT);
    let view = cx.new_entity(|_| ReactiveBorderView {
        border: border.clone(),
    });
    let root = AnyView::from_view(view);
    let mut incremental_win = WindowContext::new(Size::new(200.0, 100.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;

    let steps = [
        Color::TRANSPARENT,
        Color::rgb(220, 40, 40),
        Color::rgb(40, 80, 220),
        Color::rgba(220, 40, 40, 128),
        Color::TRANSPARENT,
        Color::rgb(220, 40, 40),
        Color::TRANSPARENT,
    ];

    for (step_idx, color) in steps.into_iter().enumerate() {
        border.set(color, &mut cx);
        let inc = incremental_win.render_root_incremental(&root, &mut cx, &mut measurer);
        let mut fresh_win = WindowContext::new(Size::new(200.0, 100.0), 1.0);
        let fresh_scene = fresh_win.render_root(&root, &mut cx, &mut measurer);
        assert_eq!(
            inc.scene.commands(),
            fresh_scene.commands(),
            "step {step_idx} ({color:?}): incremental scene commands must match fresh full render"
        );
    }
}

#[test]
fn space_on_focused_text_input_delivers_text_without_synthesizing_click() {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    struct TextInputView {
        role: AccessibilityRole,
        focus: FocusId,
        clicks: Rc<Cell<usize>>,
        texts: Rc<RefCell<Vec<String>>>,
    }

    impl View for TextInputView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            let clicks = Rc::clone(&self.clicks);
            let texts = Rc::clone(&self.texts);
            div()
                .w(px(160.0))
                .h(px(36.0))
                .tab_stop()
                .track_focus(self.focus)
                .accessibility(Accessibility::new(self.role))
                .on_raw_click(move |_, _, _, _| {
                    clicks.set(clicks.get() + 1);
                })
                .on_raw_text_input(move |ev, _, _, _| {
                    texts.borrow_mut().push(ev.text.clone());
                })
                .into_node()
        }
    }

    for role in [
        AccessibilityRole::TextInput,
        AccessibilityRole::MultilineTextInput,
        AccessibilityRole::ComboBox,
    ] {
        let mut cx = AppContext::new();
        let focus = FocusId::new();
        let clicks = Rc::new(Cell::new(0));
        let texts = Rc::new(RefCell::new(Vec::new()));
        let view = cx.new_entity(|_| TextInputView {
            role,
            focus,
            clicks: Rc::clone(&clicks),
            texts: Rc::clone(&texts),
        });
        let root = AnyView::from_view(view);
        let mut window = WindowContext::new(Size::new(200.0, 80.0), 1.0);
        let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        window.focus(focus);

        let batch = meneau_core::InputBatchId(1);
        let _ = window.dispatch_input_batch(
            batch,
            InputEvent::Key {
                key: InputKey::Space,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
        let _ = window.dispatch_input_batch(batch, InputEvent::Text(" ".to_owned()), &mut cx);

        assert_eq!(
            clicks.get(),
            0,
            "Space on {role:?} must not synthesize on_click"
        );
        assert_eq!(
            *texts.borrow(),
            vec![" ".to_owned()],
            "Space on {role:?} must deliver \" \" to on_text_input"
        );
    }
}

#[test]
fn a11y_set_value_is_delivered_to_slider_and_rejected_for_progress_indicator() {
    use std::cell::RefCell;
    use std::rc::Rc;

    struct RangeView {
        slider_values: Rc<RefCell<Vec<String>>>,
        progress_values: Rc<RefCell<Vec<String>>>,
    }

    impl View for RangeView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            let s_vals = Rc::clone(&self.slider_values);
            let p_vals = Rc::clone(&self.progress_values);
            div()
                .flex_col()
                .child(
                    div()
                        .w(px(120.0))
                        .h(px(24.0))
                        .accessibility(
                            Accessibility::new(AccessibilityRole::Slider)
                                .value_range(meneau_core::A11yValueRange {
                                    min: 0.0,
                                    max: 100.0,
                                    increment: Some(1.0),
                                })
                                .numeric_value(10.0),
                        )
                        .on_raw_accessibility_action(false, move |kind, _, _| match kind {
                            A11yActionKind::SetValue(val) => {
                                s_vals.borrow_mut().push(val.clone());
                                true
                            }
                            _ => false,
                        }),
                )
                .child(
                    div()
                        .w(px(120.0))
                        .h(px(24.0))
                        .accessibility(
                            Accessibility::new(AccessibilityRole::ProgressIndicator)
                                .value_range(meneau_core::A11yValueRange {
                                    min: 0.0,
                                    max: 100.0,
                                    increment: None,
                                })
                                .numeric_value(50.0),
                        )
                        .on_raw_accessibility_action(false, move |kind, _, _| match kind {
                            A11yActionKind::SetValue(val) => {
                                p_vals.borrow_mut().push(val.clone());
                                true
                            }
                            _ => false,
                        }),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let slider_values = Rc::new(RefCell::new(Vec::new()));
    let progress_values = Rc::new(RefCell::new(Vec::new()));
    let view = cx.new_entity(|_| RangeView {
        slider_values: Rc::clone(&slider_values),
        progress_values: Rc::clone(&progress_values),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(200.0, 100.0), 1.0);
    let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

    let tree = window.accessibility().expect("a11y tree");
    let slider_id = tree
        .iter()
        .find(|n| n.role == AccessibilityRole::Slider)
        .expect("slider node")
        .id;
    let progress_id = tree
        .iter()
        .find(|n| n.role == AccessibilityRole::ProgressIndicator)
        .expect("progress node")
        .id;

    assert!(window.accessibility_action(
        A11yAction {
            target: slider_id,
            kind: A11yActionKind::SetValue("42".to_owned()),
        },
        &mut cx,
    ));
    assert_eq!(*slider_values.borrow(), vec!["42".to_owned()]);

    assert!(!window.accessibility_action(
        A11yAction {
            target: progress_id,
            kind: A11yActionKind::SetValue("75".to_owned()),
        },
        &mut cx,
    ));
    assert!(progress_values.borrow().is_empty());
}

#[test]
fn non_exhaustive_input_events_support_public_constructors() {
    let pt = Point::new(12.0, 34.0);
    let md = MouseDownEvent::new(
        pt,
        PointerButton::Left,
        ClickCount::SINGLE,
        Modifiers::SHIFT,
    );
    assert_eq!(md.position, pt);
    assert_eq!(md.button, PointerButton::Left);
    assert_eq!(md.click_count, ClickCount::SINGLE);
    assert_eq!(md.modifiers, Modifiers::SHIFT);

    let mm = MouseMoveEvent::new(pt, Modifiers::NONE);
    assert_eq!(mm.position, pt);
    assert_eq!(mm.modifiers, Modifiers::NONE);

    let mu = MouseUpEvent::new(pt, PointerButton::Right, Modifiers::CONTROL);
    assert_eq!(mu.position, pt);
    assert_eq!(mu.button, PointerButton::Right);
    assert_eq!(mu.modifiers, Modifiers::CONTROL);

    let ck = ClickEvent::new(pt, PointerButton::Left, ClickCount::DOUBLE, Modifiers::NONE);
    assert_eq!(ck.position, pt);
    assert_eq!(ck.click_count, ClickCount::DOUBLE);

    let sc = ScrollEvent::new(
        pt,
        meneau_core::ScrollDelta::Lines { x: 0.0, y: -3.0 },
        Modifiers::NONE,
    );
    assert_eq!(sc.position, pt);
    assert_eq!(
        sc.delta,
        meneau_core::ScrollDelta::Lines { x: 0.0, y: -3.0 }
    );

    let kd = KeyDownEvent::new(InputKey::Enter, Modifiers::NONE, true);
    assert_eq!(kd.key, InputKey::Enter);
    assert!(kd.repeat);

    let ku = KeyUpEvent::new(InputKey::Escape, Modifiers::ALT);
    assert_eq!(ku.key, InputKey::Escape);
    assert_eq!(ku.modifiers, Modifiers::ALT);

    let ti = TextInputEvent::new("hello");
    assert_eq!(ti.text, "hello");
}

#[test]
fn hover_only_rounded_border_alpha_matches_full_paint() {
    struct Hover(super::super::Signal<Color>);
    impl View for Hover {
        fn view(&self, _: &Ui<Self>) -> Node {
            div()
                .w(px(120.))
                .h(px(60.))
                .rounded(8.)
                .hover_bg(Color::WHITE)
                .border(1., Color::WHITE)
                .border_color(self.0.clone())
                .into_node()
        }
    }
    let mut cx = AppContext::new();
    let border = cx.signal(Color::rgba(10, 20, 30, 128));
    let root = AnyView::from_view(cx.new_entity(|_| Hover(border.clone())));
    let mut setup = || {
        let mut win = WindowContext::new(Size::new(200., 100.), 1.);
        let _ = win.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        win.dispatch_input(
            InputEvent::Pointer(PointerEvent::Moved {
                pointer_id: Default::default(),
                position: Point::new(20., 20.),
                contact: Default::default(),
            }),
            &mut cx,
        );
        win
    };
    let mut inc = setup();
    let mut full = setup();
    let first = inc.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    assert!(
        first
            .scene
            .commands()
            .iter()
            .any(|c| matches!(c,SceneCommand::FillRect{color,..} if *color==Color::WHITE))
    );
    border.set(Color::rgb(10, 20, 30), &mut cx);
    let next = inc.render_root_incremental(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    let expected = full.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    assert_eq!(next.scene.commands(), expected.commands());
}

#[test]
fn hovered_opaque_hover_bg_reactive_bg_clip_matches_fresh_full_render() {
    struct HoverClipView {
        bg: super::super::Signal<Color>,
    }
    impl View for HoverClipView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            div()
                .w(px(120.0))
                .h(px(60.0))
                .rounded(8.0)
                .clip()
                .border(1.0, Color::rgba(10, 20, 30, 128))
                .hover_bg(Color::WHITE)
                .bg(self.bg.clone())
                .child(div().size_full().bg(Color::rgb(30, 40, 50)))
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let bg = cx.signal(Color::TRANSPARENT);
    let root = AnyView::from_view(cx.new_entity(|_| HoverClipView { bg: bg.clone() }));
    let mut measurer = MonospaceEstimateMeasurer;

    let setup_hovered = |cx: &mut AppContext, measurer: &mut MonospaceEstimateMeasurer| {
        let mut win = WindowContext::new(Size::new(200.0, 100.0), 1.0);
        let _ = win.render_root(&root, cx, measurer);
        win.dispatch_input(
            InputEvent::Pointer(PointerEvent::Moved {
                pointer_id: Default::default(),
                position: Point::new(20.0, 20.0),
                contact: Default::default(),
            }),
            cx,
        );
        win
    };

    let mut inc_win = setup_hovered(&mut cx, &mut measurer);
    for color in [
        Color::TRANSPARENT,
        Color::rgb(10, 20, 30),
        Color::rgba(10, 20, 30, 128),
        Color::TRANSPARENT,
        Color::rgb(40, 50, 60),
    ] {
        bg.set(color, &mut cx);
        let inc = inc_win.render_root_incremental(&root, &mut cx, &mut measurer);
        let mut fresh_win = setup_hovered(&mut cx, &mut measurer);
        let fresh = fresh_win.render_root(&root, &mut cx, &mut measurer);
        assert_eq!(
            inc.scene.commands(),
            fresh.commands(),
            "hovered clip with reactive bg={color:?} must match fresh full render"
        );
    }
}
