use meneau::{desktop::SingleWindow, prelude::*, test::Session};

struct Report;

impl AppProjection for Report {
    type State = u32;
    type Action = ();

    fn view(&self, count: &u32, ui: &mut ViewBuilder<'_, ()>) -> Node {
        let t = ui.theme();
        let title = ui.text("Hello, ").accent("Meneau!").title().build();

        let status = ui.text("Build ").span("passed", t.accent).build();

        let summary = ui
            .text(rich!("Indexed ", bold(count), " files ", muted("in 0.32s")))
            .build();

        let notes = ui
            .markdown("**Release notes**\n\n- New _themes_ for `Gallery`\n- Faster search")
            .build();

        let key = SpanStyle::default().accent().underline();
        let hint = ui
            .text("Press ")
            .styled("Ctrl + K", key)
            .append(" to search")
            .caption()
            .build();

        let panel = ui
            .column([title, status, summary, ui.divider(), notes, hint])
            .card()
            .gap(14)
            .padding(24)
            .width(360)
            .build();
        ui.row([panel])
            .fill_parent()
            .centered()
            .background(t.background)
            .build()
    }

    fn apply(&mut self, _: &mut u32, _: (), _: &mut CommandQueue<()>) {}
}

fn preview() -> Result<meneau::test::Snapshot, String> {
    let mut session = Session::new(WindowKey(1), 440, 380);
    let mut region = Region::new(RegionId(1), None);
    region
        .refresh(&mut session.kernel, &Report, &128)
        .map_err(|e| format!("{e:?}"))?;
    session.snapshot().map_err(|e| format!("{e:?}"))
}

fn main() -> Result<(), String> {
    if std::env::args().nth(1).as_deref() == Some("--preview") {
        let path = std::env::args().nth(2).ok_or("Missing PNG path")?;
        return preview()?.save_png(path).map_err(|e| e.to_string());
    }
    SingleWindow::new("Report", (440, 380), Report, 128).run()
}

#[test]
fn report_keeps_text_accessible() -> Result<(), String> {
    let snapshot = preview()?;
    assert!(
        snapshot.semantics.contains("Indexed 128 files in 0.32s"),
        "{}",
        snapshot.semantics
    );
    Ok(())
}
