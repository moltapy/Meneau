//! Integration tests for interactive controls, overlays, and virtualized editing:
//! `TabBar`, `Splitter`, `Popover`, `Tooltip`, `Select`, and virtualized `TextArea`.

use std::cell::RefCell;
use std::rc::Rc;

use meneau_core::{
    ClickCount, Color, InputEvent, InputKey, KeyState, Modifiers, Point, PointerButton,
    PointerContact, PointerEvent, PointerId, PopupAlign, PopupPlacement, PopupSide, ScrollDelta,
    Size, px,
};
use meneau_ui::runtime::{
    AnyView, AppContext, Entity, ImeUpdate, IntoNode, MonospaceEstimateMeasurer, Node, SelectEvent,
    SelectModel, SelectOption, SplitDirection, SplitterModel, TabBarEvent, TabBarModel, TabSpec,
    Ui, View, WindowContext, button, div, popover, select, splitter, tab_bar, text, tooltip,
};

#[cfg(feature = "editing")]
use meneau_ui::runtime::{TextAreaEvent, TextAreaModel, text_area};

fn click_count(count: u8) -> ClickCount {
    match count {
        0 | 1 => ClickCount::SINGLE,
        2 => ClickCount::DOUBLE,
        _ => ClickCount::TRIPLE,
    }
}

fn mouse_down(window: &mut WindowContext, cx: &mut AppContext, x: f32, y: f32, count: u8) -> bool {
    window.dispatch_input(
        InputEvent::Pointer(PointerEvent::Pressed {
            pointer_id: PointerId::default(),
            position: Point::new(x, y),
            button: PointerButton::Left,
            click_count: click_count(count),
            contact: PointerContact::default(),
        }),
        cx,
    )
}

fn mouse_move(window: &mut WindowContext, cx: &mut AppContext, x: f32, y: f32) -> bool {
    window.dispatch_input(
        InputEvent::Pointer(PointerEvent::Moved {
            pointer_id: PointerId::default(),
            position: Point::new(x, y),
            contact: PointerContact::default(),
        }),
        cx,
    )
}

fn mouse_up(window: &mut WindowContext, cx: &mut AppContext, x: f32, y: f32, count: u8) -> bool {
    window.dispatch_input(
        InputEvent::Pointer(PointerEvent::Released {
            pointer_id: PointerId::default(),
            position: Point::new(x, y),
            button: PointerButton::Left,
            click_count: click_count(count),
            contact: PointerContact::default(),
        }),
        cx,
    )
}

fn click(window: &mut WindowContext, cx: &mut AppContext, x: f32, y: f32) {
    mouse_down(window, cx, x, y, 1);
    mouse_up(window, cx, x, y, 1);
}

fn key_down(window: &mut WindowContext, cx: &mut AppContext, key: InputKey, modifiers: Modifiers) {
    window.dispatch_input(
        InputEvent::Key {
            key,
            state: KeyState::Pressed,
            modifiers,
            repeat: false,
        },
        cx,
    );
}

// ============================================================================
// TabBar Tests
// ============================================================================

struct TabBarHarness {
    model: Entity<TabBarModel>,
    closed: Rc<RefCell<Vec<usize>>>,
}

impl View for TabBarHarness {
    fn view(&self, _cx: &Ui<Self>) -> Node {
        let closed = Rc::clone(&self.closed);
        div()
            .size_full()
            .child(
                tab_bar(&self.model)
                    .tab(TabSpec::new("Main").id("main").closable(true))
                    .tab(TabSpec::new("Disabled").id("dis").disabled(true))
                    .tab(TabSpec::new("View").id("view").closable(true))
                    .on_close(move |idx, _w, _cx| closed.borrow_mut().push(idx)),
            )
            .into_node()
    }
}

