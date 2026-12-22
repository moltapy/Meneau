//! Two independently paged editors backed by one application-owned CRLF document.
//! Run with --verify-json for a windowless integrity probe, --smoke for a desktop frame.
#[path = "support/capture.rs"]
mod capture;
use meneau::{prelude::*, runtime::MonospaceEstimateMeasurer, window::WindowView};
use std::{cell::Cell, fmt::Write, ops::Range, rc::Rc, time::Duration};

const ROWS: usize = if cfg!(miri) { 128 } else { 100_000 };
const PAGE: usize = 256;
const VIEWS: [ViewKey; 2] = [ViewKey(1), ViewKey(2)];

struct Patch {
    range: Range<usize>,
    insert: String,
}

struct Document {
    text: String,
    starts: Vec<usize>,
    reads: Cell<usize>,
    revision: u64,
    undo: Vec<Patch>,
    redo: Vec<Patch>,
}
impl TextSnapshot for Document {
    fn document_key(&self) -> DocumentKey {
        DocumentKey(42)
    }
    fn revision(&self) -> u64 {
        self.revision
    }
    fn line_count(&self) -> usize {
        self.starts.len()
    }
    fn read_lines(&self, r: Range<usize>) -> Option<(usize, String)> {
        if r.is_empty() || r.end > self.line_count() {
            return None;
        }
        let start = *self.starts.get(r.start)?;
        let end = self
            .starts
            .get(r.end)
            .map_or(self.text.len(), |next| next - 2);
        let text = self.text.get(start..end)?.to_owned();
        self.reads.set(self.reads.get() + r.len());
        Some((start, text))
    }
}
impl Document {
    fn new() -> Self {
        let mut text = String::with_capacity(ROWS * 32);
        let mut starts = Vec::with_capacity(ROWS);
        for line in 1..=ROWS {
            if line > 1 {
                text.push_str("\r\n")
            }
            starts.push(text.len());
            let _ = write!(text, "line {line:06}   中文输入");
        }
        Self {
            text,
            starts,
            reads: Cell::new(0),
            revision: 1,
            undo: vec![],
            redo: vec![],
        }
    }

    fn row(&self, byte: usize) -> usize {
        self.starts
            .partition_point(|&s| s <= byte)
            .saturating_sub(1)
    }

    // Retain only changed bytes for history. Shift existing line offsets after
    // the replacement and scan new text only for inserted newline boundaries.
    fn replace(&mut self, patch: Patch) -> Patch {
        let Patch { range, insert } = patch;
        let removed = self.text[range.clone()].to_owned();
        let first = self.row(range.start) + 1;
        let last = self.row(range.end) + 1;
        for offset in &mut self.starts[last..] {
            *offset = *offset - range.len() + insert.len()
        }
        self.starts.splice(
            first..last,
            insert.match_indices('\n').map(|(i, _)| range.start + i + 1),
        );
        self.text.replace_range(range.clone(), &insert);
        self.revision += 1;
        Patch {
            range: range.start..range.start + insert.len(),
            insert: removed,
        }
    }

    fn apply(
        &mut self,
        origin: ViewKey,
        request: &EditRequest,
    ) -> Result<Range<usize>, EditRejection> {
        request.validate(self.document_key(), origin, self.revision, &self.text)?;
        let patch = match &request.intent {
            EditIntent::ReplaceRange { range, text } => {
                let insert = text
                    .as_str()
                    .replace("\r\n", "\n")
                    .replace('\r', "\n")
                    .replace('\n', "\r\n");
                if insert
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n'))
                {
                    return Err(EditRejection::Conflict);
                }
                self.redo.clear();
                Patch {
                    range: range.clone(),
                    insert,
                }
            }
            EditIntent::Undo => self.undo.pop().ok_or(EditRejection::HistoryUnavailable)?,
            EditIntent::Redo => self.redo.pop().ok_or(EditRejection::HistoryUnavailable)?,
            _ => return Err(EditRejection::Conflict),
        };
        let old = patch.range.clone();
        let inverse = self.replace(patch);
        if matches!(request.intent, EditIntent::Undo) {
            self.redo.push(inverse)
        } else {
            self.undo.push(inverse)
        }
        Ok(old)
    }
}

#[derive(Clone, Copy)]
enum Command {
    Page(usize, bool),
    Format,
}

