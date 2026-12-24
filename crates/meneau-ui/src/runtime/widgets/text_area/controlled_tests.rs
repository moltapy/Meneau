//! Controlled-document and reentrancy tests for [`TextArea`].

use super::*;
use crate::runtime::ImeUpdate;
use meneau_core::{ClickCount, Modifiers, Point, PointerButton};
#[test]
fn busy_ctrl_click_handler_skips_only_the_reentrant_press() {
    use crate::runtime::{AnyView, IntoNode, MonospaceEstimateMeasurer, Node, Ui, View, div};
    use meneau_core::{InputEvent, PointerEvent, PointerId, Size};
    struct Editor(RefCell<Option<TextArea>>);
    impl View for Editor {
        fn view(&self, _: &Ui<Self>) -> Node {
            div()
                .size_full()
                .child(self.0.borrow_mut().take().unwrap())
                .into_node()
        }
    }

    let mut app = AppContext::new();
    let mut window = WindowContext::new(Size::new(200., 140.), 1.);
    let model = app.new_entity(|cx| TextAreaModel::new("test", cx));
    let calls = Rc::new(std::cell::Cell::new(0));
    let count = calls.clone();
    let area = text_area(&model)
        .w_full()
        .h_full()
        .on_ctrl_click(move |_, _, _, _| count.set(count.get() + 1));
    let Some(AreaCtrlClickHandler::Legacy(callback)) = area.on_ctrl_click.clone() else {
        panic!("expected legacy ctrl-click callback");
    };
    let root = AnyView::from_view(app.new_entity(|_| Editor(RefCell::new(Some(area)))));
    let _ = window.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer);
    window.dispatch_input(InputEvent::ModifiersChanged(Modifiers::CONTROL), &mut app);
    let mut press = || {
        window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Pressed {
                pointer_id: PointerId::MOUSE,
                position: Point::new(30., 12.),
                button: PointerButton::Left,
                click_count: ClickCount::SINGLE,
                contact: Default::default(),
            }),
            &mut app,
        )
    };
    let busy = callback.borrow_mut();
    press();
    assert_eq!(calls.get(), 0);
    drop(busy);
    press();
    assert_eq!(calls.get(), 1);
}
struct Doc(u64);
impl TextSnapshot for Doc {
    fn document_key(&self) -> DocumentKey {
        DocumentKey(2)
    }
    fn revision(&self) -> u64 {
        self.0
    }
    fn line_count(&self) -> usize {
        10000
    }
    fn read_lines(&self, r: Range<usize>) -> Option<(usize, String)> {
        assert_eq!(r, 5..6);
        Some((40, "\u{4f60}e\u{301}".into()))
    }
}
#[test]
fn preedit_is_not_a_committed_document_change() {
    let mut cx = AppContext::new();
    let model = cx.new_entity(|cx| TextAreaModel::new("", cx));
    let log = Rc::new(RefCell::new(Vec::new()));
    let sink = log.clone();
    let _sub = cx
        .subscribe(&model, move |e: &TextAreaEvent, _| {
            sink.borrow_mut().push(e.clone())
        })
        .unwrap();
    let ni = ImeUpdate::Preedit {
        text: "ni".into(),
        cursor: Some((2, 2)),
    };
    model.update(&mut cx, |m, cx| {
        assert!(m.handle_ime(&ni, false, cx).1.is_none());
        assert_eq!(m.text(), "");
        assert_eq!(m.revision(), 0);
        m.handle_ime(&ImeUpdate::Commit("\u{4f60}".into()), false, cx);
        m.handle_ime(&ni, false, cx);
        m.handle_ime(&ImeUpdate::Disabled, false, cx);
        assert_eq!(m.text(), "\u{4f60}");
        assert_eq!(m.revision(), 1);
    });
    cx.flush_effects();
    assert_eq!(
        log.borrow()
            .iter()
            .filter(|e| matches!(e, TextAreaEvent::Changed(_)))
            .count(),
        1
    );
}
#[test]
fn controlled_range_navigation_and_revision() {
    let mut cx = AppContext::new();
    let projection = |byte| ProjectionSpec {
        view: ViewKey(8),
        lines: 5..6,
        selection: TextSelection::caret(byte),
    };
    let area = ControlledTextArea::new(&Doc(3), projection(46), &mut cx).unwrap();
    assert_eq!(
        area.replace(41..43, "", &mut cx),
        Err(EditRejection::InvalidUtf8Boundary)
    );
    assert_eq!(
        area.replace(40..47, "", &mut cx),
        Err(EditRejection::InvalidRange)
    );
    let log = Rc::new(RefCell::new(Vec::new()));
    let sink = log.clone();
    let _sub = cx
        .subscribe(area.model(), move |e: &TextAreaEvent, _| {
            sink.borrow_mut().push(e.clone())
        })
        .unwrap();
    area.model().update(&mut cx, |m, cx| {
        m.edit.move_left(false);
        m.sync_signals(cx, false);
        assert_eq!(m.selection().focus(), 3);
        m.handle_ime(
            &ImeUpdate::Preedit {
                text: "ni".into(),
                cursor: None,
            },
            false,
            cx,
        );
        m.handle_ime(&ImeUpdate::Commit("\u{4f60}".into()), false, cx);
        assert_eq!(m.revision(), 3);
        assert_eq!(m.text(), "\u{4f60}e\u{301}");
        m.handle_ime(
            &ImeUpdate::Preedit {
                text: "ni".into(),
                cursor: None,
            },
            false,
            cx,
        );
    });
    area.update(&Doc(4), projection(43), &mut cx).unwrap();
    assert!(!area.model().read(&cx).unwrap().is_composing());
    cx.flush_effects();
    assert!(
        log.borrow()
            .iter().any(|ev|matches!(ev,TextAreaEvent::EditRequested(pending)
                if pending.request.expected_revision==3 && pending.request.intent==EditIntent::ReplaceRange {
                range: 43..43,
                text: "\u{4f60}".into()
            }))
    );
    assert!(
        !log.borrow()
            .iter()
            .any(|e| matches!(e, TextAreaEvent::Changed(_)))
    );
}
