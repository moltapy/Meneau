//! Run with `cargo run -p meneau --example background_updates`.
//! Minimize both windows and restore either one. The shared count continues
//! to advance. Closing either window waits for the next tick, even if hidden.

use meneau::prelude::*;
use std::time::Duration;

struct Counter {
    ticks: Signal<u64>,
}

impl View for Counter {
    fn view(&self, cx: &Ui<Self>) -> Node {
        let theme = cx.theme();
        let ticks = cx.get(&self.ticks).unwrap_or_default();
        div()
            .w_full()
            .h_full()
            .flex_col()
            .bg(theme.background)
            .p(24.0)
            .gap(12.0)
            .child(text("SHARED TIMER").size(12.0).bold().color(theme.muted))
            .child(text(format!("{ticks} ticks")).size(32.0).color(theme.text))
            .child(text("Minimize both windows and restore either one.").color(theme.text))
            .child(text("Close requests finish on the next tick.").color(theme.muted))
            .into_node()
    }
}

#[derive(Default)]
struct Waiting(Vec<CloseTicket>);

struct SharedTimer {
    _task: Task<()>,
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new()
        .window(
            WindowSpec::new("Counter A")
                .with_size(420, 200)
                .with_position(100, 120),
        )
        .window(
            WindowSpec::new("Counter B")
                .with_size(420, 200)
                .with_position(560, 120),
        )
        .on_close_requested(|req, app| {
            app.update_global::<Waiting, _>(|waiting| waiting.0.push(req.ticket));
            CloseDecision::Defer(req.ticket)
        })
        .run_multi_view(|_, _, app| {
            let ticks = if let Some(existing) = app.global::<Signal<u64>>() {
                existing.clone()
            } else {
                let ticks = app.signal(0u64);
                let counter = ticks.clone();
                app.set_global(Waiting::default());
                app.set_global(ticks.clone());
                let timer = app.interval(TaskScope::App, Duration::from_secs(1), move |app| {
                    counter.update(app, |n| *n += 1);
                    let tickets =
                        app.update_global::<Waiting, _>(|waiting| std::mem::take(&mut waiting.0));
                    if let (Some(handle), Some(tickets)) = (app.global::<AppHandle>(), tickets) {
                        for ticket in tickets {
                            handle.resolve_close(ticket, CloseDecision::Allow);
                        }
                    }
                });
                // Keep the RAII task alive until the last window closes.
                app.set_global(SharedTimer { _task: timer });
                ticks
            };
            app.new_entity(|_| Counter { ticks })
        })
}