struct Editor {
    doc: Document,
    areas: [ControlledTextArea; 2],
    selections: [TextSelection; 2],
    subscriptions: Vec<Subscription>,
    job: Option<Task<()>>,
    status: String,
}

impl EventEmitter<Command> for Editor {}
impl Editor {
    fn mount(app: &mut AppContext) -> Entity<Self> {
        let doc = Document::new();
        let right = doc.starts[ROWS / 2];
        let selections = [TextSelection::caret(0), TextSelection::caret(right)];
        let areas = std::array::from_fn(|i| {
            ControlledTextArea::new(&doc, Self::spec(&doc, i, selections[i]), app)
                .expect("valid initial page")
        });
        let root = app.new_entity(|_| Self {
            doc,
            areas,
            selections,
            subscriptions: vec![],
            job: None,
            status: "Ready".into(),
        });
        root.update(app, |editor, cx| {
            for (i, area) in editor.areas.iter().enumerate() {
                let sub = cx
                    .subscribe(
                        area.model(),
                        move |this, _, event: &TextAreaEvent, cx| match event {
                            TextAreaEvent::SelectionChanged(selection) => {
                                this.selections[i] = *selection
                            }
                            TextAreaEvent::EditRequested(edit) => {
                                this.commit(i, &edit.request, Some(edit.ticket), cx)
                            }
                            _ => {}
                        },
                    )
                    .expect("live model");
                editor.subscriptions.push(sub);
            }
            let sub = cx
                .subscribe(&root, |this, _, command: &Command, cx| match *command {
                    Command::Page(i, forward) => {
                        let row = this.doc.row(this.selections[i].focus());
                        let next = if forward {
                            (row + PAGE).min(this.doc.line_count() - 1)
                        } else {
                            row.saturating_sub(PAGE)
                        };
                        this.selections[i] = TextSelection::caret(this.doc.starts[next]);
                        this.publish(i, cx.app());
                        this.areas[i]
                            .model()
                            .update(cx.app(), |m, cx| m.scroll_to_top(cx));
                        cx.notify();
                    }
                    Command::Format => this.format(cx),
                })
                .expect("live editor");
            editor.subscriptions.push(sub);
        });
        root
    }
    fn spec(doc: &Document, i: usize, selection: TextSelection) -> ProjectionSpec {
        let start = doc.row(selection.start()) / PAGE * PAGE;
        let end = (start + PAGE)
            .max(doc.row(selection.end()) + 1)
            .min(doc.line_count());
        ProjectionSpec {
            view: VIEWS[i],
            lines: start..end,
            selection,
        }
    }
    fn publish(&mut self, i: usize, app: &mut AppContext) {
        let spec = Self::spec(&self.doc, i, self.selections[i]);
        if let Err(e) = self.areas[i].update(&self.doc, spec, app) {
            self.status = e.to_string();
        }
    }
    fn commit(
        &mut self,
        i: usize,
        request: &EditRequest,
        ticket: Option<EditTicket>,
        cx: &mut EntityContext<'_, Self>,
    ) {
        let before = self.doc.text.len();
        let applied = self.doc.apply(VIEWS[i], request);
        match applied {
            Ok(range) => {
                let end = range.end + self.doc.text.len() - before;
                let shift = |byte| {
                    if byte <= range.start {
                        byte
                    } else if byte <= range.end {
                        end
                    } else {
                        byte - range.end + end
                    }
                };
                let other = self.selections[1 - i];
                self.selections[1 - i] =
                    TextSelection::new(shift(other.anchor()), shift(other.focus()));
                self.selections[i] = request.resolve_selection_in_document(
                    range.start,
                    &self.doc.text[range.start..end],
                    &self.doc.text,
                );
                self.status = format!("Revision {}", self.doc.revision);
                let spec = Self::spec(&self.doc, i, self.selections[i]);
                let result = if let Some(ticket) = ticket {
                    self.areas[i].resolve_and_update(ticket, &self.doc, spec, cx.app())
                } else {
                    self.areas[i].update(&self.doc, spec, cx.app())
                };
                if let Err(error) = result {
                    self.status = error.to_string();
                }
                self.publish(1 - i, cx.app());
            }
            Err(reason) => {
                self.status = reason.to_string();
                if let Some(ticket) = ticket
                    && let Err(error) = self.areas[i].resolve(
                        ticket,
                        EditOutcome::Rejected {
                            current_revision: Some(self.doc.revision),
                            reason,
                        },
                        cx.app(),
                    )
                {
                    self.status = error.to_string();
                }
            }
        }
        cx.notify();
    }

