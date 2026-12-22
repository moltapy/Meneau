# 主题与多语言

为颜色角色和消息键选择稳定的名字。计数器只需要一个边框和一个标题。主题决定颜色，翻译目录决定文案，两者都无需知道当前计数。

<!-- anchor: tokens -->
## 将主题覆盖限定在组件内

启用默认包含的 `theme-config`。先看[示例主题](../../../crates/meneau/examples/assets/reload-theme.toml)。组件补丁只覆盖指定的令牌。构建视图时按组件的准确名称解析主题。

```toml
mode = "dark"

[components.counter]
border = "#6983b7"
```

<!-- example: advanced-theme; profile: desktop -->
```rust
use meneau::prelude::*;

fn main() {
    let config = ThemeConfig::from_toml(r##"
mode = "dark"
[components.counter]
border = "#6983b7"
"##).unwrap();
    let theme = config.component_theme_checked(SystemColorScheme::Dark, "counter").unwrap();
    assert_eq!(theme.border, Color::rgb(105, 131, 183));

    let mut messages = Localizer::new();
    messages.add_catalog(Catalog::new("en")).unwrap().set("title", "Count");
    messages.set_locale(Locale::parse("zh-CN").unwrap());
    messages.set_fallback(Locale::parse("en").unwrap());
    assert_eq!(messages.get("title", &[]).as_deref(), Some("Count"));
}
```

`ThemeConfig::from_toml` 会校验配置。交互编辑可用 `ThemePatch::apply_checked`，失败时保留上一份调色板。更改基础调色板前先检查诊断中的角色组合和模式。参阅[主题配置](../../../crates/meneau-theme/src/config.rs)。

<!-- anchor: fallback -->
## 处理缺失翻译

关闭默认项后 `Catalog`、`Locale` 与 `Localizer` 仍可用。查找先尝试当前语言及其父级，再尝试配置的回退链。`get_plural` 使用提供消息的目录对应的复数规则。有多个目录时请显式指定语言。消息缺失会返回 `None`，应提供可读的兜底标签。

> [!TIP]
> 在窄窗口中切换语言，检查换行、裁剪与方向。核心元素树可以把 `localizer.direction()` 传给根元素的 `direction` 构建方法。试试[运行时切换配方](../cookbook/language-switching.md)。
