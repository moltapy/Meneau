//! Headless child-process fixture. The default mounts the same view without
//! binding any transport. Explicit --stdio and --loopback require parent pipes.
use meneau::{
    automation::{AutomationOptions, AutomationServer, AutomationTransport},
    prelude::*,
    testing::TestSession,
};
use std::io::{self, IsTerminal, Write};

struct Fixture {
    count: u64,
    editor: Entity<TextFieldModel>,
    region: Entity<ScrollViewModel>,
}
impl View for Fixture {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let theme = ui.theme();
        div()
            .size_full()
            .flex_col()
            .gap(12.)
            .p(24.)
            .bg(theme.background)
            .child(
                div()
                    .key("increment")
                    .w(180.)
                    .h(40.)
                    .p(10.)
                    .bg(theme.accent)
                    .accessibility(
                        Accessibility::new(AccessibilityRole::Button)
                            .label("Increment")
                            .value(self.count.to_string()),
                    )
                    .on_activate(ui.action(|model, tx| {
                        model.count += 1;
                        tx.notify()
                    }))
                    .child(text(format!("Count {}", self.count))),
            )
            .child(
                text_field(&self.editor)
                    .key("editor")
                    .placeholder("Message")
                    .w_full()
                    .h(40.),
            )
            .child(
                scroll_view(&self.region)
                    .key("list")
                    .w_full()
                    .h(160.)
                    .children((1..=40).map(|i| div().h(24.).child(text(format!("Item {i}"))))),
            )
            .into_node()
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut session = TestSession::new()?;
    let window = session.open_view(|app| {
        app.new_entity(|cx| Fixture {
            count: 0,
            editor: cx.new_entity(|cx| TextFieldModel::new("", cx)),
            region: cx.new_entity(ScrollViewModel::new),
        })
    })?;
    let options = match std::env::args().nth(1).as_deref() {
        None | Some("--unbound") => {
            println!(r#"{{"bound":false}}"#);
            return Ok(());
        }
        Some("--stdio") => AutomationOptions::new(AutomationTransport::Stdio),
        Some("--loopback") => {
            if io::stdout().is_terminal() || io::stdin().is_terminal() {
                return Err("parent pipes required".into());
            }
            AutomationOptions::new(AutomationTransport::Loopback { port: 0 }).on_bound(
                |addr, token| {
                    // The private stdout pipe is a one-time credential handoff.
                    let mut pipe = io::stdout().lock();
                    if writeln!(
                        pipe,
                        "{}",
                        serde_json::json!({"port":addr.port(),"token":token})
                    )
                    .and_then(|_| pipe.flush())
                    .is_err()
                    {
                        std::process::exit(1);
                    }
                },
            )
        }
        _ => return Err("expected --unbound, --stdio or --loopback".into()),
    };
    AutomationServer::bind(options)?.serve(&mut session, window)?;
    Ok(())
}
