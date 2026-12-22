# 动态切换语言

无需打开新窗口，就能在英文和简体中文之间切换按钮文案，并保留切换次数。语言设置放在模型中，翻译后的标签在视图中生成。

<!-- anchor: switch -->
## 绑定当前语言

使用桌面默认 Feature。`Catalog`、`Locale` 和 `Localizer` 都在 `meneau::prelude`。消息只登记一次，绑定一个改变语言并通知当前视图的操作。

<!-- example: recipe-language; profile: desktop -->
```rust
use meneau::prelude::*;

struct Language {
    messages: Localizer,
    switches: u32,
}

impl View for Language {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let label = self.messages.get("switch", &[]).unwrap_or_else(|| "Language".into());
        button(format!("{} ({})", label, self.switches), ui.theme())
            .on_activate(ui.action(|model, tx| {
                let current = model.messages.locale().map(Locale::language);
                let next = if current == Some("en") { "zh-CN" } else { "en" };
                model.messages.set_locale(Locale::parse(next).unwrap());
                model.switches += 1;
                tx.notify();
            }))
            .into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    let mut messages = Localizer::new();
    for (tag, label) in [("en", "Switch language"), ("zh-CN", "切换语言")] {
        let mut catalog = Catalog::new(tag);
        catalog.set("switch", label);
        messages.add_catalog(catalog).unwrap();
    }
    messages.set_locale(Locale::parse("en").unwrap());
    messages.set_fallback(Locale::parse("en").unwrap());
    Application::new().run_view(move |_, app| {
        app.new_entity(|_| Language { messages, switches: 0 })
    })
}
```

<!-- anchor: check -->
## 验证标签与回退

1. 运行 `cargo run`。起初显示 `Switch language (0)`，连续点击后依次显示 `切换语言 (1)` 和 `Switch language (2)`。
2. 对中文目录跳过 `catalog.set` 并重新启动。第一次点击后应保留英文文案，计数增加。
3. 恢复消息。用包含中文字形的字体测试，再检查窄窗口中是否出现裁剪。

<!-- anchor: shared -->
## 跨窗口共享偏好

多个根视图可以共享语言信号，在每个解析消息的视图中读取它。偏好变化时使用 `tx.set`，构建时选择匹配目录。参阅[跨窗口共享状态](../guide/windows-tasks.md)与[回退解析](../../../crates/meneau-i18n/src/localizer.rs)。

> [!WARNING]
> 启动时缓存译文会导致切换后文案过期。请保留稳定的键，重新生成派生字符串，并显式处理缺失消息。
