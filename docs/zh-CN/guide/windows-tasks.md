# 多窗口与作用域异步

即使一个窗口最小化，两个计数器也应保持一致。把唯一的定时器保存在应用中，共享一个信号，让每个窗口创建自己的根模型。这样任一窗口关闭都不会带走另一个窗口的进度。

<!-- anchor: windows -->
## 共享时钟并延迟关闭

使用默认 Feature 运行 [background_updates.rs](../../../crates/meneau/examples/background_updates.rs)。prelude 提供 `WindowSpec`、`Task` 和 `CloseTicket`。`run_multi_view` 为每个窗口调用构建器。只有第一次调用会启动定时器。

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

关闭一个窗口，`CloseDecision::Defer` 会让票据保持待处理。下一次计时回调取空队列，逐个确认票据。如果改成保存对话框，写入失败时还要给用户明确的取消路径。

<!-- anchor: scope -->
## 让任务匹配生命周期

- 共享进度适合 `TaskScope::App`。`TaskScope::Window` 随窗口关闭而结束。`TaskScope::View` 跟随一次特定挂载。
- `tx.spawn_local` 在界面线程轮询本地 Future。避免用密集计算阻塞它。
- `tx.spawn_background` 接收可以跨线程发送的工作闭包。分段之间检查取消令牌，并处理启动失败。这两个方法都继承视图作用域。

> [!WARNING]
> 析构 `Task<T>` 会请求取消。临时句柄可能在首次轮询前就消失。把它保存在模型或有类型的全局对象中，任务失去意义时再释放。

<!-- anchor: delivery -->
## 把结果送回界面线程

将 `app.wake_handle()` 返回的 `AppWakeHandle` 交给工作线程。调用 `post` 时传入作用域、投递策略、可选截止时间和接收 `&mut AppContext` 的回调。对有序操作用 `Delivery::Critical`，遇到 `PostError::Full` 要重试或上报。进度消息可以用 `Delivery::Latest(WakeKey(7))`，让同作用域同键的新消息替换待处理旧消息。

> [!TIP]
> 消息可能在入队后过期。用 `VirtualClock::advance` 配合前台轮询或 [TestSession](../advanced/testing.md) 测试这种情况。投递计数见 [inbox.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/executor/inbox.rs)。
