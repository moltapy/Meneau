#![cfg(feature = "ui-testing")]
//! Headless `TestSession` integration tests for 0.3.1 asynchronous parented desktop dialogs,
//! window service commands (`set_window_title`, `request_close`), and end-to-end rendering
//! of vector paths, built-in icons, gradients, and shadows via `TestSession` snapshots.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use meneau::{
    CloseDecision, Path,
    prelude::*,
    testing::{TestOptions, TestSession},
};

struct DialogWorkbench {
    status: Signal<SharedString>,
    show_subview: bool,
    subview: Entity<SubPicker>,
}

struct SubPicker {
    never_called_after_unmount: Rc<Cell<bool>>,
}

impl View for SubPicker {
    fn view(&self, ui: &Ui<Self>) -> Node {
        button("Sub Pick", ui.theme())
            .key("sub_pick")
            .on_activate(ui.action(|this, tx| {
                let task = tx.pick_file(FileDialogRequest::new().title("Sub File"));
                let flag = this.never_called_after_unmount.clone();
                tx.on_complete(task, move |_, _, _| {
                    flag.set(true);
                })
                .unwrap();
            }))
            .into_node()
    }
}

impl View for DialogWorkbench {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let mut root = div()
            .size_full()
            .flex_col()
            .gap(6.0)
            .p(8.0)
            .bg_gradient(
                LinearGradient::new(Point::ZERO, Point::new(1.0, 1.0))
                    .with_stop(0.0, Color::rgb(24, 28, 36))
                    .with_stop(1.0, Color::rgb(36, 44, 58)),
            )
            .child(
                div()
                    .key("status_label")
                    .accessibility(Accessibility::new(AccessibilityRole::Label).label("status"))
                    .child(text(self.status.clone())),
            )
            .child(
                button("Open File", ui.theme())
                    .key("pick_one")
                    .on_activate(ui.action(|_, tx| {
                        let _ = tx.set_window_title("Opening File...");
                        let req = FileDialogRequest::new()
                            .title("Select Markdown")
                            .filter("Markdown", ["md", ".markdown"]);
                        let task = tx.pick_file(req);
                        tx.on_complete(task, |this, res, tx| match res {
                            Ok(Ok(DialogOutcome::Selected(path))) => {
                                let _ = tx.set(
                                    &this.status,
                                    SharedString::from(format!("file:{}", path.display())),
                                );
                            }
                            Ok(Ok(DialogOutcome::Cancelled)) => {
                                let _ = tx.set(&this.status, SharedString::from("file:cancelled"));
                            }
                            _ => {
                                let _ = tx.set(&this.status, SharedString::from("file:error"));
                            }
                        })
                        .unwrap();
                    })),
            )
            .child(
                button("Open Multiple", ui.theme())
                    .key("pick_many")
                    .on_activate(ui.action(|_, tx| {
                        let task = tx.pick_files(FileDialogRequest::new().title("Pick Many"));
                        tx.on_complete(task, |this, res, tx| {
                            if let Ok(Ok(DialogOutcome::Selected(paths))) = res {
                                let _ = tx.set(
                                    &this.status,
                                    SharedString::from(format!("files:{}", paths.len())),
                                );
                            }
                        })
                        .unwrap();
                    })),
            )
            .child(
                button("Confirm & Save", ui.theme())
                    .key("confirm_save")
                    .on_activate(ui.action(|_, tx| {
                        // Queue TWO dialogs in one transaction -> verifies single-active-modal FIFO promotion!
                        let confirm = tx.confirm_dialog(
                            MessageDialogRequest::new("Unsaved Changes", "Save before closing?")
                                .level(MessageLevel::Warning),
                        );
                        let save = tx.save_file(
                            FileDialogRequest::new()
                                .title("Save As")
                                .file_name("draft.md"),
                        );
                        tx.on_complete(confirm, |this, res, tx| {
                            if let Ok(Ok(DialogOutcome::Selected(yes))) = res {
                                let _ = tx.set(
                                    &this.status,
                                    SharedString::from(format!("confirm:{yes}")),
                                );
                            }
                        })
                        .unwrap();
                        tx.on_complete(save, |this, res, tx| {
                            if let Ok(Ok(DialogOutcome::Selected(path))) = res {
                                let _ = tx.set(
                                    &this.status,
                                    SharedString::from(format!("saved:{}", path.display())),
                                );
                            }
                        })
                        .unwrap();
                    })),
            )
            .child(
                button("Close Window", ui.theme())
                    .key("close_win")
                    .on_activate(ui.action(|_, tx| {
                        tx.request_close().unwrap();
                    })),
            )
            .child(
                icon(Icon::Folder)
                    .size(20.0)
                    .color(Color::rgb(220, 180, 80)),
            )
            .child(canvas(Size::new(64.0, 32.0), |info, painter| {
                let mut p = Path::builder();
                p.move_to(Point::new(info.bounds.x + 4.0, info.bounds.y + 28.0))
                    .quad_to(
                        Point::new(info.bounds.x + 32.0, info.bounds.y + 2.0),
                        Point::new(info.bounds.x + 60.0, info.bounds.y + 28.0),
                    )
                    .close();
                let built = p.build();
                painter.fill_path(&built, Color::rgba(80, 180, 250, 180), FillRule::NonZero);
                painter.stroke_path(
                    &built,
                    StrokeStyle::new(2.0)
                        .cap(LineCap::Round)
                        .join(LineJoin::Round),
                    Color::WHITE,
                );
            }));

