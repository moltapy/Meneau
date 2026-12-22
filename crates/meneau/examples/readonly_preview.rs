//! Responsive three-pane desktop example. Pass --light or --smoke.
use meneau::prelude::*;

#[derive(Default)]
pub struct Preview {
    pub focus: FocusId,
    pub escaped: bool,
}

impl View for Preview {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let t = ui.theme();
        let compact = ui.viewport().width < 900.;
        let panel = |name: &'static str| {
            div()
                .flex_col()
                .p(16.)
                .gap(12.)
                .rounded(8.)
                .clip()
                .bg(t.panel)
                .accessibility(Accessibility::new(AccessibilityRole::Group).label(name))
                .child(text(name.to_uppercase()).size(12.).bold().color(t.muted))
        };
        let mut files = panel("Explorer").w(if compact { 164. } else { 216. });
        for path in ["src", "  main.rs", "  model.rs", "  view.rs", "Cargo.toml"] {
            let selected = path == "  main.rs";
            files = files.child(
                div()
                    .p(6.)
                    .rounded(4.)
                    .bg(if selected { t.selected } else { t.panel })
                    .child(text(path).size(13.).monospace().color(if selected {
                        t.on_selected
                    } else {
                        t.text
                    })),
            );
        }
        let mut editor = panel("Editor")
            .flex_1()
            .min_w(0.)
            .child(text("src/main.rs").size(16.).bold().color(t.text))
            .child(div().w(96.).h(2.).bg(t.accent));
        for (i, line) in [
            "use meneau::prelude::*;",
            "",
            "struct Greeting;",
            "",
            "impl View for Greeting {",
            "    fn view(&self, _: &Ui<Self>) -> Node {",
            "        text(\"Hello, Meneau\").into_node()",
            "    }",
            "}",
        ]
        .iter()
        .enumerate()
        {
            editor = editor.child(
                text(format!("{:2}   {line}", i + 1))
                    .monospace()
                    .size(13.)
                    .color(t.code_text),
            );
        }
        let agent = panel("Agent")
            .child(
                div().rounded(6.).bg(t.selected).p(12.).child(
                    text("Show a read-only greeting view.")
                        .wrap()
                        .color(t.on_selected),
                ),
            )
            .child(
                text("Greeting ready in src/main.rs")
                    .size(13.)
                    .color(t.success),
            );
        let panes = div()
            .flex_row()
            .flex_1()
            .min_h(0.)
            .gap(10.)
            .child(files)
            .child(editor);
        let workspace = if compact {
            div()
                .flex_col()
                .flex_1()
                .min_h(0.)
                .gap(10.)
                .child(panes)
                .child(agent.h(156.))
        } else {
            panes.child(agent.w(280.))
        };
        div()
            .size_full()
            .flex_col()
            .p(14.)
            .gap(10.)
            .bg(t.background)
            .track_focus(self.focus)
            .on_key_down_capture(ui.action_with(|m, e: &KeyDownEvent, tx| {
                if e.key == InputKey::Escape {
                    m.escaped = true;
                    let _ = tx.prevent_default();
                    let _ = tx.stop_propagation();
                    #[cfg(feature = "window")]
                    if let Some(host) = tx.global::<AppHandle>() {
                        host.quit();
                    }
                }
            }))
            .child(
                div()
                    .flex_row()
                    .items_center()
                    .bg(t.panel)
                    .rounded(8.)
                    .p(14.)
                    .gap(12.)
                    .child(div().w(4.).h(24.).bg(t.accent))
                    .child(text("Meneau").size(20.).bold().color(t.text))
                    .child(text("Workspace preview").color(t.muted)),
            )
            .child(workspace)
            .child(
                div()
                    .flex_row()
                    .justify_between()
                    .px(12.)
                    .py(6.)
                    .bg(t.footer)
                    .child(text("Ready").color(t.success))
                    .child(text("Esc to close").color(t.muted)),
            )
            .into_node()
    }
}

#[cfg(feature = "window")]
pub fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::{cell::Cell, rc::Rc, time::Duration};
    let mut light = false;
    let mut smoke = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--light" => light = true,
            "--smoke" => smoke = true,
            _ => return Err(format!("unknown option {arg}").into()),
        }
    }
    let presented = Rc::new(Cell::new(false));
    let mut desktop = Application::new()
        .theme(if light { Theme::light() } else { Theme::dark() })
        .window(
            WindowSpec::new("Meneau workspace")
                .with_size(1120, 720)
                .with_dark_appearance(!light),
        );
    if smoke {
        let observed = presented.clone();
        let close = presented.clone();
        desktop = desktop
            .on_frame_observed(move |frame| {
                if !frame.scene.commands().is_empty() {
                    observed.set(true);
                }
            })
            .on_update(move |app, update| {
                if close.get() {
                    update.handle.quit();
                } else {
                    update.deadline = Some(update.now + Duration::from_millis(32));
                    app.request_redraw();
                }
            });
    }
    desktop.run_view(|window, app| {
        let model = Preview::default();
        window.focus(model.focus);
        app.new_entity(|_| model)
    })?;
    if smoke && !presented.get() {
        return Err("preview closed without presenting a frame".into());
    }
    Ok(())
}
