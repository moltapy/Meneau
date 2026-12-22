# 输入、焦点与命令

处理快捷键要做三个决定。焦点在哪里？此处能否使用这条命令？由谁执行？把最后一个决定放进统一的注册表，让菜单和键盘调用同一份行为。

<!-- anchor: focus -->
## 沿焦点路径分发

在模型中分配稳定的 `FocusId::new()`，通过 `div().track_focus(id).key_context("editor")` 关联元素，打开编辑器时用 `window.focus(id)` 设置焦点。捕获从祖先走向目标，冒泡从目标回到祖先。必须先于输入框处理的快捷键可绑定到 `on_key_down_capture`。

打开模态框时可调用 `tx.request_focus(id)`。窗口在下一帧布局完成、焦点作用域更新后检查新目标。已禁用或被模态框屏蔽的目标会立即返回错误。若目标没有挂载，可通过 `window.take_last_action_error()` 读取 `InvalidFocusOwner`。模态框打开期间可以用 `modal(...).restore_focus(id)` 更新关闭后的焦点去向。

`on_activate` 接受鼠标主键、键盘激活和无障碍点击。需要区分其他鼠标键时使用 `on_click`。停止冒泡的方法可在绑定监听器之前或之后调用。`tx.prevent_default()` 可阻止按下鼠标时的焦点转移、尚未执行的键盘默认行为或祖先控件的滚动。文本、IME、文件拖放和已解析的命令没有后续默认行为，调用此方法会返回 `InvalidPhase`。要阻止冒泡，请调用 `tx.stop_propagation()`。

通过 `div().on_accessibility_action(editable, ui.action_with(...))` 绑定自定义无障碍动作。回调接收模型、`&A11yActionKind` 和事务。若支持通过 `SetValue` 替换文本，请开启 `editable`。派发成功即视为已处理。

<!-- anchor: router -->
## 按条件路由 Ctrl+S

这个单元级示例无需默认 Feature。路由类型来自 `meneau::ui`，按键类型来自 prelude。上下文和条件数据分开传入。这里上下文栈为空，由调用者显式激活 `editor` 条件。

<!-- example: guide-router; profile: minimal -->
```rust
use meneau::prelude::*;
use meneau::ui::{Command, CommandId, CommandRegistry, CommandRouter};

fn main() {
    let mut commands = CommandRegistry::new();
    commands.register(Command::new("file.save", "Save", |count: &mut u32| {
        *count += 1;
    })).unwrap();
    let chord = KeyChord::new(InputKey::Character('s'), Modifiers::CONTROL);
    let mut keys = Keymap::new();
    keys.bind_when(chord, WhenExpr::parse("editor && !readonly").unwrap(),
        CommandId::new("file.save"));
    let mut router = CommandRouter::new(commands, keys);
    let mut count = 0;
    for conditions in [KeyConditions::new(["editor", "readonly"]),
                       KeyConditions::new(["editor"])] {
        let _ = router.handle_chord_with_conditions(
            &mut count, &KeyContextStack::new(), &conditions, chord);
    }
    assert_eq!(count, 1);
}
```

第一次按键被忽略。多键序列应把 `tx.now()` 传给 `handle_chord_with_conditions_at`，让超时跟随应用时钟。先检查 `is_handled()`，再用 `tx.prevent_default()` 阻止尚未执行的默认行为。状态改变后通知读者。

> [!WARNING]
> 输入框处于组字阶段时，把回车和方向键留给输入法。使用默认桌面及编辑 Feature 的 [command_palette.rs](../../../crates/meneau/examples/command_palette.rs) 演示了检查和类型化事件绑定。
