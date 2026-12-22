//! Integration tests for `RichText`, `Markdown`, `Dock`, and live
//! `InputEvent::ModifiersChanged` pointer modifier propagation.

use std::cell::RefCell;
use std::rc::Rc;

use meneau_core::{
    ClickCount, Color, InputEvent, Modifiers, Point, PointerButton, PointerContact, PointerEvent,
    PointerId, Scene, SceneTextRun, Size, px,
};
use meneau_ui::runtime::{
    AnyView, AppContext, DockEvent, DockModel, DockNode, DockPaneId, Entity, InlineToken, IntoNode,
    IntoUiElement, MarkdownBlock, MonospaceEstimateMeasurer, Node, RichSpan, ScrollViewModel,
    SplitDirection, TableAlignment, Ui, View, WindowContext, div, dock, markdown,
    parse_inline_tokens, parse_markdown_blocks, popover, rich_text, scroll_view, text, tooltip,
};

/// The scene text run whose text is exactly `text`.
fn run_for<'a>(scene: &'a Scene, text: &str) -> &'a SceneTextRun {
    scene
        .texts()
        .iter()
        .find(|run| run.text.as_ref() == text)
        .unwrap_or_else(|| panic!("no scene text run for {text:?}"))
}

fn press_and_release(window: &mut WindowContext, cx: &mut AppContext, pt: Point) {
    window.dispatch_input(
        InputEvent::Pointer(PointerEvent::Pressed {
            pointer_id: PointerId::MOUSE,
            position: pt,
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: PointerContact::NONE,
        }),
        cx,
    );
    window.dispatch_input(
        InputEvent::Pointer(PointerEvent::Released {
            pointer_id: PointerId::MOUSE,
            position: pt,
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: PointerContact::NONE,
        }),
        cx,
    );
}