    // Only the first line crosses threads. A concurrent edit makes the
    // formatter's proposal stale even if it came from the same view.
    fn format(&mut self, cx: &mut EntityContext<'_, Self>) {
        let Some((_, line)) = self.doc.read_lines(0..1) else {
            return;
        };
        let Some(owner) = cx.weak_entity() else {
            return;
        };
        let revision = self.doc.revision;
        let document = self.doc.document_key();
        let wake = cx.app().wake_handle();
        let worker = cx.app().spawn_background(TaskScope::App, move |_| {
            EditRequest::new(
                document,
                VIEWS[0],
                revision,
                EditIntent::ReplaceRange {
                    range: 0..line.len(),
                    text: line.to_uppercase().into(),
                },
            )
        });
        match worker {
            Err(e) => self.status = e.to_string(),
            Ok(worker) => {
                self.job = Some(cx.app().spawn_local(TaskScope::App, async move {
                    let result = worker.await;
                    if let Err(e) =
                        wake.post(TaskScope::App, Delivery::Critical, None, move |app| {
                            if let Some(root) = owner.upgrade(app) {
                                root.update(app, |editor, cx| match result {
                                    Ok(request) => editor.commit(0, &request, None, cx),
                                    Err(e) => {
                                        editor.status = e.to_string();
                                        cx.notify();
                                    }
                                });
                            }
                        })
                    {
                        eprintln!("formatter delivery failed: {e}")
                    }
                }));
            }
        }
        cx.notify();
    }
}
impl View for Editor {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let theme = ui.theme();
        let button = |label: &str, command: Command| {
            div()
                .p(8.)
                .rounded(5.)
                .bg(theme.selected)
                .child(text(label.to_owned()).color(theme.on_selected))
                .on_activate(ui.action(move |_, tx| tx.emit(command)))
        };
        let pane = |i: usize| {
            let spec = Self::spec(&self.doc, i, self.selections[i]);
            div()
                .flex_col()
                .gap(8.)
                .flex_1()
                .min_w(0.)
                .child(
                    div()
                        .flex_row()
                        .items_center()
                        .gap(8.)
                        .child(button("Previous", Command::Page(i, false)))
                        .child(button("Next", Command::Page(i, true)))
                        .child(
                            text(format!("Rows {}–{}", spec.lines.start + 1, spec.lines.end))
                                .color(theme.muted),
                        ),
                )
                .child(
                    self.areas[i]
                        .element()
                        .key(format!("editor-{i}"))
                        .w_full()
                        .flex_1()
                        .line_numbers(true),
                )
        };
        div()
            .size_full()
            .flex_col()
            .p(16.)
            .gap(12.)
            .bg(theme.background)
            .child(
                div()
                    .flex_row()
                    .items_center()
                    .gap(12.)
                    .child(button("Format first line", Command::Format))
                    .child(
                        text(format!(
                            "{} rows   ·   CRLF   ·   {} projected reads   ·   {}",
                            self.doc.line_count(),
                            self.doc.reads.get(),
                            self.status
                        ))
                        .color(theme.text),
                    ),
            )
            .child(
                div()
                    .flex_row()
                    .flex_1()
                    .min_h(0.)
                    .gap(16.)
                    .child(pane(0))
                    .child(pane(1)),
            )
            .into_node()
    }
}