#[test]
fn tab_bar_keyboard_skips_disabled_and_closes_via_ctrl_w() {
    let mut cx = AppContext::new();
    let model = cx.new_entity(|cx| TabBarModel::new(0, cx));
    let active_sig = model.read(&cx).map(|m| m.active_signal()).expect("sig");
    let focus_id = model.read(&cx).map(|m| m.focus_id()).expect("fid");
    let events = Rc::new(RefCell::new(Vec::new()));
    let ev_sub = Rc::clone(&events);
    let _sub = cx.subscribe(&model, move |ev: &TabBarEvent, _cx| {
        ev_sub.borrow_mut().push(ev.clone());
    });

    let closed = Rc::new(RefCell::new(Vec::new()));
    let view = cx.new_entity(|_| TabBarHarness {
        model: model.clone(),
        closed: Rc::clone(&closed),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(400.0, 80.0), 1.0);
    window.focus(focus_id);
    let mut measurer = MonospaceEstimateMeasurer;
    let _ = window.render_root(&root, &mut cx, &mut measurer);

    // ArrowRight skips disabled tab (1) and selects tab 2.
    key_down(&mut window, &mut cx, InputKey::ArrowRight, Modifiers::NONE);
    assert_eq!(model.read(&cx).map(|m| m.active_index()), Some(2));
    assert_eq!(active_sig.get(&cx), Some(2));

    // Ctrl+W closes active closable tab 2.
    key_down(
        &mut window,
        &mut cx,
        InputKey::Character('w'),
        Modifiers::CONTROL,
    );
    assert_eq!(closed.borrow().as_slice(), &[2]);
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| matches!(e, TabBarEvent::Closed { index: 2, .. }))
    );
}

// ============================================================================
// Splitter Tests
// ============================================================================

struct SplitterHarness {
    model: Entity<SplitterModel>,
}

impl View for SplitterHarness {
    fn view(&self, cx: &Ui<Self>) -> Node {
        let theme = cx.theme();
        div()
            .size_full()
            .child(
                splitter(
                    &self.model,
                    div().size_full().bg(theme.panel).child(text("Left")),
                    div().size_full().bg(theme.background).child(text("Right")),
                )
                .direction(SplitDirection::Horizontal)
                .size_full()
                .min_sizes(px(100.0), px(100.0)),
            )
            .into_node()
    }
}

