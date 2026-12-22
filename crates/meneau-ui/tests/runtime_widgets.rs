//! Integration tests for Meneau interactive runtime components:
//! `TextField`, `ScrollView`, `Menu`, and `Modal`.

use std::cell::RefCell;
use std::rc::Rc;

use meneau_core::{
    ClickCount, InputEvent, InputKey, KeyState, Modifiers, Point, PointerButton, PointerContact,
    PointerEvent, PointerId, PopupPlacement, Rect, SceneCommand, ScrollDelta, Size, px,
};
use meneau_ui::runtime::{
    AnyView, AppContext, Entity, FocusId, ImeUpdate, IntoNode, MenuEvent, MenuItemSpec, MenuModel,
    MonospaceEstimateMeasurer, Node, ScrollViewModel, Signal, Ui, View, WindowContext, button, div,
    menu, modal, scroll_view, text,
};

#[cfg(feature = "editing")]
use meneau_ui::runtime::{TextFieldEvent, TextFieldModel, text_field};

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
// TextField Tests
// ============================================================================

#[cfg(feature = "editing")]
struct TextFieldHarness {
    field: Entity<TextFieldModel>,
    password: bool,
    read_only: bool,
    submitted: Rc<RefCell<Vec<String>>>,
}

#[cfg(feature = "editing")]
impl View for TextFieldHarness {
    fn view(&self, _cx: &Ui<Self>) -> Node {
        let submitted = Rc::clone(&self.submitted);
        div()
            .size_full()
            .p(px(10.0))
            .child(
                text_field(&self.field)
                    .w(px(220.0))
                    .h(px(32.0))
                    .placeholder("Type here")
                    .password(self.password)
                    .read_only(self.read_only)
                    .on_submit(move |val, _w, _cx| {
                        submitted.borrow_mut().push(val.as_str().to_owned());
                    }),
            )
            .into_node()
    }
}