fn verify(capture: Option<&std::path::Path>) -> Result<(), Box<dyn std::error::Error>> {
    let mut cx = AppContext::new();
    let root = Editor::mount(&mut cx);
    let editor = root.read(&cx).ok_or("editor closed")?;
    let initial = editor.doc.reads.get();
    assert!(initial <= 1024);
    assert_eq!(editor.doc.line_count(), ROWS);
    let [left, right] = editor.areas.clone();
    let stale = EditRequest::new(
        editor.doc.document_key(),
        VIEWS[0],
        editor.doc.revision(),
        EditIntent::Undo,
    );
    let mut w = WindowContext::new(Size::new(1080., 640.), 1.);
    w.focus(left.model().read(&cx).ok_or("left closed")?.focus_id());
    let view = AnyView::from_view(root.clone());
    let render = |cx: &mut AppContext, w: &mut WindowContext| {
        let scene = w.render_root(&view, cx, &mut MonospaceEstimateMeasurer);
        assert!(!scene.commands().is_empty());
    };
    render(&mut cx, &mut w);
    right.model().update(&mut cx, |m, cx| m.scroll_to(400., cx));
    render(&mut cx, &mut w);
    assert_eq!(left.model().read(&cx).ok_or("left closed")?.scroll_y(), 0.);
    assert!(right.model().read(&cx).ok_or("right closed")?.scroll_y() > 0.);
    w.dispatch_ime(
        ImeUpdate::Preedit {
            text: "ni".into(),
            cursor: Some((2, 2)),
        },
        &mut cx,
    );
    assert_eq!(root.read(&cx).ok_or("closed")?.doc.revision, 1);
    w.dispatch_ime(ImeUpdate::Commit("你".into()), &mut cx);
    cx.flush_effects();
    assert!(
        root.read(&cx)
            .ok_or("closed")?
            .doc
            .text
            .starts_with("你line")
    );
    left.request(EditIntent::Undo, &mut cx)?;
    cx.flush_effects();
    assert!(root.read(&cx).ok_or("closed")?.doc.text.starts_with("line"));
    left.request(EditIntent::Redo, &mut cx)?;
    cx.flush_effects();
    assert!(
        root.read(&cx)
            .ok_or("closed")?
            .doc
            .text
            .starts_with("你line")
    );
    root.update(&mut cx, |m, cx| {
        assert_eq!(
            m.doc.apply(VIEWS[0], &stale),
            Err(EditRejection::StaleRevision)
        );
        m.format(cx);
    });
    let start = cx.now();
    while root.read(&cx).ok_or("closed")?.doc.revision == 4 {
        if cx.now().duration_since(start) > Duration::from_secs(5) {
            return Err("formatter timeout".into());
        }
        cx.update_foreground(cx.now());
        cx.flush_effects();
        std::thread::yield_now();
    }
    let doc = &root.read(&cx).ok_or("closed")?.doc;
    assert!(doc.text.starts_with("你LINE"));
    assert_eq!(doc.text.matches("\r\n").count(), ROWS - 1);
    assert_eq!(doc.revision, 5);
    assert_eq!(right.model().read(&cx).ok_or("right closed")?.revision(), 5);
    let metadata = format!(
        r#"{{"lines":{ROWS},"views":2,"initial_lines_read":{initial},"lines_read":{},"revision":{},"ime":true,"crlf":true,"undo_redo":true,"stale_rejected":true,"formatted":true}}"#,
        doc.reads.get(),
        doc.revision
    );
    if let Some(dir) = capture {
        let y = |area: &ControlledTextArea| area.model().read(&cx).map(|m| m.scroll_y());
        assert_eq!(y(&left), Some(0.));
        assert!(y(&right).is_some_and(|offset| offset > 0.));
        let mut host = WindowHost::new(cx, w, view, false);
        let mut fonts = CosmicTextEngine::new();
        host.prepare(&mut fonts)?;
        capture::save(
            &mut host,
            &mut fonts,
            (1080, 640),
            dir,
            "controlled-document",
            &metadata,
        )?;
    }
    println!("{metadata}");
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let smoke = match args.as_slice() {
        [flag] if flag == "--verify-json" => return verify(None),
        [flag] if flag == "--smoke" => true,
        [flag, dir] if flag == "--capture" => return verify(Some(dir.as_ref())),
        [] => false,
        _ => return Err("expected --smoke, --verify-json or --capture DIR".into()),
    };
    let shown = Rc::new(Cell::new(false));
    let mut app = Application::new()
        .title("Meneau • Controlled document")
        .size(1120, 720);
    if smoke {
        let frame = shown.clone();
        let close = shown.clone();
        app = app
            .on_frame_observed(move |f| frame.set(!f.scene.commands().is_empty()))
            .on_update(move |app, u| {
                if close.get() {
                    u.handle.quit()
                } else {
                    u.deadline = Some(u.now + Duration::from_millis(32));
                    app.request_redraw();
                }
            });
    }
    app.run_view(|w, cx| {
        let root = Editor::mount(cx);
        if let Some(model) = root.read(cx).and_then(|m| m.areas[0].model().read(cx)) {
            w.focus(model.focus_id());
        }
        root
    })?;
    if smoke && !shown.get() {
        return Err("no frame presented".into());
    }
    Ok(())
}