#[test]
fn splitter_drags_with_min_clamp_and_double_click_resets() {
    let mut cx = AppContext::new();
    let model = cx.new_entity(|cx| SplitterModel::new(0.5, cx));
    let ratio_sig = model.read(&cx).map(|m| m.ratio_signal()).expect("ratio");
    let view = cx.new_entity(|_| SplitterHarness {
        model: model.clone(),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(505.0, 200.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;

    // Frame 1 resolves exact split bounds immediately via Flexbox (505px, handle 5px, available 500px -> divider at x=250..255).
    let _ = window.render_root(&root, &mut cx, &mut measurer);

    // Expanded 14px grab zone (x=245.5..259.5) responds to hover slightly beside the 5px visual gap.
    mouse_move(&mut window, &mut cx, 247.0, 100.0);
    assert_eq!(
        window.cursor_icon(),
        meneau_core::CursorIcon::ResizeHorizontal
    );
    mouse_move(&mut window, &mut cx, 258.0, 100.0);
    assert_eq!(
        window.cursor_icon(),
        meneau_core::CursorIcon::ResizeHorizontal
    );

    // Drag divider to x=490 -> clamped by min_second=100 to first=400 => ratio=0.8.
    mouse_down(&mut window, &mut cx, 252.0, 100.0, 1);
    assert!(window.has_pointer_capture());
    assert_eq!(model.read(&cx).map(|m| m.is_dragging()), Some(true));
    mouse_move(&mut window, &mut cx, 490.0, 100.0);
    mouse_up(&mut window, &mut cx, 490.0, 100.0, 1);
    assert!(!window.has_pointer_capture());
    let ratio = model.read(&cx).map(|m| m.ratio()).expect("ratio");
    assert!((ratio - 0.8).abs() < 0.02, "expected ~0.8, got {ratio}");
    assert!((ratio_sig.get(&cx).unwrap_or(0.0) - ratio).abs() < 0.001);

    // Re-render so handle moves to x=402, then double-click to reset to 0.5!
    let _ = window.render_root(&root, &mut cx, &mut measurer);
    mouse_down(&mut window, &mut cx, 402.0, 100.0, 2);
    mouse_up(&mut window, &mut cx, 402.0, 100.0, 2);
    let reset_ratio = model.read(&cx).map(|m| m.ratio()).expect("ratio");
    assert!((reset_ratio - 0.5).abs() < 0.01);
}

// ============================================================================
// Popover & Tooltip Tests
// ============================================================================

struct PopoverTooltipHarness {
    open: bool,
    closes: Rc<RefCell<usize>>,
}

impl View for PopoverTooltipHarness {
    fn view(&self, cx: &Ui<Self>) -> Node {
        let theme = cx.theme();
        let closes = Rc::clone(&self.closes);
        let close = cx.action(|s, tx| {
            s.open = false;
            tx.notify();
        });
        // Place inside a small clipped box to prove deferred overlays escape ancestor clip!
        div()
            .size_full()
            .p(px(20.0))
            .child(
                div().w(px(140.0)).h(px(36.0)).clip().bg(theme.panel).child(
                    popover(
                        self.open,
                        tooltip(
                            "Helpful Tip",
                            button("Trigger", theme).w(px(100.0)).h(px(30.0)),
                        )
                        .placement(
                            PopupPlacement::new(PopupSide::Bottom, PopupAlign::Start)
                                .with_offset(4.0),
                        ),
                        div().w(px(160.0)).child(text("Popover Content")),
                    )
                    .on_close(move |w, cx| {
                        *closes.borrow_mut() += 1;
                        close.dispatch(&(), w, cx).unwrap();
                    }),
                ),
            )
            .into_node()
    }
}

#[test]
fn popover_and_tooltip_render_deferred_outside_clip_and_dismiss_on_outside_click() {
    let mut cx = AppContext::new();
    let closes = Rc::new(RefCell::new(0usize));
    let view = cx.new_entity(|_| PopoverTooltipHarness {
        open: false,
        closes: Rc::clone(&closes),
    });
    let root = AnyView::from_view(view.clone());
    let mut window = WindowContext::new(Size::new(400.0, 300.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;

    // Closed and not hovered: only "Trigger" text appears.
    let scene = window.render_root(&root, &mut cx, &mut measurer);
    assert_eq!(scene.texts().len(), 1);
    assert_eq!(scene.texts()[0].text.as_ref(), "Trigger");

    // Hover over the trigger -> Tooltip paints in deferred pass!
    mouse_move(&mut window, &mut cx, 50.0, 35.0);
    let scene_hover = window.render_root(&root, &mut cx, &mut measurer);
    assert!(
        scene_hover
            .texts()
            .iter()
            .any(|t| t.text.as_ref() == "Helpful Tip")
    );

    // Open popover -> "Popover Content" renders in deferred pass outside the 36px clipped box.
    view.update(&mut cx, |v, cx| {
        v.open = true;
        cx.notify();
    });
    let scene_open = window.render_root(&root, &mut cx, &mut measurer);
    assert!(
        scene_open
            .texts()
            .iter()
            .any(|t| t.text.as_ref() == "Popover Content")
    );

    // Clicking outside at (350, 250) dismisses popover.
    click(&mut window, &mut cx, 350.0, 250.0);
    assert_eq!(*closes.borrow(), 1);
    assert_eq!(view.read(&cx).map(|v| v.open), Some(false));
}

// ============================================================================
// Select Tests
// ============================================================================

struct SelectHarness {
    model: Entity<SelectModel>,
    picked: Rc<RefCell<Vec<String>>>,
}

impl View for SelectHarness {
    fn view(&self, _cx: &Ui<Self>) -> Node {
        let picked = Rc::clone(&self.picked);
        div()
            .size_full()
            .p(px(16.0))
            .child(
                select(&self.model)
                    .w(px(180.0))
                    .placeholder("Pick fruit")
                    .option(SelectOption::new("apple", "Apple"))
                    .option(SelectOption::new("banana", "Banana").disabled(true))
                    .option(SelectOption::new("cherry", "Cherry"))
                    .on_change(move |_idx, val, _w, _cx| {
                        picked.borrow_mut().push(val.as_str().to_owned());
                    }),
            )
            .into_node()
    }
}

#[test]
fn select_opens_navigates_skipping_disabled_and_emits_changed() {
    let mut cx = AppContext::new();
    let model = cx.new_entity(|cx| SelectModel::new(None, cx));
    let focus_id = model.read(&cx).map(|m| m.focus_id()).expect("fid");
    let sel_sig = model.read(&cx).map(|m| m.selected_signal()).expect("sig");
    let events = Rc::new(RefCell::new(Vec::new()));
    let ev_sub = Rc::clone(&events);
    let _sub = cx.subscribe(&model, move |ev: &SelectEvent, _cx| {
        ev_sub.borrow_mut().push(ev.clone());
    });

    let picked = Rc::new(RefCell::new(Vec::new()));
    let view = cx.new_entity(|_| SelectHarness {
        model: model.clone(),
        picked: Rc::clone(&picked),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(360.0, 260.0), 1.0);
    window.focus(focus_id);
    let mut measurer = MonospaceEstimateMeasurer;
    let _ = window.render_root(&root, &mut cx, &mut measurer);

    // Enter opens dropdown and focuses menu (active_index = 0 "Apple").
    key_down(&mut window, &mut cx, InputKey::Enter, Modifiers::NONE);
    assert_eq!(model.read(&cx).map(|m| m.is_open()), Some(true));
    let scene_open = window.render_root(&root, &mut cx, &mut measurer);
    assert!(
        scene_open
            .texts()
            .iter()
            .any(|t| t.text.as_ref() == "Cherry")
    );

    // ArrowDown skips disabled "Banana" (1) and lands on "Cherry" (2).
    key_down(&mut window, &mut cx, InputKey::ArrowDown, Modifiers::NONE);
    key_down(&mut window, &mut cx, InputKey::Enter, Modifiers::NONE);

    assert_eq!(model.read(&cx).map(|m| m.is_open()), Some(false));
    assert_eq!(model.read(&cx).and_then(|m| m.selected()), Some(2));
    assert_eq!(sel_sig.get(&cx), Some(Some(2)));
    assert_eq!(picked.borrow().as_slice(), &["cherry"]);
    assert!(events.borrow().iter().any(|e| matches!(
        e,
        SelectEvent::Changed {
            index: 2,
            value
        } if value.as_str() == "cherry"
    )));
}

// ============================================================================
// Virtualized TextArea Tests
// ============================================================================

#[cfg(feature = "editing")]
struct TextAreaHarness {
    model: Entity<TextAreaModel>,
}

#[cfg(feature = "editing")]
impl View for TextAreaHarness {
    fn view(&self, _cx: &Ui<Self>) -> Node {
        div()
            .size_full()
            .child(
                text_area(&self.model)
                    .w(px(360.0))
                    .h(px(200.0))
                    .line_numbers(true)
                    .bg(Color::BLACK),
            )
            .into_node()
    }
}

#[cfg(feature = "editing")]
#[test]
fn text_area_virtualizes_5000_lines_and_supports_sticky_goal_x_tab_ime_and_undo() {
    let mut cx = AppContext::new();
    let line_count = if cfg!(miri) { 160usize } else { 5000usize };
    let big_doc = (1..=line_count)
        .map(|i| format!("line-{i:04}-payload"))
        .collect::<Vec<_>>()
        .join("\n");
    let model = cx.new_entity(|cx| TextAreaModel::new(big_doc, cx));
    let focus_id = model.read(&cx).map(|m| m.focus_id()).expect("fid");
    let view = cx.new_entity(|_| TextAreaHarness {
        model: model.clone(),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(400.0, 240.0), 1.0);
    window.focus(focus_id);
    let mut measurer = MonospaceEstimateMeasurer;

    let scene = window.render_root(&root, &mut cx, &mut measurer);
    // Large doc inside 200px viewport (~10 visible lines) => scene emits <= 35 text runs.
    assert_eq!(model.read(&cx).map(|m| m.line_count()), Some(line_count));
    assert!(
        scene.texts().len() <= 35,
        "expected virtualized text count <= 35, got {}",
        scene.texts().len()
    );

    // Wheel scroll down smoothly updates visible_line_range.
    mouse_move(&mut window, &mut cx, 120.0, 100.0);
    window.dispatch_input(
        InputEvent::Scroll(ScrollDelta::Pixels { x: 0.0, y: -1900.0 }),
        &mut cx,
    );
    let _ = window.render_root(&root, &mut cx, &mut measurer);
    let vis = model
        .read(&cx)
        .map(|m| m.visible_line_range())
        .expect("vis");
    assert!(
        vis.start >= 90,
        "expected scrolled visible start >= 90, got {:?}",
        vis
    );

    // Sticky goal_x test across a short middle line:
    // Line 1: "abcdefghij" (len 10), Line 2: "xy" (len 2), Line 3: "0123456789" (len 10)
    let events = Rc::new(RefCell::new(0usize));
    let ev_sub = Rc::clone(&events);
    let _sub = cx.subscribe(&model, move |_ev: &TextAreaEvent, _cx| {
        *ev_sub.borrow_mut() += 1;
    });

    model.update(&mut cx, |m, cx| {
        m.set_text("abcdefghij\nxy\n0123456789", cx);
    });
    let _ = window.render_root(&root, &mut cx, &mut measurer);

    // Put caret at col 8 of line 1 ("abcdefgh|ij"): Ctrl+Home -> 8x ArrowRight.
    key_down(&mut window, &mut cx, InputKey::Home, Modifiers::CONTROL);
    for _ in 0..8 {
        key_down(&mut window, &mut cx, InputKey::ArrowRight, Modifiers::NONE);
    }
    let pos1 = model
        .read(&cx)
        .and_then(|m| m.cursor_position_signal().get(&cx));
    assert_eq!(pos1, Some((1, 9)));

    // ArrowDown -> short line 2 clamps to end (col 3), then ArrowDown -> restores col 9 on line 3!
    key_down(&mut window, &mut cx, InputKey::ArrowDown, Modifiers::NONE);
    let pos2 = model
        .read(&cx)
        .and_then(|m| m.cursor_position_signal().get(&cx));
    assert_eq!(pos2, Some((2, 3)));

    key_down(&mut window, &mut cx, InputKey::ArrowDown, Modifiers::NONE);
    let pos3 = model
        .read(&cx)
        .and_then(|m| m.cursor_position_signal().get(&cx));
    assert_eq!(pos3, Some((3, 9)));

    // Tab inserts 4 spaces, IME commits Chinese text, Ctrl+Z undoes.
    key_down(&mut window, &mut cx, InputKey::Home, Modifiers::NONE);
    key_down(&mut window, &mut cx, InputKey::Tab, Modifiers::NONE);
    assert!(
        model
            .read(&cx)
            .is_some_and(|m| m.text().ends_with("\n    0123456789"))
    );

    window.dispatch_ime(
        ImeUpdate::Preedit {
            text: "ceshi".to_owned(),
            cursor: Some((0, 5)),
        },
        &mut cx,
    );
    assert!(model.read(&cx).is_some_and(|m| m.is_composing()));
    window.dispatch_ime(ImeUpdate::Commit("测试".to_owned()), &mut cx);
    assert!(
        model
            .read(&cx)
            .is_some_and(|m| !m.is_composing() && m.text().contains("    测试0123456789"))
    );

    key_down(
        &mut window,
        &mut cx,
        InputKey::Character('z'),
        Modifiers::PRIMARY,
    );
    assert!(model.read(&cx).is_some_and(|m| !m.text().contains("测试")));
    assert!(*events.borrow() >= 3);
}

#[test]
fn disabled_select_clears_the_open_flag_and_stays_closed_when_reenabled() {
    struct DisableHarness {
        model: Entity<SelectModel>,
        disabled: bool,
    }

    impl View for DisableHarness {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            div()
                .size_full()
                .p(px(16.0))
                .child(
                    select(&self.model)
                        .w(px(180.0))
                        .option(SelectOption::new("apple", "Apple"))
                        .disabled(self.disabled),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let model = cx.new_entity(|cx| SelectModel::new(None, cx));
    let focus_id = model.read(&cx).map(|m| m.focus_id()).expect("fid");
    let view = cx.new_entity(|_| DisableHarness {
        model: model.clone(),
        disabled: false,
    });
    let root = AnyView::from_view(view.clone());
    let mut window = WindowContext::new(Size::new(320.0, 240.0), 1.0);
    window.focus(focus_id);
    let mut measurer = MonospaceEstimateMeasurer;
    let _ = window.render_root(&root, &mut cx, &mut measurer);

    key_down(&mut window, &mut cx, InputKey::Enter, Modifiers::NONE);
    assert_eq!(model.read(&cx).map(|m| m.is_open()), Some(true));

    // Disabling the select must not leave the model claiming an open dropdown.
    view.update(&mut cx, |v, cx| {
        v.disabled = true;
        cx.notify();
    });
    let scene = window.render_root(&root, &mut cx, &mut measurer);
    assert_eq!(model.read(&cx).map(|m| m.is_open()), Some(false));
    assert!(
        !scene.texts().iter().any(|t| t.text.as_ref() == "Apple"),
        "a disabled select renders no dropdown"
    );

    // Re-enabling must not resurrect the dropdown the user never reopened.
    view.update(&mut cx, |v, cx| {
        v.disabled = false;
        cx.notify();
    });
    let scene = window.render_root(&root, &mut cx, &mut measurer);
    assert_eq!(model.read(&cx).map(|m| m.is_open()), Some(false));
    assert!(!scene.texts().iter().any(|t| t.text.as_ref() == "Apple"));
}

#[test]
fn open_popover_in_a_zero_size_ancestor_installs_no_click_catcher() {
    struct ZeroBoxHarness {
        clicks: Rc<RefCell<usize>>,
        closes: Rc<RefCell<usize>>,
    }

    impl View for ZeroBoxHarness {
        fn view(&self, ui: &Ui<Self>) -> Node {
            let closes = Rc::clone(&self.closes);
            div()
                .size_full()
                .child(
                    div()
                        .w(px(120.0))
                        .h(px(40.0))
                        .on_activate(ui.action(|this, _| {
                            *this.clicks.borrow_mut() += 1;
                        }))
                        .child(text("real button")),
                )
                .child(
                    // The surface can never paint here: nothing paints, and nothing
                    // may swallow the pointer either.
                    div().w(px(0.0)).h(px(0.0)).child(
                        popover(
                            true,
                            text("hidden trigger"),
                            div().w(px(120.0)).child(text("hidden content")),
                        )
                        .on_close(move |_w, _cx| {
                            *closes.borrow_mut() += 1;
                        }),
                    ),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let clicks = Rc::new(RefCell::new(0usize));
    let closes = Rc::new(RefCell::new(0usize));
    let view = cx.new_entity(|_| ZeroBoxHarness {
        clicks: Rc::clone(&clicks),
        closes: Rc::clone(&closes),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(320.0, 240.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;
    let _ = window.render_root(&root, &mut cx, &mut measurer);

    click(&mut window, &mut cx, 30.0, 20.0);
    assert_eq!(
        *clicks.borrow(),
        1,
        "the real button must receive the click"
    );
    assert_eq!(
        *closes.borrow(),
        0,
        "an unpaintable popover must not consume clicks"
    );
}

#[cfg(feature = "editing")]
struct GrowAreaHarness {
    model: Entity<TextAreaModel>,
    height: f32,
}

#[cfg(feature = "editing")]
impl View for GrowAreaHarness {
    fn view(&self, _cx: &Ui<Self>) -> Node {
        div()
            .size_full()
            .child(
                text_area(&self.model)
                    .w(px(320.0))
                    .h(px(self.height))
                    .line_numbers(true),
            )
            .into_node()
    }
}

#[cfg(feature = "editing")]
#[test]
fn text_area_reschedules_grown_viewport_and_publishes_the_clamped_scroll() {
    let mut cx = AppContext::new();
    let doc = (1..=80)
        .map(|line| format!("line-{line:02}"))
        .collect::<Vec<_>>()
        .join("\n");
    let model = cx.new_entity(|cx| TextAreaModel::new(doc, cx));
    let focus_id = model.read(&cx).map(|m| m.focus_id()).expect("fid");
    let view = cx.new_entity(|_| GrowAreaHarness {
        model: model.clone(),
        height: 200.0,
    });
    let root = AnyView::from_view(view.clone());
    let mut window = WindowContext::new(Size::new(400.0, 600.0), 1.0);
    window.focus(focus_id);
    let mut measurer = MonospaceEstimateMeasurer;
    let small = window.render_root(&root, &mut cx, &mut measurer);

    // Growing the viewport makes rows visible that the previous frame did not
    // request; that frame must ask for a redraw instead of leaving them blank.
    view.update(&mut cx, |state, cx| {
        state.height = 480.0;
        cx.notify();
    });
    cx.clear_frame_dirty();
    let _ = window.render_root(&root, &mut cx, &mut measurer);
    assert!(
        cx.needs_redraw(),
        "a viewport that reveals new rows must schedule a redraw"
    );
    cx.clear_frame_dirty();
    let grown = window.render_root(&root, &mut cx, &mut measurer);
    assert!(
        grown.texts().len() > small.texts().len(),
        "the newly visible rows must be painted: {} vs {}",
        grown.texts().len(),
        small.texts().len()
    );

    // Scroll to the bottom of the small viewport: its maximum is the largest
    // one this document can have.
    view.update(&mut cx, |state, cx| {
        state.height = 200.0;
        cx.notify();
    });
    let _ = window.render_root(&root, &mut cx, &mut measurer);
    model.update(&mut cx, |m, cx| m.scroll_to_bottom(cx));
    let _ = window.render_root(&root, &mut cx, &mut measurer);
    let (offset, max) = model
        .read(&cx)
        .map(|m| (m.scroll_y(), m.max_scroll_y()))
        .expect("model");
    assert!(max > 0.0);
    assert!(
        (offset - max).abs() < 0.5,
        "scroll_to_bottom must land at the maximum: {offset} vs {max}"
    );
    assert_eq!(
        model.read(&cx).and_then(|m| m.scroll_y_signal().get(&cx)),
        Some(px(offset))
    );
    let small_max = max;

    // Growing the viewport shrinks the maximum below the current offset. The
    // clamp must reach the signal a scrollbar binds to, not only the model.
    view.update(&mut cx, |state, cx| {
        state.height = 480.0;
        cx.notify();
    });
    let _ = window.render_root(&root, &mut cx, &mut measurer);
    let (offset, max) = model
        .read(&cx)
        .map(|m| (m.scroll_y(), m.max_scroll_y()))
        .expect("model");
    assert!(
        max < small_max,
        "growing the viewport must shrink the maximum: {max} vs {small_max}"
    );
    assert!(
        (offset - max).abs() < 0.5,
        "the offset must be clamped down to the new maximum: {offset} vs {max}"
    );
    assert_eq!(
        model.read(&cx).and_then(|m| m.scroll_y_signal().get(&cx)),
        Some(px(offset)),
        "the clamped scroll offset must be published through the signal"
    );
}

#[cfg(feature = "editing")]
#[test]
fn rejected_cut_preserves_text_and_selection() {
    use meneau_core::{Clipboard, DesktopError};
    struct Locked;
    impl Clipboard for Locked {
        fn write_text_result(&mut self, text: &str) -> Result<(), DesktopError> {
            assert_eq!(text, "keep me");
            Err(DesktopError::Busy("locked".into()))
        }
    }
    let mut cx = AppContext::new();
    let model = cx.new_entity(|cx| TextAreaModel::new("keep me", cx));
    let errors = std::rc::Rc::new(std::cell::Cell::new(0));
    let observed = errors.clone();
    let _sub = cx.subscribe(&model, move |e: &TextAreaEvent, _| {
        if matches!(e, TextAreaEvent::ClipboardError(DesktopError::Busy(_))) {
            observed.set(observed.get() + 1);
        }
    });
    let view = cx.new_entity(|_| TextAreaHarness {
        model: model.clone(),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(400., 240.), 1.);
    window.set_clipboard(Box::new(Locked));
    window.focus(model.read(&cx).unwrap().focus_id());
    let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    key_down(
        &mut window,
        &mut cx,
        InputKey::Character('a'),
        Modifiers::PRIMARY,
    );
    let selection = model.read(&cx).unwrap().selection();
    key_down(
        &mut window,
        &mut cx,
        InputKey::Character('x'),
        Modifiers::PRIMARY,
    );
    assert_eq!(model.read(&cx).unwrap().selection(), selection);
    assert_eq!(model.read(&cx).unwrap().text(), "keep me");
    assert_eq!(errors.get(), 1);
}