#[cfg(feature = "editing")]
#[test]
fn text_field_typing_selection_clipboard_undo_redo_and_submit() {
    let mut cx = AppContext::new();
    let field = cx.new_entity(|cx| TextFieldModel::new("", cx));
    let value_signal = field.read(&cx).map(|m| m.value_signal()).expect("signal");
    let emitted = Rc::new(RefCell::new(Vec::new()));
    let emitted_sub = Rc::clone(&emitted);
    let _sub = cx.subscribe(&field, move |ev: &TextFieldEvent, _cx| {
        emitted_sub.borrow_mut().push(ev.clone());
    });

    let submitted = Rc::new(RefCell::new(Vec::new()));
    let view = cx.new_entity(|_| TextFieldHarness {
        field: field.clone(),
        password: false,
        read_only: false,
        submitted: Rc::clone(&submitted),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(320.0, 120.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;

    // Initial render shows placeholder text and IME disabled (unfocused).
    let scene = window.render_root(&root, &mut cx, &mut measurer);
    assert_eq!(scene.texts().len(), 1);
    assert_eq!(scene.texts()[0].text.as_ref(), "Type here");
    assert!(!window.ime_allowed());

    // Click inside field to focus.
    click(&mut window, &mut cx, 30.0, 26.0);
    let _ = window.render_root(&root, &mut cx, &mut measurer);
    assert!(window.ime_allowed());
    assert!(window.ime_cursor_rect().is_some());

    // Type text.
    window.dispatch_input(InputEvent::Text("hello world".to_owned()), &mut cx);
    assert_eq!(field.read(&cx).map(|m| m.text()), Some("hello world"));
    assert_eq!(value_signal.get(&cx).as_deref(), Some("hello world"));

    // Word-select "world" (Option+Shift+Left on macOS, Ctrl+Shift+Left elsewhere),
    // then copy, backspace, and paste using the platform primary modifier.
    let word_shift = if cfg!(target_os = "macos") {
        Modifiers {
            alt: true,
            shift: true,
            ..Modifiers::NONE
        }
    } else {
        Modifiers {
            control: true,
            shift: true,
            ..Modifiers::NONE
        }
    };
    key_down(&mut window, &mut cx, InputKey::ArrowLeft, word_shift);
    key_down(
        &mut window,
        &mut cx,
        InputKey::Character('c'),
        Modifiers::PRIMARY,
    );
    assert_eq!(window.read_clipboard_text().as_deref(), Some("world"));

    key_down(&mut window, &mut cx, InputKey::Backspace, Modifiers::NONE);
    assert_eq!(field.read(&cx).map(|m| m.text()), Some("hello "));

    key_down(
        &mut window,
        &mut cx,
        InputKey::Character('v'),
        Modifiers::PRIMARY,
    );
    assert_eq!(field.read(&cx).map(|m| m.text()), Some("hello world"));

    // Undo / Redo.
    key_down(
        &mut window,
        &mut cx,
        InputKey::Character('z'),
        Modifiers::PRIMARY,
    );
    assert_eq!(field.read(&cx).map(|m| m.text()), Some("hello "));
    key_down(
        &mut window,
        &mut cx,
        InputKey::Character('y'),
        Modifiers::PRIMARY,
    );
    assert_eq!(field.read(&cx).map(|m| m.text()), Some("hello world"));

    // Enter emits Submitted event and calls on_submit.
    key_down(&mut window, &mut cx, InputKey::Enter, Modifiers::NONE);
    assert_eq!(submitted.borrow().as_slice(), &["hello world"]);
    assert!(
        emitted
            .borrow()
            .iter()
            .any(|e| matches!(e, TextFieldEvent::Submitted(s) if s.as_str() == "hello world"))
    );
}

#[cfg(feature = "editing")]
#[test]
fn text_field_drag_selection_ime_and_password_masking() {
    let mut cx = AppContext::new();
    let field = cx.new_entity(|cx| TextFieldModel::new("alpha beta", cx));
    let view = cx.new_entity(|_| TextFieldHarness {
        field: field.clone(),
        password: false,
        read_only: false,
        submitted: Rc::new(RefCell::new(Vec::new())),
    });
    let root = AnyView::from_view(view.clone());
    let mut window = WindowContext::new(Size::new(320.0, 120.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;
    let _ = window.render_root(&root, &mut cx, &mut measurer);

    // Drag selection from start of text (x=20) past the right edge of the field (x=280).
    mouse_down(&mut window, &mut cx, 20.0, 26.0, 1);
    assert!(window.has_pointer_capture());
    mouse_move(&mut window, &mut cx, 280.0, 26.0);
    mouse_up(&mut window, &mut cx, 280.0, 26.0, 1);
    assert!(!window.has_pointer_capture());
    let sel = field.read(&cx).map(|m| m.selection()).expect("sel");
    assert_eq!(sel.start(), 0);
    assert_eq!(sel.end(), "alpha beta".len());

    // IME Preedit replaces selection with composition text, then Commit finalizes it.
    window.dispatch_ime(
        ImeUpdate::Preedit {
            text: "nihao".to_owned(),
            cursor: Some((0, 5)),
        },
        &mut cx,
    );
    assert!(field.read(&cx).is_some_and(|m| m.is_composing()));
    assert_eq!(field.read(&cx).map(|m| m.text()), Some("nihao"));

    window.dispatch_ime(ImeUpdate::Commit("你好".to_owned()), &mut cx);
    assert!(field.read(&cx).is_some_and(|m| !m.is_composing()));
    assert_eq!(field.read(&cx).map(|m| m.text()), Some("你好"));

    // Password mode masks scene text with bullets and blocks Ctrl+C.
    view.update(&mut cx, |v, cx| {
        v.password = true;
        cx.notify();
    });
    let scene = window.render_root(&root, &mut cx, &mut measurer);
    assert_eq!(scene.texts().len(), 1);
    assert_eq!(scene.texts()[0].text.as_ref(), "••");
    window.write_clipboard_text("sentinel");
    key_down(
        &mut window,
        &mut cx,
        InputKey::Character('a'),
        Modifiers::PRIMARY,
    );
    key_down(
        &mut window,
        &mut cx,
        InputKey::Character('c'),
        Modifiers::PRIMARY,
    );
    assert_eq!(window.read_clipboard_text().as_deref(), Some("sentinel"));
}

// ============================================================================
// ScrollView Tests
// ============================================================================

struct ScrollHarness {
    scroll: Entity<ScrollViewModel>,
    clicked_row: Rc<RefCell<Option<usize>>>,
}

impl View for ScrollHarness {
    fn view(&self, cx: &Ui<Self>) -> Node {
        let theme = cx.theme();
        let rows = (0..20).map(|i| {
            div()
                .h(px(28.0))
                .w_full()
                .bg(theme.panel)
                .on_activate(cx.action(move |this, _| {
                    *this.clicked_row.borrow_mut() = Some(i);
                }))
                .child(text(format!("Row {i}")))
        });
        div()
            .size_full()
            .child(
                scroll_view(&self.scroll)
                    .w(px(240.0))
                    .h(px(200.0))
                    .children(rows),
            )
            .into_node()
    }
}

#[test]
fn scroll_view_flexbox_metrics_wheel_scrolled_hit_testing_and_thumb_drag() {
    let mut cx = AppContext::new();
    let scroll = cx.new_entity(ScrollViewModel::new);
    let offset_sig = scroll
        .read(&cx)
        .map(|m| m.offset_y_signal())
        .expect("offset_y_signal");
    let clicked_row = Rc::new(RefCell::new(None));
    let view = cx.new_entity(|_| ScrollHarness {
        scroll: scroll.clone(),
        clicked_row: Rc::clone(&clicked_row),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(300.0, 260.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;

    let _ = window.render_root(&root, &mut cx, &mut measurer);
    // 20 rows * 28px = 560px content inside 200px viewport => max_scroll_y = 360px!
    assert_eq!(scroll.read(&cx).map(|m| m.viewport_height()), Some(200.0));
    assert_eq!(scroll.read(&cx).map(|m| m.content_height()), Some(560.0));
    assert_eq!(scroll.read(&cx).map(|m| m.max_scroll_y()), Some(360.0));

    // Wheel scroll down by 280px (negative delta y in platform convention).
    mouse_move(&mut window, &mut cx, 80.0, 50.0);
    window.dispatch_input(
        InputEvent::Scroll(ScrollDelta::Pixels { x: 0.0, y: -280.0 }),
        &mut cx,
    );
    assert_eq!(scroll.read(&cx).map(|m| m.offset_y()), Some(280.0));
    assert_eq!(offset_sig.get(&cx), Some(px(280.0)));

    // Re-render at offset=280 (row 10 is now at y=0..28!) and click y=14 -> hits Row 10!
    let _ = window.render_root(&root, &mut cx, &mut measurer);
    click(&mut window, &mut cx, 80.0, 14.0);
    assert_eq!(*clicked_row.borrow(), Some(10));

    // Drag scrollbar thumb (x=234 inside 228..240 track hit area) down to bottom.
    // Re-scroll to 0 first so thumb starts at top.
    scroll.update(&mut cx, |m, cx| m.scroll_to_top(cx));
    let _ = window.render_root(&root, &mut cx, &mut measurer);
    mouse_down(&mut window, &mut cx, 234.0, 20.0, 1);
    assert!(window.has_pointer_capture());
    // Move pointer far outside the scrollbar horizontally (x=50) and to bottom (y=200).
    mouse_move(&mut window, &mut cx, 50.0, 200.0);
    mouse_up(&mut window, &mut cx, 50.0, 200.0, 1);
    assert!(!window.has_pointer_capture());
    assert_eq!(scroll.read(&cx).map(|m| m.offset_y()), Some(360.0));
}

#[test]
fn scroll_view_discrete_wheel_smooth_glides_and_pixel_scroll_cancels() {
    let mut cx = AppContext::new();
    let scroll = cx.new_entity(ScrollViewModel::new);
    let clicked_row = Rc::new(RefCell::new(None));
    let view = cx.new_entity(|_| ScrollHarness {
        scroll: scroll.clone(),
        clicked_row: Rc::clone(&clicked_row),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(300.0, 260.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;

    let _ = window.render_root(&root, &mut cx, &mut measurer);
    mouse_move(&mut window, &mut cx, 80.0, 50.0);

    // Discrete wheel notch (1 notch down -> 96px target on Windows winit) moves
    // immediately on frame 0 and smoothly glides to target across subsequent frames.
    window.dispatch_input(
        InputEvent::Scroll(ScrollDelta::Lines { x: 0.0, y: -1.0 }),
        &mut cx,
    );
    let first_offset = scroll.read(&cx).map(|m| m.offset_y()).unwrap_or(0.0);
    let target = scroll.read(&cx).map(|m| m.target_offset_y()).unwrap_or(0.0);
    assert!((target - 96.0).abs() < 0.01);
    assert!(
        first_offset > 0.0 && first_offset < target,
        "expected immediate partial step, got {first_offset} / {target}"
    );
    assert_eq!(scroll.read(&cx).map(|m| m.is_animating()), Some(true));

    // Verify rendered visual scroll offset snaps to physical pixels so text lines
    // never jitter independently during fractional smooth gliding.
    let mid_scene = window.render_root(&root, &mut cx, &mut measurer);
    if let Some(first_text) = mid_scene.texts().first() {
        assert!(
            (first_text.bounds.y - first_text.bounds.y.round()).abs() < 0.01,
            "expected physical-pixel snapped text y, got {}",
            first_text.bounds.y
        );
    }

    for _ in 0..35 {
        std::thread::sleep(std::time::Duration::from_millis(12));
        let _ = window.render_root(&root, &mut cx, &mut measurer);
        if scroll.read(&cx).map(|m| m.is_animating()) == Some(false) {
            break;
        }
    }
    assert_eq!(scroll.read(&cx).map(|m| m.is_animating()), Some(false));
    let settled = scroll.read(&cx).map(|m| m.offset_y()).unwrap_or(0.0);
    assert!(
        (settled - target).abs() < 0.6,
        "expected settled near {target}, got {settled}"
    );

    // Start another smooth wheel glide, then cancel immediately via 1:1 pixel scroll.
    window.dispatch_input(
        InputEvent::Scroll(ScrollDelta::Lines { x: 0.0, y: -1.0 }),
        &mut cx,
    );
    assert_eq!(scroll.read(&cx).map(|m| m.is_animating()), Some(true));
    let before_px = scroll.read(&cx).map(|m| m.offset_y()).unwrap_or(0.0);
    window.dispatch_input(
        InputEvent::Scroll(ScrollDelta::Pixels { x: 0.0, y: -20.0 }),
        &mut cx,
    );
    assert_eq!(scroll.read(&cx).map(|m| m.is_animating()), Some(false));
    let after_px = scroll.read(&cx).map(|m| m.offset_y()).unwrap_or(0.0);
    assert!((after_px - (before_px + 20.0)).abs() < 0.01);
}

#[test]
fn right_aligned_bubble_wraps_text_within_parent_bounds() {
    struct BubbleView;
    impl View for BubbleView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            let long_prompt = "This is a very long user prompt that must wrap onto multiple lines inside a right-aligned bubble without overflowing past the left margin of the chat column.";
            div()
                .w(px(460.0))
                .h(px(300.0))
                .flex_col()
                .padding(meneau_core::Edges::new(0.0, 20.0, 0.0, 48.0))
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .flex_row()
                        .justify_end()
                        .padding(meneau_core::Edges::new(0.0, 0.0, 0.0, 36.0))
                        .child(
                            div()
                                .flex_shrink(1.0)
                                .min_w(px(0.0))
                                .max_w(px(620.0))
                                .flex_col()
                                .items_end()
                                .child(
                                    div()
                                        .max_w_full()
                                        .min_w(px(0.0))
                                        .flex_col()
                                        .px(16.0)
                                        .py(11.0)
                                        .bg(meneau_core::Color::rgb(30, 40, 60))
                                        .child(text(long_prompt).size(13.5).wrap()),
                                ),
                        ),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let view = cx.new_entity(|_| BubbleView);
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(460.0, 300.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;
    let scene = window.render_root(&root, &mut cx, &mut measurer);

    let text_run = scene.texts().first().expect("wrapped text run");
    // Left padding = 48 (rail) + 36 (user bubble indent) + 16 (bubble px) = 100.
    assert!(
        text_run.bounds.x >= 99.0,
        "text overflowed left edge: x={}",
        text_run.bounds.x
    );
    assert!(
        text_run.bounds.right() <= 440.5,
        "text overflowed right edge: right={}",
        text_run.bounds.right()
    );
    assert!(
        text_run.bounds.height > 40.0,
        "expected multi-line wrapped height, got {}",
        text_run.bounds.height
    );
}

#[test]
fn markdown_and_text_multi_block_drag_selection_and_click_gestures() {
    struct SelectableDoc {
        selection: Entity<meneau_ui::runtime::TextSelectionModel>,
    }

    impl View for SelectableDoc {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            let md = "# Title Heading\n\nHello **Meneau** world.\n\n```rust\nlet x = 42;\n```";
            div()
                .w(px(420.0))
                .h(px(300.0))
                .flex_col()
                .p(px(16.0))
                .child(
                    meneau_ui::runtime::markdown(md)
                        .font_size(14.0)
                        .selectable(&self.selection),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let selection = cx.new_entity(meneau_ui::runtime::TextSelectionModel::new);
    let view = cx.new_entity(|_| SelectableDoc {
        selection: selection.clone(),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(420.0, 300.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;

    let initial_scene = window.render_root(&root, &mut cx, &mut measurer);
    let heading_run = initial_scene
        .texts()
        .iter()
        .find(|t| t.text.as_ref() == "Title Heading")
        .expect("heading run");
    let para_run = initial_scene
        .texts()
        .iter()
        .find(|t| t.text.as_ref().contains("Meneau"))
        .expect("paragraph run");

    // Drag from middle of heading down across the paragraph.
    let start_x = heading_run.bounds.x + 20.0;
    let start_y = heading_run.bounds.y + heading_run.bounds.height * 0.5;
    let end_x = para_run.bounds.x + 120.0;
    let end_y = para_run.bounds.y + para_run.bounds.height * 0.5;
    mouse_down(&mut window, &mut cx, start_x, start_y, 1);
    assert!(window.has_pointer_capture());
    mouse_move(&mut window, &mut cx, end_x, end_y);
    mouse_up(&mut window, &mut cx, end_x, end_y, 1);
    assert!(!window.has_pointer_capture());

    let selected = selection
        .read(&cx)
        .and_then(|m| m.selected_text())
        .expect("selected text");
    assert!(
        selected.contains("Heading") && selected.contains("Hello"),
        "expected cross-block selection, got: {selected:?}"
    );

    // Next render paints selection highlights and populates `selection_bounds()`.
    let _ = window.render_root(&root, &mut cx, &mut measurer);
    let sel_bounds = selection
        .read(&cx)
        .and_then(|m| m.selection_bounds())
        .expect("selection bounds");
    assert!(sel_bounds.width > 10.0 && sel_bounds.height > 10.0);

    // Triple-click on the paragraph selects the entire paragraph block.
    mouse_down(&mut window, &mut cx, para_run.bounds.x + 10.0, end_y, 3);
    mouse_up(&mut window, &mut cx, para_run.bounds.x + 10.0, end_y, 3);
    assert_eq!(
        selection
            .read(&cx)
            .and_then(|m| m.selected_text())
            .as_deref(),
        Some("Hello Meneau world.")
    );

    // Plain single click without dragging clears selection.
    mouse_down(&mut window, &mut cx, para_run.bounds.x + 10.0, end_y, 1);
    mouse_up(&mut window, &mut cx, para_run.bounds.x + 10.0, end_y, 1);
    assert_eq!(selection.read(&cx).map(|m| m.has_selection()), Some(false));
}

// ============================================================================
// Menu Tests
// ============================================================================

struct MenuHarness {
    menu_model: Entity<MenuModel>,
    activated: Rc<RefCell<Vec<String>>>,
    closed: Rc<RefCell<bool>>,
    anchored: bool,
}

impl View for MenuHarness {
    fn view(&self, _cx: &Ui<Self>) -> Node {
        let act1 = Rc::clone(&self.activated);
        let act2 = Rc::clone(&self.activated);
        let closed = Rc::clone(&self.closed);

        let mut m = menu(&self.menu_model)
            .w(px(220.0))
            .item(
                MenuItemSpec::item("First")
                    .id("first")
                    .shortcut("Ctrl+1")
                    .checked(true)
                    .on_select(move |_w, _cx| act1.borrow_mut().push("first".to_owned())),
            )
            .separator()
            .item(MenuItemSpec::item("Disabled").disabled(true))
            .item(
                MenuItemSpec::item("Last")
                    .id("last")
                    .shortcut("Ctrl+2")
                    .on_select(move |_w, _cx| act2.borrow_mut().push("last".to_owned())),
            )
            .on_close(move |_w, _cx| {
                *closed.borrow_mut() = true;
            });

        if self.anchored {
            // Anchor near bottom-right corner so `place_popup` must clamp/flip inside viewport.
            m = m.anchor(Rect::new(380.0, 280.0, 10.0, 10.0), PopupPlacement::DEFAULT);
        }

        div().size_full().child(m).into_node()
    }
}

#[test]
fn menu_keyboard_navigation_skips_disabled_and_separators_and_clamps_anchor() {
    let mut cx = AppContext::new();
    let menu_model = cx.new_entity(MenuModel::new);
    let focus_id = menu_model.read(&cx).map(|m| m.focus_id()).expect("fid");
    let events = Rc::new(RefCell::new(Vec::new()));
    let events_sub = Rc::clone(&events);
    let _sub = cx.subscribe(&menu_model, move |ev: &MenuEvent, _cx| {
        events_sub.borrow_mut().push(ev.clone());
    });

    let activated = Rc::new(RefCell::new(Vec::new()));
    let closed = Rc::new(RefCell::new(false));
    let view = cx.new_entity(|_| MenuHarness {
        menu_model: menu_model.clone(),
        activated: Rc::clone(&activated),
        closed: Rc::clone(&closed),
        anchored: true,
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(400.0, 300.0), 1.0);
    window.focus(focus_id);
    let mut measurer = MonospaceEstimateMeasurer;

    let scene = window.render_root(&root, &mut cx, &mut measurer);
    // Verify anchored popup stayed inside viewport bounds (0..400, 0..300).
    for run in scene.texts() {
        assert!(run.bounds.x >= 0.0 && run.bounds.right() <= 400.0);
        assert!(run.bounds.y >= 0.0 && run.bounds.bottom() <= 300.0);
    }

    // ArrowDown -> index 0 ("First").
    key_down(&mut window, &mut cx, InputKey::ArrowDown, Modifiers::NONE);
    assert_eq!(menu_model.read(&cx).and_then(|m| m.active_index()), Some(0));

    // ArrowDown -> skips separator (1) and disabled (2), lands on index 3 ("Last").
    key_down(&mut window, &mut cx, InputKey::ArrowDown, Modifiers::NONE);
    assert_eq!(menu_model.read(&cx).and_then(|m| m.active_index()), Some(3));

    // Enter activates "Last".
    key_down(&mut window, &mut cx, InputKey::Enter, Modifiers::NONE);
    assert_eq!(activated.borrow().as_slice(), &["last"]);
    assert!(events.borrow().iter().any(|e| matches!(
        e,
        MenuEvent::Activated {
            index: 3,
            id: Some(id)
        } if id.as_str() == "last"
    )));

    // Escape closes menu.
    key_down(&mut window, &mut cx, InputKey::Escape, Modifiers::NONE);
    assert!(*closed.borrow());
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| matches!(e, MenuEvent::Closed))
    );
}

// ============================================================================
// Modal Tests
// ============================================================================

struct ModalHarness {
    open: bool,
    opacity: Signal<f32>,
    modal_focus: FocusId,
    bg_clicks: Rc<RefCell<usize>>,
    closes: Rc<RefCell<usize>>,
}

impl View for ModalHarness {
    fn view(&self, cx: &Ui<Self>) -> Node {
        let theme = cx.theme();
        let closes = Rc::clone(&self.closes);
        let close = cx.action(|s, tx| {
            s.open = false;
            tx.notify();
        });

        div()
            .size_full()
            .child(
                button("Background", theme)
                    .w(px(400.0))
                    .h(px(300.0))
                    .on_activate(cx.action(|this, _| {
                        *this.bg_clicks.borrow_mut() += 1;
                    })),
            )
            .child(
                modal(
                    self.open,
                    "Confirm Action",
                    text("Are you sure?").size(13.0),
                )
                .w(px(200.0))
                .opacity(self.opacity.clone())
                .track_focus(self.modal_focus)
                .on_close(move |w, cx| {
                    *closes.borrow_mut() += 1;
                    close.dispatch(&(), w, cx).unwrap();
                }),
            )
            .into_node()
    }
}

#[test]
fn modal_blocks_background_supports_opacity_and_dismisses_on_backdrop_or_escape() {
    let mut cx = AppContext::new();
    let opacity = cx.signal(0.75f32);
    let modal_focus = FocusId::new();
    let bg_clicks = Rc::new(RefCell::new(0usize));
    let closes = Rc::new(RefCell::new(0usize));
    let view = cx.new_entity(|_| ModalHarness {
        open: true,
        opacity,
        modal_focus,
        bg_clicks: Rc::clone(&bg_clicks),
        closes: Rc::clone(&closes),
    });
    let root = AnyView::from_view(view.clone());
    let mut window = WindowContext::new(Size::new(400.0, 300.0), 1.0);
    window.focus(modal_focus);
    let mut measurer = MonospaceEstimateMeasurer;

    let scene = window.render_root(&root, &mut cx, &mut measurer);
    // Reactive opacity emits PushOpacity wrapping the modal card and its text.
    assert!(
        scene.commands().iter().any(
            |c| matches!(c, SceneCommand::PushOpacity { alpha } if (*alpha - 0.75).abs() < 0.01)
        )
    );

    // Clicking inside the centered modal card (200, 150) neither hits background nor dismisses.
    click(&mut window, &mut cx, 200.0, 150.0);
    assert_eq!(*bg_clicks.borrow(), 0);
    assert_eq!(*closes.borrow(), 0);

    // Pressing inside the card and releasing on the scrim does NOT dismiss.
    mouse_down(&mut window, &mut cx, 200.0, 150.0, 1);
    mouse_up(&mut window, &mut cx, 10.0, 10.0, 1);
    assert_eq!(*closes.borrow(), 0);

    // Clicking directly on the backdrop scrim (10, 10) dismisses the modal without clicking background.
    click(&mut window, &mut cx, 10.0, 10.0);
    assert_eq!(*closes.borrow(), 1);
    assert_eq!(*bg_clicks.borrow(), 0);
    assert_eq!(view.read(&cx).map(|v| v.open), Some(false));

    // Re-open and verify Escape dismisses.
    view.update(&mut cx, |v, cx| {
        v.open = true;
        cx.notify();
    });
    window.focus(modal_focus);
    let _ = window.render_root(&root, &mut cx, &mut measurer);
    key_down(&mut window, &mut cx, InputKey::Escape, Modifiers::NONE);
    assert_eq!(*closes.borrow(), 2);
    assert_eq!(view.read(&cx).map(|v| v.open), Some(false));

    // When closed, background button receives clicks again.
    let _ = window.render_root(&root, &mut cx, &mut measurer);
    click(&mut window, &mut cx, 100.0, 100.0);
    assert_eq!(*bg_clicks.borrow(), 1);
}

#[test]
fn modal_backdrop_press_survives_a_redraw_between_press_and_release() {
    struct RedrawHarness {
        open: bool,
        closes: Rc<RefCell<usize>>,
    }

    impl View for RedrawHarness {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            let closes = Rc::clone(&self.closes);
            // No \`track_focus\`: the press must keep its own origin across a redraw.
            div()
                .size_full()
                .child(
                    modal(self.open, "Redraw", text("Body").size(13.0)).on_close(move |_w, _cx| {
                        *closes.borrow_mut() += 1;
                    }),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let closes = Rc::new(RefCell::new(0usize));
    let view = cx.new_entity(|_| RedrawHarness {
        open: true,
        closes: Rc::clone(&closes),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(400.0, 300.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;
    let _ = window.render_root(&root, &mut cx, &mut measurer);

    // Press on the scrim, then redraw before releasing.
    mouse_down(&mut window, &mut cx, 10.0, 10.0, 1);
    let _ = window.render_root(&root, &mut cx, &mut measurer);
    mouse_up(&mut window, &mut cx, 10.0, 10.0, 1);

    assert_eq!(
        *closes.borrow(),
        1,
        "a backdrop press must still dismiss after a redraw"
    );
}

#[test]
fn menu_escape_does_not_bubble_without_an_on_close_callback() {
    struct EscapeHarness {
        menu_model: Entity<MenuModel>,
        bubbled: Rc<RefCell<usize>>,
    }

    impl View for EscapeHarness {
        fn view(&self, ui: &Ui<Self>) -> Node {
            div()
                .size_full()
                .on_key_down(ui.action_with(|this, _, _| {
                    *this.bubbled.borrow_mut() += 1;
                }))
                .child(
                    menu(&self.menu_model)
                        .w(px(160.0))
                        .item(MenuItemSpec::item("Save")),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let menu_model = cx.new_entity(MenuModel::new);
    let focus_id = menu_model.read(&cx).map(|m| m.focus_id()).expect("fid");
    let bubbled = Rc::new(RefCell::new(0usize));
    let view = cx.new_entity(|_| EscapeHarness {
        menu_model: menu_model.clone(),
        bubbled: Rc::clone(&bubbled),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(300.0, 220.0), 1.0);
    window.focus(focus_id);
    let mut measurer = MonospaceEstimateMeasurer;
    let _ = window.render_root(&root, &mut cx, &mut measurer);

    key_down(&mut window, &mut cx, InputKey::Escape, Modifiers::NONE);
    assert_eq!(
        *bubbled.borrow(),
        0,
        "Escape must be consumed by the menu even without on_close"
    );
}

#[test]
fn menu_activation_dismisses_like_select() {
    struct ActivateHarness {
        menu_model: Entity<MenuModel>,
        activated: Rc<RefCell<Vec<String>>>,
        closes: Rc<RefCell<usize>>,
    }

    impl View for ActivateHarness {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            let activated = Rc::clone(&self.activated);
            let closes = Rc::clone(&self.closes);
            div()
                .size_full()
                .child(
                    menu(&self.menu_model)
                        .w(px(180.0))
                        .item(
                            MenuItemSpec::item("Save")
                                .id("save")
                                .on_select(move |_w, _cx| {
                                    activated.borrow_mut().push("save".to_owned())
                                }),
                        )
                        .on_close(move |_w, _cx| {
                            *closes.borrow_mut() += 1;
                        }),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let menu_model = cx.new_entity(MenuModel::new);
    let focus_id = menu_model.read(&cx).map(|m| m.focus_id()).expect("fid");
    let events = Rc::new(RefCell::new(Vec::new()));
    let sub = Rc::clone(&events);
    let _sub = cx.subscribe(&menu_model, move |ev: &MenuEvent, _cx| {
        sub.borrow_mut().push(ev.clone());
    });
    let activated = Rc::new(RefCell::new(Vec::new()));
    let closes = Rc::new(RefCell::new(0usize));
    let view = cx.new_entity(|_| ActivateHarness {
        menu_model: menu_model.clone(),
        activated: Rc::clone(&activated),
        closes: Rc::clone(&closes),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(300.0, 220.0), 1.0);
    window.focus(focus_id);
    let mut measurer = MonospaceEstimateMeasurer;
    let _ = window.render_root(&root, &mut cx, &mut measurer);

    key_down(&mut window, &mut cx, InputKey::ArrowDown, Modifiers::NONE);
    key_down(&mut window, &mut cx, InputKey::Enter, Modifiers::NONE);

    assert_eq!(activated.borrow().as_slice(), &["save"]);
    assert_eq!(*closes.borrow(), 1, "activation must dismiss the menu");
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| matches!(e, MenuEvent::Closed))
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
    let model = cx.new_entity(|cx| TextFieldModel::new("keep me", cx));
    let errors = std::rc::Rc::new(std::cell::Cell::new(0));
    let observed = errors.clone();
    let _sub = cx.subscribe(&model, move |e: &TextFieldEvent, _| {
        if matches!(e, TextFieldEvent::ClipboardError(DesktopError::Busy(_))) {
            observed.set(observed.get() + 1);
        }
    });
    let view = cx.new_entity(|_| TextFieldHarness {
        field: model.clone(),
        password: false,
        read_only: false,
        submitted: Rc::new(RefCell::new(Vec::new())),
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
