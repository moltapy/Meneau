# Windows and Tasks

Two counters should agree even when one window is minimized. Store one timer with the application, share the signal and let each window create its own root. Each window can then go away without owning the other’s progress.

<!-- anchor: windows -->
## Share a clock and defer closure

Run [background_updates.rs](../../../crates/meneau/examples/background_updates.rs) with default features. The prelude includes `WindowSpec`, `Task` and `CloseTicket`. `run_multi_view` invokes the builder per window. Only the first builder starts the interval.

<!-- example: guide-windows; profile: desktop -->
```rust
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
```

Close one window. `CloseDecision::Defer` keeps its ticket pending. On the next tick the handler drains the queue and resolves each ticket once. For a save dialog, also provide an explicit cancellation path when writing fails.

<!-- anchor: scope -->
## Match work to a lifetime

- `TaskScope::App` suits shared progress. `TaskScope::Window` ends when its window closes. `TaskScope::View` follows a particular mount.
- `tx.spawn_local` polls a local future on the UI thread. Avoid blocking it with CPU work.
- `tx.spawn_background` accepts a sendable worker. Check the cancellation token between chunks and handle a failure to start. Both helpers inherit the view scope.

> [!WARNING]
> Dropping `Task<T>` requests cancellation. A temporary handle may disappear before the first poll. Keep it in a model or a typed global, and release it when the work becomes irrelevant.

<!-- anchor: delivery -->
## Post results back to the UI

Send an `AppWakeHandle` from `app.wake_handle()` to a worker. Call `post` with a scope, delivery policy, optional deadline and a callback taking `&mut AppContext`. Choose `Delivery::Critical` for FIFO operations and retry or report `PostError::Full`. Choose `Delivery::Latest(WakeKey(7))` for progress where a newer pending update can replace an older one in that scope.

> [!TIP]
> Acceptance can precede expiration. Test that case with `VirtualClock::advance` and a foreground pump or use [TestSession](../advanced/testing.md). See [inbox.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/executor/inbox.rs) for delivery accounting.
