# 响应式与事务

跟踪一次点击直到下一帧。按钮显示的是当前计数的字符串快照。修改整数不会改变这个字符串，运行时需要知道何时重新调用视图。

<!-- anchor: counter -->
## 在构建期间绑定操作

使用桌面默认 Feature。`button`、`View` 和 `Application` 都在 `meneau::prelude`。将下面的代码粘贴进[入门项目](getting-started.md)，点击两次。

<!-- example: guide-counter; profile: desktop -->
```rust
use meneau::prelude::*;

struct Counter {
    count: u32,
}

impl View for Counter {
    fn view(&self, ui: &Ui<Self>) -> Node {
        button(format!("Count: {}", self.count), ui.theme())
            .on_activate(ui.action(|model, tx| {
                model.count += 1;
                tx.notify();
            }))
            .into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new()
        .title("Counter")
        .run_view(|_, app| app.new_entity(|_| Counter { count: 0 }))
}
```

应看到 `Count: 2`。`ui.action` 创建作用于本次挂载的弱绑定。激活时才可变借用模型。若需要 `&KeyDownEvent` 等事件，请使用 `ui.action_with`，闭包在模型和事务之间接收事件参数。

<!-- anchor: transaction -->
## 选择合适的 Transaction 操作

| 操作 | 效果 |
| --- | --- |
| `model.count += 1` | 只修改字段，不主动通知 |
| `tx.notify()` | 通知观察者与结构读者，同批次按实体去重 |
| `tx.set(&signal, value)` | 对有效信号写入相等值时返回 `Ok(false)` |
| `tx.request_redraw()` | 请求新帧，不通知模型观察者 |
| `tx.update(&other, f)` | 在同一批次借用另一实体，在 `f` 内通知它的读者 |

> [!WARNING]
> 嵌套更新共享批次。递归借用当前模型会返回 `ActionError::ReentrantUpdate`。先校验再修改字段，发生 panic 时会释放借用，但已写的数据不会回滚。

<!-- anchor: signals -->
## 决定在哪里读取值

两扇窗口共享计数时，用 `Signal`。用 `ui.get` 读取会追踪结构依赖。用 `ui.memo` 追踪[未保存标记](why-meneau.md)这类缓存结果。请显式处理不可用值。唯一输出是颜色时，可以试试[直接绑定](../cookbook/paint-only.md)。

> [!TIP]
> 暂时删除 `tx.notify()`，观察其他原因触发重建前仍显示旧值的标签。恢复后再比较。校验和事件能力请看 [transaction.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/transaction.rs)。