#[test]
fn rich_text_emits_single_scene_text_run_with_exact_spans_and_handles_links() {
    struct RichView {
        clicked: Rc<RefCell<Vec<String>>>,
        observed_mods: Rc<RefCell<Vec<Modifiers>>>,
    }

    impl View for RichView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            let clicked = Rc::clone(&self.clicked);
            let mods = Rc::clone(&self.observed_mods);
            div()
                .size_full()
                .p(px(8.0))
                .child(
                    rich_text()
                        .size(14.0)
                        .push_str("Hello ")
                        .span(RichSpan::new("bold").bold().color(Color::rgb(255, 100, 0)))
                        .push_str(" and ")
                        .span(RichSpan::new("docs").link("https://meneau.dev"))
                        .on_link(move |url, window, _cx| {
                            clicked.borrow_mut().push(url.to_owned());
                            mods.borrow_mut().push(window.modifiers());
                        }),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let clicked = Rc::new(RefCell::new(Vec::new()));
    let observed_mods = Rc::new(RefCell::new(Vec::new()));
    let view = cx.new_entity(|_| RichView {
        clicked: Rc::clone(&clicked),
        observed_mods: Rc::clone(&observed_mods),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(300.0, 80.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;

    let scene = window.render_root(&root, &mut cx, &mut measurer);
    assert_eq!(scene.texts().len(), 1);
    let run = &scene.texts()[0];
    assert_eq!(run.text.as_ref(), "Hello bold and docs");
    assert_eq!(run.spans.len(), 2);
    assert_eq!(run.spans[0].range, 6..10);
    assert_eq!(run.spans[0].weight, Some(700));
    assert_eq!(run.spans[0].color, Some(Color::rgb(255, 100, 0)));
    assert_eq!(run.spans[1].range, 15..19);
    assert_eq!(run.spans[1].underline, Some(true));

    // Emit standalone Ctrl modifier change, then click the link text itself.
    // "Hello bold and docs": the link starts at source char 15 and the
    // monospace fallback gives every character the same 8.4px advance.
    let link_x = run.bounds.x + 15.5 * 14.0 * 0.6;
    window.dispatch_input(InputEvent::ModifiersChanged(Modifiers::CONTROL), &mut cx);
    press_and_release(&mut window, &mut cx, Point::new(link_x, run.bounds.y + 5.0));
    assert_eq!(clicked.borrow().as_slice(), ["https://meneau.dev"]);
    assert_eq!(observed_mods.borrow().as_slice(), [Modifiers::CONTROL]);
}

#[test]
fn markdown_parses_blocks_and_inline_tokens_and_renders_to_scene() {
    let source = "\
# Meneau Title

A paragraph with **bold**, *italic*, `code`, ~~old~~, and [site](https://example.com).

> Quoted note

- First item
2. Second item

---

```rust
fn main() {}
```
";

    let blocks = parse_markdown_blocks(source);
    assert!(matches!(blocks[0], MarkdownBlock::Heading { level: 1, .. }));
    assert!(matches!(blocks[1], MarkdownBlock::Paragraph(_)));
    assert!(matches!(blocks[2], MarkdownBlock::BlockQuote(_)));
    assert!(matches!(
        blocks[3],
        MarkdownBlock::ListItem { ref marker, .. } if marker == "•"
    ));
    assert!(matches!(
        blocks[4],
        MarkdownBlock::ListItem { ref marker, .. } if marker == "2."
    ));
    assert_eq!(blocks[5], MarkdownBlock::Rule);
    assert!(matches!(
        blocks[6],
        MarkdownBlock::CodeBlock {
            language: Some(ref lang),
            ref code,
        } if lang == "rust" && code == "fn main() {}"
    ));

    let inline = parse_inline_tokens("**b** *i* `c` ~~s~~ [l](u)");
    assert!(inline.contains(&InlineToken::Bold("b".to_owned())));
    assert!(inline.contains(&InlineToken::Italic("i".to_owned())));
    assert!(inline.contains(&InlineToken::Code("c".to_owned())));
    assert!(inline.contains(&InlineToken::Strikethrough("s".to_owned())));
    assert!(inline.contains(&InlineToken::Link {
        label: "l".to_owned(),
        url: "u".to_owned(),
    }));

    struct MdView(String);
    impl View for MdView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            div()
                .size_full()
                .p(px(12.0))
                .child(markdown(self.0.clone()).w(px(360.0)))
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let view = cx.new_entity(|_| MdView(source.to_owned()));
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(400.0, 500.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;
    let scene = window.render_root(&root, &mut cx, &mut measurer);
    // Headings, paragraph, blockquote, list items, language label, and code body all emit SceneTextRuns.
    assert!(scene.texts().len() >= 7);
    assert!(
        scene
            .texts()
            .iter()
            .any(|t| t.text.as_ref() == "Meneau Title")
    );
    assert!(
        scene
            .texts()
            .iter()
            .any(|t| t.text.as_ref() == "fn main() {}")
    );
}

#[test]
fn dock_renders_split_panes_and_handles_tab_selection_closing_and_splitting() {
    struct DockView {
        dock_model: Entity<DockModel>,
    }

    impl View for DockView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            div()
                .size_full()
                .child(dock(
                    self.dock_model.clone(),
                    |pane, _idx, title, _window, _cx| {
                        div()
                            .size_full()
                            .p(px(8.0))
                            .child(text(format!("pane-{}:{title}", pane.get())))
                            .into_any_element()
                    },
                ))
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let left_id = DockPaneId::new(1);
    let right_id = DockPaneId::new(2);
    let tree = DockNode::split(
        SplitDirection::Horizontal,
        0.5,
        DockNode::pane(left_id, ["main.rs", "lib.rs"]),
        DockNode::pane(right_id, ["Terminal"]),
    );
    let dock_model = cx.new_entity(|ecx| DockModel::new(tree, ecx));
    let events = Rc::new(RefCell::new(Vec::new()));
    let events_sub = Rc::clone(&events);
    let _sub = cx.subscribe(&dock_model, move |ev: &DockEvent, _cx| {
        events_sub.borrow_mut().push(ev.clone());
    });

    let active_sig = dock_model
        .read(&cx)
        .expect("dock model")
        .active_pane_signal();
    assert_eq!(active_sig.get(&cx), Some(left_id));

    let view = cx.new_entity(|_| DockView {
        dock_model: dock_model.clone(),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(600.0, 400.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;
    let scene = window.render_root(&root, &mut cx, &mut measurer);

    // Both panes' active tab contents are rendered as SceneTextRuns.
    assert!(
        scene
            .texts()
            .iter()
            .any(|t| t.text.as_ref() == "pane-1:main.rs")
    );
    assert!(
        scene
            .texts()
            .iter()
            .any(|t| t.text.as_ref() == "pane-2:Terminal")
    );
    // Splitter entity was created lazily for the root split path [].
    assert!(dock_model.read(&cx).unwrap().splitter_entity(&[]).is_some());

    // Click inside right pane body -> switches active pane to right_id.
    press_and_release(&mut window, &mut cx, Point::new(450.0, 200.0));
    assert_eq!(active_sig.get(&cx), Some(right_id));

    // Switch tab on left pane, close tab 0, and split right pane vertically.
    dock_model.update(&mut cx, |m, mcx| {
        assert!(m.select_tab(left_id, 1, mcx));
        assert_eq!(m.active_tab_title(left_id), Some("lib.rs"));
        assert!(m.close_tab(left_id, 0, mcx));
        assert_eq!(m.active_tab_title(left_id), Some("lib.rs"));
        let third = m
            .split_pane(right_id, SplitDirection::Vertical, 0.5, ["Output"], mcx)
            .expect("split succeeds");
        assert_eq!(m.active_pane(), third);
        assert_eq!(m.active_tab_title(third), Some("Output"));
    });

    let scene2 = window.render_root(&root, &mut cx, &mut measurer);
    assert!(
        scene2
            .texts()
            .iter()
            .any(|t| t.text.as_ref() == "pane-1:lib.rs")
    );
    assert!(
        scene2
            .texts()
            .iter()
            .any(|t| t.text.as_ref() == "pane-3:Output")
    );
    assert!(events.borrow().len() >= 4);
}

#[test]
fn wrapped_text_measures_every_row_and_places_following_siblings_below_it() {
    struct WrapView {
        long: String,
    }

    impl View for WrapView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            div()
                .size_full()
                .flex_col()
                .child(
                    div()
                        .flex_col()
                        .w(px(120.0))
                        .gap(2.0)
                        .child(text(self.long.clone()).size(14.0).wrap())
                        .child(text("after").size(14.0)),
                )
                .into_node()
        }
    }

    let long = "one two three four five six seven eight nine ten eleven twelve".to_owned();
    let mut cx = AppContext::new();
    let view = cx.new_entity(|_| WrapView { long: long.clone() });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(240.0, 200.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;
    let scene = window.render_root(&root, &mut cx, &mut measurer);

    let line_height = 14.0 * 1.4;
    let wrapped = run_for(&scene, &long);
    assert!(
        wrapped.bounds.height > line_height * 2.0,
        "wrapped run must report every row, got height {}",
        wrapped.bounds.height
    );
    assert!(wrapped.bounds.width <= 120.0 + 0.01);
    let after = run_for(&scene, "after");
    assert!(
        after.bounds.y >= wrapped.bounds.bottom() - 0.01,
        "the following sibling must start below the wrapped text: {} vs {}",
        after.bounds.y,
        wrapped.bounds.bottom()
    );
}

#[test]
fn markdown_long_paragraph_wraps_into_multiple_rows() {
    struct MdView {
        source: String,
    }

    impl View for MdView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            div()
                .flex_col()
                .child(markdown(self.source.clone()).w(px(140.0)))
                .into_node()
        }
    }

    let source = "Lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod tempor";
    let mut cx = AppContext::new();
    let view = cx.new_entity(|_| MdView {
        source: source.to_owned(),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(300.0, 300.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;
    let scene = window.render_root(&root, &mut cx, &mut measurer);

    let paragraph = run_for(&scene, source);
    assert!(
        paragraph.bounds.height > 14.0 * 1.4 * 2.0,
        "a long markdown paragraph must report every wrapped row, got {}",
        paragraph.bounds.height
    );
}

#[test]
fn overlays_nested_in_an_open_popover_prepaint_and_paint() {
    struct NestedView {
        clicks: Rc<RefCell<usize>>,
    }

    impl View for NestedView {
        fn view(&self, ui: &Ui<Self>) -> Node {
            div()
                .size_full()
                .child(popover(
                    true,
                    text("outer trigger"),
                    div()
                        .p(px(40.0))
                        .child(popover(
                            true,
                            text("inner trigger"),
                            div().w(px(160.0)).p(px(20.0)).child(
                                div()
                                    .h(px(24.0))
                                    .on_activate(ui.action(|this, _| {
                                        *this.clicks.borrow_mut() += 1;
                                    }))
                                    .child(text("nested button")),
                            ),
                        ))
                        .child(tooltip("nested hint", text("hint trigger")).open(true)),
                ))
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let clicks = Rc::new(RefCell::new(0));
    let view = cx.new_entity(|_| NestedView {
        clicks: Rc::clone(&clicks),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(480.0, 360.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;
    let scene = window.render_root(&root, &mut cx, &mut measurer);

    // The tooltip pill is paint-deferred from inside the popover's deferred
    // paint, so a single drain would drop it.
    assert!(
        scene
            .texts()
            .iter()
            .any(|t| t.text.as_ref() == "nested hint"),
        "a tooltip inside open popover content must paint"
    );
    let button = run_for(&scene, "nested button");
    assert!(
        button.bounds.width > 0.0,
        "the nested surface must lay out with a real box"
    );
    // And the nested surface registers hitboxes: its content is clickable.
    press_and_release(
        &mut window,
        &mut cx,
        Point::new(button.bounds.x + 2.0, button.bounds.y + 2.0),
    );
    assert_eq!(
        *clicks.borrow(),
        1,
        "a popover nested in a popover must register hitboxes"
    );
}

#[test]
fn click_survives_a_hit_node_inserted_between_press_and_release() {
    struct ShiftView {
        insert: bool,
        target_clicks: Rc<RefCell<usize>>,
        inserted_clicks: Rc<RefCell<usize>>,
    }

    impl View for ShiftView {
        fn view(&self, ui: &Ui<Self>) -> Node {
            let mut root = div().flex_col().size_full().p(px(20.0));
            if self.insert {
                // A zero-size absolute sibling earlier in the hit tree adds a hit
                // node before the target without moving it or covering it.
                root = root.child(
                    div()
                        .absolute()
                        .w(px(0.0))
                        .h(px(0.0))
                        .on_activate(ui.action(|this, _| {
                            *this.inserted_clicks.borrow_mut() += 1;
                        })),
                );
            }
            root.child(
                div()
                    .w(px(80.0))
                    .h(px(24.0))
                    .on_activate(ui.action(|this, _| {
                        *this.target_clicks.borrow_mut() += 1;
                    })),
            )
            .into_node()
        }
    }

    let mut cx = AppContext::new();
    let target_clicks = Rc::new(RefCell::new(0));
    let inserted_clicks = Rc::new(RefCell::new(0));
    let view = cx.new_entity(|_| ShiftView {
        insert: false,
        target_clicks: Rc::clone(&target_clicks),
        inserted_clicks: Rc::clone(&inserted_clicks),
    });
    let root = AnyView::from_view(view.clone());
    let mut window = WindowContext::new(Size::new(240.0, 160.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;
    let _ = window.render_root(&root, &mut cx, &mut measurer);

    let point = Point::new(30.0, 30.0);
    window.dispatch_input(
        InputEvent::Pointer(PointerEvent::Pressed {
            pointer_id: PointerId::MOUSE,
            position: point,
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: PointerContact::NONE,
        }),
        &mut cx,
    );

    // The app inserts a node before the pressed one and redraws mid-gesture.
    view.update(&mut cx, |state, cx| {
        state.insert = true;
        cx.notify();
    });
    let _ = window.render_root(&root, &mut cx, &mut measurer);

    window.dispatch_input(
        InputEvent::Pointer(PointerEvent::Released {
            pointer_id: PointerId::MOUSE,
            position: point,
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: PointerContact::NONE,
        }),
        &mut cx,
    );

    assert_eq!(
        *target_clicks.borrow(),
        1,
        "the click must reach the element the press started on"
    );
    assert_eq!(
        *inserted_clicks.borrow(),
        0,
        "the click must not be delivered to the node that took the old index"
    );
}

#[test]
fn markdown_paragraph_interruption_and_stray_delimiters() {
    // CommonMark only lets a list starting at '1.' interrupt a paragraph.
    let blocks = parse_markdown_blocks("Version\n2024. shipped today");
    assert_eq!(
        blocks.len(),
        1,
        "a later number must not interrupt a paragraph"
    );
    assert_eq!(
        blocks[0],
        MarkdownBlock::Paragraph(vec![InlineToken::Text(
            "Version 2024. shipped today".to_owned()
        )])
    );

    // A '1.' list still interrupts.
    let blocks = parse_markdown_blocks("Intro\n1. First item");
    assert!(matches!(blocks[1], MarkdownBlock::ListItem { ref marker, .. } if marker == "1."));

    // A closing run longer than the delimiter keeps the extra delimiter literal
    // inside the span instead of emitting a stray Text token after it.
    let tokens = parse_inline_tokens("**bold and *italic***");
    assert_eq!(
        tokens,
        vec![InlineToken::Bold("bold and *italic*".to_owned())]
    );
}

#[test]
fn scroll_to_bottom_after_appending_rows_lands_at_the_new_maximum() {
    struct RowsView {
        model: Entity<ScrollViewModel>,
        rows: usize,
    }

    impl View for RowsView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            div()
                .size_full()
                .child(
                    scroll_view(&self.model).w(px(120.0)).h(px(100.0)).child(
                        div().flex_col().children(
                            (0..self.rows)
                                .map(|row| div().h(px(20.0)).child(text(format!("row {row}")))),
                        ),
                    ),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let model = cx.new_entity(ScrollViewModel::new);
    let view = cx.new_entity(|_| RowsView {
        model: model.clone(),
        rows: 3,
    });
    let root = AnyView::from_view(view.clone());
    let mut window = WindowContext::new(Size::new(240.0, 160.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;
    let _ = window.render_root(&root, &mut cx, &mut measurer);
    assert_eq!(model.read(&cx).map(|m| m.max_scroll_y()), Some(0.0));

    // Append rows and ask for the bottom in the same update.
    view.update(&mut cx, |state, cx| {
        state.rows = 40;
        state
            .model
            .update(cx.app(), |m, mcx| m.scroll_to_bottom(mcx));
        cx.notify();
    });
    let _ = window.render_root(&root, &mut cx, &mut measurer);

    let (offset, max) = model
        .read(&cx)
        .map(|m| (m.offset_y(), m.max_scroll_y()))
        .expect("model");
    assert!(max > 0.0, "the content must be taller than the viewport");
    assert!(
        (offset - max).abs() < 0.5,
        "scroll_to_bottom must land at the new maximum: {offset} vs {max}"
    );
}

#[test]
fn rich_text_links_are_click_and_report_their_own_url() {
    struct LinksView {
        clicked: Rc<RefCell<Vec<String>>>,
    }

    impl View for LinksView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            let clicked = Rc::clone(&self.clicked);
            div()
                .size_full()
                .p(px(8.0))
                .child(
                    rich_text()
                        .size(14.0)
                        .push_str("before ")
                        .span(RichSpan::new("one").link("https://one"))
                        .push_str(" middle ")
                        .span(RichSpan::new("two").link("https://two"))
                        .push_str(" end")
                        .on_link(move |url, _window, _cx| {
                            clicked.borrow_mut().push(url.to_owned());
                        }),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let clicked = Rc::new(RefCell::new(Vec::new()));
    let view = cx.new_entity(|_| LinksView {
        clicked: Rc::clone(&clicked),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(320.0, 120.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;
    let scene = window.render_root(&root, &mut cx, &mut measurer);
    let run = run_for(&scene, "before one middle two end");
    // "before one middle two end": "two" occupies source chars 18..21 and the
    // monospace fallback gives every character the same advance.
    let char_width = 14.0 * 0.6;
    press_and_release(
        &mut window,
        &mut cx,
        Point::new(run.bounds.x + 18.5 * char_width, run.bounds.y + 5.0),
    );
    assert_eq!(
        clicked.borrow().as_slice(),
        ["https://two"],
        "a click on the second link must report the second url"
    );

    // Inside the paragraph, outside every link: nothing happens.
    press_and_release(
        &mut window,
        &mut cx,
        Point::new(run.bounds.x + 2.0 * char_width, run.bounds.y + 5.0),
    );
    assert_eq!(clicked.borrow().len(), 1);
}

#[test]
fn clipped_rich_text_link_is_not_clickable_outside_the_clip() {
    struct ClipView {
        clicked: Rc<RefCell<Vec<String>>>,
    }

    impl View for ClipView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            let clicked = Rc::clone(&self.clicked);
            div()
                .size_full()
                .p(px(10.0))
                .child(
                    div().w(px(60.0)).h(px(28.0)).clip().child(
                        rich_text()
                            .size(14.0)
                            .push_str("aaaaaaaaaa")
                            .span(RichSpan::new("bbbb").link("https://b"))
                            .on_link(move |url, _window, _cx| {
                                clicked.borrow_mut().push(url.to_owned());
                            }),
                    ),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let clicked = Rc::new(RefCell::new(Vec::new()));
    let view = cx.new_entity(|_| ClipView {
        clicked: Rc::clone(&clicked),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(200.0, 160.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;
    let _ = window.render_root(&root, &mut cx, &mut measurer);

    // The link sits on the second estimated row (>= 19.6px into the paragraph).
    // Clicking it above the clip bottom reaches it; clicking the same row below
    // the clipped box must not.
    press_and_release(&mut window, &mut cx, Point::new(40.0, 10.0 + 22.0));
    assert_eq!(clicked.borrow().as_slice(), ["https://b"]);

    press_and_release(&mut window, &mut cx, Point::new(40.0, 10.0 + 34.0));
    assert_eq!(
        clicked.borrow().len(),
        1,
        "a link scrolled out of the clip must not stay clickable"
    );
}

#[test]
fn markdown_paragraph_links_report_their_own_urls() {
    struct MdLinks {
        clicked: Rc<RefCell<Vec<String>>>,
    }

    impl View for MdLinks {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            let clicked = Rc::clone(&self.clicked);
            div()
                .size_full()
                .child(
                    markdown("[a](https://a) and [b](https://b)")
                        .w(px(300.0))
                        .on_link(move |url, _window, _cx| {
                            clicked.borrow_mut().push(url.to_owned());
                        }),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let clicked = Rc::new(RefCell::new(Vec::new()));
    let view = cx.new_entity(|_| MdLinks {
        clicked: Rc::clone(&clicked),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(360.0, 120.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;
    let scene = window.render_root(&root, &mut cx, &mut measurer);

    // The paragraph reads "a and b"; the second link is its last character.
    let paragraph = run_for(&scene, "a and b");
    press_and_release(
        &mut window,
        &mut cx,
        Point::new(
            paragraph.bounds.x + 6.5 * 14.0 * 0.6,
            paragraph.bounds.y + 5.0,
        ),
    );
    assert_eq!(clicked.borrow().as_slice(), ["https://b"]);
}

#[test]
fn popover_anchored_paints_and_dismisses_on_outside_click() {
    use meneau_core::Rect;

    struct AnchoredView {
        open: Rc<RefCell<bool>>,
    }

    impl View for AnchoredView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            let open = *self.open.borrow();
            let open_dismiss = Rc::clone(&self.open);
            div()
                .size_full()
                .child(
                    meneau_ui::runtime::Popover::anchored(
                        open,
                        Rect::new(20.0, 20.0, 80.0, 24.0),
                        div().w(px(120.0)).h(px(40.0)).child("Anchored Body"),
                    )
                    .on_close(move |_, _| {
                        *open_dismiss.borrow_mut() = false;
                    }),
                )
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let open = Rc::new(RefCell::new(true));
    let view = cx.new_entity(|_| AnchoredView {
        open: Rc::clone(&open),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(300.0, 200.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;
    let scene = window.render_root(&root, &mut cx, &mut measurer);

    // The anchored popover surface must paint even though its host is 0×0.
    let _ = run_for(&scene, "Anchored Body");

    // Clicking outside the anchored popover must fire `on_close`.
    press_and_release(&mut window, &mut cx, Point::new(280.0, 180.0));
    assert!(!*open.borrow());
}

#[test]
fn text_area_scroll_to_bottom_paints_bottom_lines_on_first_frame() {
    use meneau_ui::runtime::{TextArea, TextAreaModel};

    struct EditorView {
        model: Entity<TextAreaModel>,
    }

    impl View for EditorView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            div()
                .size_full()
                .child(TextArea::new(self.model.clone()).h(px(80.0)))
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let doc: String = (0..40)
        .map(|i| format!("line-{i:02}"))
        .collect::<Vec<_>>()
        .join("\n");
    let model = cx.new_entity(|cx| TextAreaModel::new(doc, cx));
    model.update(&mut cx, |m, cx| m.scroll_to_bottom(cx));

    let view = cx.new_entity(|_| EditorView {
        model: model.clone(),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(300.0, 120.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;
    let scene = window.render_root(&root, &mut cx, &mut measurer);

    let range = model.read(&cx).unwrap().visible_line_range();
    assert!(
        range.contains(&39),
        "visible_line_range should include bottom line immediately: {range:?}"
    );
    let _ = run_for(&scene, "line-39");
}

#[test]
fn nested_entity_update_defers_observers_until_outer_entity_is_released() {
    struct Outer {
        value: i32,
        inner: Entity<Inner>,
    }
    struct Inner {
        value: i32,
    }
    struct Watcher;

    let mut cx = AppContext::new();
    let inner = cx.new_entity(|_| Inner { value: 0 });
    let outer = cx.new_entity(|_| Outer {
        value: 1,
        inner: inner.clone(),
    });
    let watcher = cx.new_entity(|_| Watcher);

    let seen_outer = Rc::new(RefCell::new(Vec::new()));
    let seen_outer_clone = Rc::clone(&seen_outer);
    let _sub1 = watcher.update(&mut cx, |_, cx| {
        cx.observe(&outer, move |_, observed, cx| {
            if let Some(o) = observed.read(cx.app()) {
                seen_outer_clone.borrow_mut().push(o.value);
            }
        })
    });

    let inner_updated_outer = Rc::new(RefCell::new(false));
    let flag = Rc::clone(&inner_updated_outer);
    let _sub2 = outer.update(&mut cx, |_, cx| {
        cx.observe(&inner, move |this, _observed, _cx| {
            this.value += 10;
            *flag.borrow_mut() = true;
        })
    });

    outer.update(&mut cx, |o, cx| {
        o.value = 5;
        cx.notify();
        let inner_handle = o.inner.clone();
        inner_handle.update(cx.app(), |i, cx| {
            i.value = 99;
            cx.notify();
        });
    });

    assert!(*inner_updated_outer.borrow());
    assert_eq!(outer.read(&cx).unwrap().value, 15);
    assert!(!seen_outer.borrow().is_empty());
}

#[test]
fn markdown_parses_and_renders_gfm_tables_and_bold_inline_code() {
    let source = "\
## Deliverables
| File | Size | Purpose |
|:---|:---:|---:|
| `teacup.glb` | 3.22 MB | **fresh import of `teacup.glb` only** |
| `teacup.fbx` | 2.84 MB | Escaped \\| pipe and `a | b` code |
";
    let blocks = parse_markdown_blocks(source);
    assert_eq!(blocks.len(), 2);
    match &blocks[1] {
        MarkdownBlock::Table {
            headers,
            alignments,
            rows,
        } => {
            assert_eq!(headers.len(), 3);
            assert_eq!(
                alignments,
                &vec![
                    TableAlignment::Left,
                    TableAlignment::Center,
                    TableAlignment::Right,
                ]
            );
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[0][0], vec![InlineToken::Code("teacup.glb".to_owned())]);
            assert!(matches!(rows[1][2].first(), Some(InlineToken::Text(s)) if s.contains('|')));
        }
        other => panic!("expected Table block, got {other:?}"),
    }

    struct TableView {
        src: String,
    }
    impl View for TableView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            div()
                .size_full()
                .child(markdown(self.src.clone()).font_size(14.0))
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let view = cx.new_entity(|_| TableView {
        src: source.to_owned(),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(680.0, 420.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;
    let scene = window.render_root(&root, &mut cx, &mut measurer);

    // Every header & body cell must render as its own text run (never raw `|---|`),
    // and inline code inside bold must strip backticks cleanly.
    let texts: Vec<&str> = scene.texts().iter().map(|r| r.text.as_ref()).collect();
    assert!(texts.contains(&"File"));
    assert!(texts.contains(&"Size"));
    assert!(texts.contains(&"Purpose"));
    assert!(texts.contains(&"teacup.glb"));
    assert!(texts.contains(&"fresh import of teacup.glb only"));
    assert!(
        !texts.iter().any(|t| t.contains("|---|")),
        "raw table delimiter leaked into rendered text: {texts:?}"
    );
    // Header columns must lie left-to-right on the same horizontal row.
    let file_run = run_for(&scene, "File");
    let size_run = run_for(&scene, "Size");
    let purpose_run = run_for(&scene, "Purpose");
    assert!((file_run.bounds.y - size_run.bounds.y).abs() < 2.0);
    assert!((size_run.bounds.y - purpose_run.bounds.y).abs() < 2.0);
    assert!(file_run.bounds.x < size_run.bounds.x);
    assert!(size_run.bounds.x < purpose_run.bounds.x);
}

#[test]
fn markdown_joins_soft_wrapped_list_items_and_reflows_when_widened() {
    let source = "\
- 边框缩放由应用驱动：每次指针移动同步完成按新尺寸排版、
  绘制，再提交窗口矩形与帧，窗口与内容同帧上屏。
- English soft-wrapped bullet item that spans
  across two source lines cleanly.
";

    let blocks = parse_markdown_blocks(source);
    assert_eq!(
        blocks.len(),
        2,
        "soft-wrapped continuation lines must stay inside their ListItem: {blocks:?}"
    );
    match &blocks[0] {
        MarkdownBlock::ListItem { spans, .. } => {
            assert_eq!(
                spans,
                &vec![InlineToken::Text(
                    "边框缩放由应用驱动：每次指针移动同步完成按新尺寸排版、绘制，再提交窗口矩形与帧，窗口与内容同帧上屏。".to_owned()
                )]
            );
        }
        other => panic!("expected first ListItem, got {other:?}"),
    }
    match &blocks[1] {
        MarkdownBlock::ListItem { spans, .. } => {
            assert_eq!(
                spans,
                &vec![InlineToken::Text(
                    "English soft-wrapped bullet item that spans across two source lines cleanly."
                        .to_owned()
                )]
            );
        }
        other => panic!("expected second ListItem, got {other:?}"),
    }

    struct MdResizeView {
        src: String,
    }
    impl View for MdResizeView {
        fn view(&self, _cx: &Ui<Self>) -> Node {
            div()
                .size_full()
                .child(markdown(self.src.clone()).font_size(14.0))
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let view = cx.new_entity(|_| MdResizeView {
        src: source.to_owned(),
    });
    let root = AnyView::from_view(view);
    let mut window = WindowContext::new(Size::new(360.0, 400.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;
    let narrow_scene = window.render_root(&root, &mut cx, &mut measurer);
    let narrow_run = run_for(
        &narrow_scene,
        "English soft-wrapped bullet item that spans across two source lines cleanly.",
    );

    // Widen the viewport (like stretching the right inspector dock): the bullet
    // item must expand to the wider width and reduce its wrapped height on Frame 1.
    window.set_viewport(Size::new(960.0, 400.0), 1.0);
    let wide_scene = window.render_root(&root, &mut cx, &mut measurer);
    let wide_run = run_for(
        &wide_scene,
        "English soft-wrapped bullet item that spans across two source lines cleanly.",
    );
    assert!(
        wide_run.bounds.width > narrow_run.bounds.width + 300.0,
        "list item text must expand across widened pane (narrow={}, wide={})",
        narrow_run.bounds.width,
        wide_run.bounds.width
    );
    assert!(
        wide_run.bounds.height < narrow_run.bounds.height,
        "widened list item must reflow into fewer rows (narrow_h={}, wide_h={})",
        narrow_run.bounds.height,
        wide_run.bounds.height
    );
}

#[test]
fn nested_click_on_another_link_sharing_the_handler_is_skipped() {
    use std::cell::Cell;
    struct Links {
        markdown: bool,
        target: Rc<Cell<Point>>,
        clicks: Rc<RefCell<Vec<String>>>,
    }
    impl View for Links {
        fn view(&self, _: &Ui<Self>) -> Node {
            let target = self.target.clone();
            let clicks = self.clicks.clone();
            let handler = move |url: &str, window: &mut WindowContext, cx: &mut AppContext| {
                clicks.borrow_mut().push(url.to_owned());
                if url == "https://one" {
                    press_and_release(window, cx, target.get());
                }
            };
            if self.markdown {
                // Distinct paragraphs have separate RichText callbacks wrapping
                // one shared Markdown handler.
                div()
                    .size_full()
                    .child(
                        markdown("[first](https://one)\n\n[second](https://two)").on_link(handler),
                    )
                    .into_node()
            } else {
                div()
                    .size_full()
                    .child(
                        rich_text()
                            .size(14.)
                            .span(RichSpan::new("first").link("https://one"))
                            .push_str(" ")
                            .span(RichSpan::new("second").link("https://two"))
                            .on_link(handler),
                    )
                    .into_node()
            }
        }
    }

    for markdown in [false, true] {
        let mut cx = AppContext::new();
        let mut window = WindowContext::new(Size::new(350., 180.), 1.);
        let target = Rc::new(Cell::new(Point::new(0., 0.)));
        let clicks = Rc::new(RefCell::new(Vec::new()));
        let root = AnyView::from_view(cx.new_entity(|_| Links {
            markdown,
            target: target.clone(),
            clicks: clicks.clone(),
        }));
        let scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
        let pos = |label, index: usize| {
            let bounds = run_for(&scene, label).bounds;
            Point::new(bounds.x + 4. + index as f32 * 14. * 0.6, bounds.y + 5.)
        };
        let (first, second) = if markdown {
            (pos("first", 0), pos("second", 0))
        } else {
            (pos("first second", 0), pos("first second", 6))
        };
        target.set(second);
        press_and_release(&mut window, &mut cx, first);
        assert_eq!(clicks.borrow().as_slice(), ["https://one"]);
        press_and_release(&mut window, &mut cx, second);
        assert_eq!(clicks.borrow().as_slice(), ["https://one", "https://two"]);
    }
}

#[test]
fn command_palette_end_to_end_focus_text_input_selection_execute_and_escape_restore() {
    use meneau_core::{InputKey, KeyState};
    use meneau_ui::runtime::{
        CommandPalette, CommandPaletteEntry, CommandPaletteEvent, CommandPaletteHost,
        CommandPaletteModel, FocusId, button,
    };

    struct PaletteApp {
        bg_focus: FocusId,
        host: Entity<CommandPaletteHost>,
    }

    impl View for PaletteApp {
        fn view(&self, ui: &Ui<Self>) -> Node {
            div()
                .size_full()
                .child(button("Background", ui.theme()).track_focus(self.bg_focus))
                .child(CommandPalette::from_host(&self.host).key("cmd-palette"))
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let bg_focus = FocusId::new();
    let model = CommandPaletteModel::new(vec![
        CommandPaletteEntry::new("file.open", "Open File").with_category("File"),
        CommandPaletteEntry::new("file.open_recent", "Open Recent").with_category("File"),
        CommandPaletteEntry::new("view.theme", "Toggle Theme").with_category("View"),
    ]);
    let host = cx.new_entity(|ecx| CommandPaletteHost::new(model, ecx));
    let palette_focus = host.read(&cx).expect("host").focus_id();

    let events = Rc::new(RefCell::new(Vec::<CommandPaletteEvent>::new()));
    let events_sub = Rc::clone(&events);
    let _sub = cx.subscribe(&host, move |ev: &CommandPaletteEvent, _cx| {
        events_sub.borrow_mut().push(ev.clone());
    });

    let app = cx.new_entity(|_| PaletteApp {
        bg_focus,
        host: host.clone(),
    });
    let root = AnyView::from_view(app);
    let mut window = WindowContext::new(Size::new(800.0, 600.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;

    // Start with background button focused.
    let _ = window.render_root(&root, &mut cx, &mut measurer);
    window.focus(bg_focus);
    assert_eq!(window.focused(), Some(bg_focus));

    // Open palette -> modal initial focus must land on the search/body focus node!
    host.update(&mut cx, |h, hcx| h.open(hcx));
    let _ = window.render_root(&root, &mut cx, &mut measurer);
    assert_eq!(window.focused(), Some(palette_focus));

    // Send TextInput ("open") -> filters down to the 2 "Open *" commands.
    window.dispatch_input(InputEvent::Text("open".to_owned()), &mut cx);
    let _ = window.render_root(&root, &mut cx, &mut measurer);
    assert_eq!(host.read(&cx).expect("host").model().query(), "open");
    assert_eq!(host.read(&cx).expect("host").model().len(), 2);

    // Send ArrowDown -> moves selection from "file.open" to "file.open_recent".
    window.dispatch_input(
        InputEvent::Key {
            key: InputKey::ArrowDown,
            state: KeyState::Pressed,
            modifiers: Modifiers::NONE,
            repeat: false,
        },
        &mut cx,
    );
    let _ = window.render_root(&root, &mut cx, &mut measurer);
    assert_eq!(
        host.read(&cx)
            .expect("host")
            .model()
            .confirm()
            .as_ref()
            .map(|id| id.as_str()),
        Some("file.open_recent")
    );

    // Send Enter -> executes command, closes palette, and restores prior focus on next render.
    window.dispatch_input(
        InputEvent::Key {
            key: InputKey::Enter,
            state: KeyState::Pressed,
            modifiers: Modifiers::NONE,
            repeat: false,
        },
        &mut cx,
    );
    assert!(!host.read(&cx).expect("host").is_open());
    assert_eq!(
        events.borrow().as_slice(),
        &[CommandPaletteEvent::Selected("file.open_recent".into())]
    );
    let _ = window.render_root(&root, &mut cx, &mut measurer);
    assert_eq!(window.focused(), Some(bg_focus));

    // Open again -> verify focus on palette -> send Escape -> verify closed and prior focus restored!
    host.update(&mut cx, |h, hcx| h.open(hcx));
    let _ = window.render_root(&root, &mut cx, &mut measurer);
    assert_eq!(window.focused(), Some(palette_focus));

    window.dispatch_input(
        InputEvent::Key {
            key: InputKey::Escape,
            state: KeyState::Pressed,
            modifiers: Modifiers::NONE,
            repeat: false,
        },
        &mut cx,
    );
    assert!(!host.read(&cx).expect("host").is_open());
    assert_eq!(
        events.borrow().last(),
        Some(&CommandPaletteEvent::Dismissed)
    );
    let _ = window.render_root(&root, &mut cx, &mut measurer);
    assert_eq!(window.focused(), Some(bg_focus));
}

#[test]
fn command_palette_same_batch_space_backspace_visual_states_and_long_list_scroll() {
    use meneau_core::{InputBatchId, InputKey, KeyState, SceneCommand};
    use meneau_ui::runtime::{
        CommandPalette, CommandPaletteEntry, CommandPaletteHost, CommandPaletteModel,
    };

    struct LongPaletteApp {
        host: Entity<CommandPaletteHost>,
    }

    impl View for LongPaletteApp {
        fn view(&self, _ui: &Ui<Self>) -> Node {
            div()
                .size_full()
                .child(CommandPalette::from_host(&self.host).key("palette-scroll"))
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let theme = cx.theme();
    let mut entries: Vec<CommandPaletteEntry> = (0..25)
        .map(|i| CommandPaletteEntry::new(format!("task.{i:02}"), format!("Task Command {i:02}")))
        .collect();
    entries.push(CommandPaletteEntry::new("file.open", "Open File").with_category("File"));
    entries.push(
        CommandPaletteEntry::new("workspace.open_recent", "Open Recent").with_category("History"),
    );

    let host = cx.new_entity(|ecx| CommandPaletteHost::new(CommandPaletteModel::new(entries), ecx));
    host.update(&mut cx, |h, hcx| h.open(hcx));

    let app = cx.new_entity(|_| LongPaletteApp { host: host.clone() });
    let root = AnyView::from_view(app);
    let mut window = WindowContext::new(Size::new(800.0, 600.0), 1.0);
    let mut measurer = MonospaceEstimateMeasurer;

    let initial_scene = window.render_root(&root, &mut cx, &mut measurer);
    let assert_row = |scene: &Scene, window: &WindowContext, label: &str| {
        use meneau_core::{AccessibilityRole, Edges};
        let tree = window.accessibility().unwrap();
        let row = tree
            .iter()
            .find(|n| {
                n.role == AccessibilityRole::ListItem
                    && n.selected
                    && n.label.as_deref() == Some(label)
            })
            .unwrap()
            .rect;
        let viewport = tree
            .iter()
            .find(|n| n.role == AccessibilityRole::ScrollView)
            .unwrap()
            .rect;
        assert!(scene.commands().iter().any(|cmd|matches!(cmd,
            SceneCommand::FillRect{rect,color,..} if *rect==row.inset(Edges::all(0.5)) && *color==theme.selected)));
        assert!(scene.commands().iter().any(|cmd| matches!(cmd,
            SceneCommand::StrokeEdgesRect{rect,color,..} if *rect==row && *color==theme.focus)));
        let mut clips = Vec::new();
        for cmd in scene.commands() {
            match cmd {
                SceneCommand::PushClip { rect } | SceneCommand::PushRoundedClip { rect, .. } => {
                    clips.push(*rect)
                }
                SceneCommand::PopClip => {
                    clips.pop();
                }
                SceneCommand::Text { text }
                    if scene.text(*text).unwrap().text.as_ref() == label =>
                {
                    let bounds = scene.text(*text).unwrap().bounds;
                    assert!(bounds.width > 0. && bounds.height > 0.);
                    assert!(clips.contains(&viewport));
                    assert_eq!(row.intersect(bounds), bounds);
                    for clip in clips {
                        assert_eq!(clip.intersect(bounds), bounds);
                    }
                    return;
                }
                _ => {}
            }
        }
        panic!("missing selected text {label}");
    };
    assert_row(&initial_scene, &window, "Task Command 00");

    // Navigate past the visible list height (~9 rows) to index 20 -> scroll follows selection.
    for _ in 0..20 {
        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::ArrowDown,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
    }
    let scrolled_scene = window.render_root(&root, &mut cx, &mut measurer);
    let scroll_y = host
        .read(&cx)
        .expect("host")
        .scroll_model()
        .read(&cx)
        .map(|s| s.offset_y())
        .unwrap_or(0.0);
    assert!(
        scroll_y > 0.0,
        "expected list to scroll down, got {scroll_y}"
    );
    assert_row(&scrolled_scene, &window, "Task Command 20");

    // ArrowUp moves selection back to Task Command 19.
    window.dispatch_input(
        InputEvent::Key {
            key: InputKey::ArrowUp,
            state: KeyState::Pressed,
            modifiers: Modifiers::NONE,
            repeat: false,
        },
        &mut cx,
    );
    assert_eq!(
        host.read(&cx)
            .expect("host")
            .model()
            .confirm()
            .as_ref()
            .map(|id| id.as_str()),
        Some("task.19")
    );

    for _ in 19..26 {
        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::ArrowDown,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
    }
    let bottom = window.render_root(&root, &mut cx, &mut measurer);
    assert_row(&bottom, &window, "Open Recent");
    let scrolling = host.read(&cx).unwrap().scroll_model().read(&cx).unwrap();
    assert_eq!(scrolling.offset_y(), scrolling.max_scroll_y());

    // Same-batch KeyDown(Space) + InputEvent::Text(" ") must enter a space into the query.
    window.dispatch_input(InputEvent::Text("open".to_owned()), &mut cx);
    let batch = InputBatchId(7);
    window.dispatch_input_batch(
        batch,
        InputEvent::Key {
            key: InputKey::Space,
            state: KeyState::Pressed,
            modifiers: Modifiers::NONE,
            repeat: false,
        },
        &mut cx,
    );
    window.dispatch_input_batch(batch, InputEvent::Text(" ".to_owned()), &mut cx);
    window.dispatch_input(InputEvent::Text("file".to_owned()), &mut cx);
    assert_eq!(host.read(&cx).expect("host").model().query(), "open file");
    assert_eq!(host.read(&cx).expect("host").model().len(), 1);
    assert_eq!(
        host.read(&cx)
            .expect("host")
            .model()
            .confirm()
            .as_ref()
            .map(|id| id.as_str()),
        Some("file.open")
    );

    // Backspace deletes characters and restores broader filtering.
    for _ in 0..5 {
        window.dispatch_input(
            InputEvent::Key {
                key: InputKey::Backspace,
                state: KeyState::Pressed,
                modifiers: Modifiers::NONE,
                repeat: false,
            },
            &mut cx,
        );
    }
    assert_eq!(host.read(&cx).expect("host").model().query(), "open");
    assert_eq!(host.read(&cx).expect("host").model().len(), 2);
}