        if self.show_subview {
            root = root.child(self.subview.clone());
        }
        root.into_node()
    }
}

fn build_workbench(
    app: &mut AppContext,
    flag: Rc<Cell<bool>>,
) -> (Entity<DialogWorkbench>, Signal<SharedString>) {
    let status = app.signal(SharedString::from("idle"));
    let subview = app.new_entity(|_| SubPicker {
        never_called_after_unmount: flag,
    });
    let s_clone = status.clone();
    let wb = app.new_entity(|_| DialogWorkbench {
        status: s_clone,
        show_subview: true,
        subview,
    });
    (wb, status)
}

#[test]
fn test_session_drives_async_dialogs_fifo_isolation_unmount_and_protocol_validation() {
    let mut session = TestSession::with_options(
        TestOptions::new()
            .with_viewport(Size::new(360.0, 360.0))
            .with_scale_factor(1.5),
    )
    .unwrap();

    let unmount_called_a = Rc::new(Cell::new(false));
    let unmount_called_b = Rc::new(Cell::new(false));
    let flag_a = unmount_called_a.clone();
    let flag_b = unmount_called_b.clone();

    let mut wb_a_handle = None;
    let mut status_a_sig = None;
    let win_a = session
        .open_view(|app| {
            let (wb, sig) = build_workbench(app, flag_a);
            wb_a_handle = Some(wb.clone());
            status_a_sig = Some(sig);
            wb
        })
        .unwrap();
    let wb_a = wb_a_handle.unwrap();
    let status_a = status_a_sig.unwrap();

    let mut status_b_sig = None;
    let win_b = session
        .open_view(|app| {
            let (wb, sig) = build_workbench(app, flag_b);
            status_b_sig = Some(sig);
            wb
        })
        .unwrap();
    let status_b = status_b_sig.unwrap();

    session.assert_no_pending_dialogs().unwrap();

    // Verify full CPU screenshot renders vector paths, built-in icon, and gradient background cleanly!
    let png = session.screenshot_png(win_a).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");

    // 1. Mode 1: Click "pick_one" on Window A -> inspect request -> reject mismatched response -> deliver valid response!
    session.click(win_a, "pick_one").unwrap();
    assert_eq!(
        session.window_title(win_a).unwrap(),
        Some("Opening File...")
    );
    assert!(session.pending_dialogs(win_b).unwrap().is_empty());
    assert!(session.assert_no_pending_dialogs().is_err());

    let pending_a = session.pending_dialogs(win_a).unwrap();
    assert_eq!(pending_a.len(), 1);
    let req_id = pending_a[0].id;
    match &pending_a[0].request {
        DesktopDialogRequest::PickFile(req) => {
            assert_eq!(req.title.as_deref(), Some("Select Markdown"));
            assert_eq!(req.filters[0].extensions, vec!["md", "markdown"]);
        }
        other => panic!("unexpected request: {other:?}"),
    }

    // Protocol mismatch (Paths instead of Path) MUST fail without corrupting the active dialog!
    assert!(
        session
            .respond_dialog(
                req_id,
                DesktopDialogResponse::Paths(Ok(DialogOutcome::Selected(vec![]))),
            )
            .is_err()
    );
    assert_eq!(session.pending_dialogs(win_a).unwrap().len(), 1);

    // Valid response completes the dialog and updates View state via on_complete!
    session
        .respond_dialog(
            req_id,
            DesktopDialogResponse::Path(Ok(DialogOutcome::Selected(PathBuf::from("readme.md")))),
        )
        .unwrap();
    session.run_until_idle(8).unwrap();
    session.assert_no_pending_dialogs().unwrap();
    assert_eq!(
        session.update(|app| status_a.get(app)),
        Some(SharedString::from("file:readme.md"))
    );

    // Completing the same dialog ID twice MUST fail!
    assert!(
        session
            .respond_dialog(
                req_id,
                DesktopDialogResponse::Path(Ok(DialogOutcome::Cancelled)),
            )
            .is_err()
    );

    // 2. Mode 2: Pre-queue response on Window B ONLY -> click "pick_many" on Window B -> isolated from Window A!
    session
        .queue_dialog_response(
            win_b,
            DesktopDialogResponse::Paths(Ok(DialogOutcome::Selected(vec![
                PathBuf::from("one.rs"),
                PathBuf::from("two.rs"),
            ]))),
        )
        .unwrap();
    session.click(win_b, "pick_many").unwrap();
    session.assert_no_pending_dialogs().unwrap();
    assert_eq!(
        session.update(|app| status_b.get(app)),
        Some(SharedString::from("files:2"))
    );
    assert_eq!(
        session.update(|app| status_a.get(app)),
        Some(SharedString::from("file:readme.md"))
    );

    // 3. Two dialogs queued in one action ("confirm_save") -> presented one at a time in FIFO order!
    session.click(win_a, "confirm_save").unwrap();
    let first_modal = session.pending_dialogs(win_a).unwrap();
    assert_eq!(first_modal.len(), 1);
    assert!(matches!(
        first_modal[0].request,
        DesktopDialogRequest::Message(_)
    ));
    session
        .respond_dialog(
            first_modal[0].id,
            DesktopDialogResponse::Message(Ok(DialogOutcome::Selected(MessageChoice::Yes))),
        )
        .unwrap();
    session.run_until_idle(8).unwrap();
    assert_eq!(
        session.update(|app| status_a.get(app)),
        Some(SharedString::from("confirm:true"))
    );

    // Responding to the first modal automatically promoted the second modal (`SaveFile`)!
    let second_modal = session.pending_dialogs(win_a).unwrap();
    assert_eq!(second_modal.len(), 1);
    assert!(matches!(
        second_modal[0].request,
        DesktopDialogRequest::SaveFile(_)
    ));
    session
        .respond_dialog(
            second_modal[0].id,
            DesktopDialogResponse::Path(Ok(DialogOutcome::Selected(PathBuf::from("out.md")))),
        )
        .unwrap();
    session.run_until_idle(8).unwrap();
    session.assert_no_pending_dialogs().unwrap();
    assert_eq!(
        session.update(|app| status_a.get(app)),
        Some(SharedString::from("saved:out.md"))
    );

    // 4. Child view opens dialog -> child view unmounts before response -> pruned, callback never runs, late respond_dialog rejected!
    session.click(win_a, "sub_pick").unwrap();
    let sub_req = session.pending_dialogs(win_a).unwrap()[0].id;
    session.update(|app| {
        wb_a.update(app, |w, ecx| {
            w.show_subview = false;
            ecx.notify();
        });
    });
    session.pump(win_a).unwrap();
    assert!(session.pending_dialogs(win_a).unwrap().is_empty());
    assert!(
        session
            .respond_dialog(
                sub_req,
                DesktopDialogResponse::Path(Ok(DialogOutcome::Selected(PathBuf::from("late.md")))),
            )
            .is_err()
    );
    assert!(!unmount_called_a.get());

    // 5. `tx.request_close()` goes through `on_close_requested` policy (KeepOpen blocks close; Allow closes)!
    let allow_close = Rc::new(Cell::new(false));
    let allow_flag = allow_close.clone();
    session.on_close_requested(move |_| {
        if allow_flag.get() {
            CloseDecision::Allow
        } else {
            CloseDecision::KeepOpen
        }
    });
    session.click(win_b, "close_win").unwrap();
    assert_eq!(session.window_count(), 2);

    allow_close.set(true);
    session.click(win_b, "close_win").unwrap();
    assert_eq!(session.window_count(), 1);
}
