# 资产与 WGSL 热重载

把每次文件变化当作候选版本。校验通过前继续显示最近的有效版本。计数、选区和撤销历史保存在模型中，避免更新主题时替换业务状态。

<!-- anchor: watch -->
## 观察稳定的文件内容

在桌面默认 Feature 上添加 `asset-reload`。把[主题样例](theme-i18n.md)保存为工作目录下的 `theme.toml`。这个同步探针采集两次相同内容，应用候选版本并打印已安装的修订或诊断。

<!-- example: advanced-reload; profile: reload -->
```rust
use meneau::assets::{AssetKind, AssetRegistry, AssetWatcher, ReloadOutcome};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut files = AssetWatcher::new();
    let id = files.watch(AssetKind::Theme, "theme.toml");
    let mut registry = AssetRegistry::new();
    for _ in 0..2 {
        for change in files.poll_now()? {
            match registry.apply(change) {
                ReloadOutcome::Applied { revision, .. } => println!("{revision:?}"),
                ReloadOutcome::Rejected { .. } => eprintln!("{:?}", registry.diagnostic(id)),
                _ => {}
            }
        }
    }
    Ok(())
}
```

<!-- anchor: apply -->
## 逐个发布资源

持续更新时保留 `AssetWatcher::start` 返回的句柄，在界面线程调用 `drain`。收到 `ReloadOutcome::Applied` 后，按 ID 取出资源并更新对应的应用全局值或信号。[桌面示例](../../../crates/meneau/examples/asset_reload.rs)演示了全部四种输入。

```bash
cargo run --locked -p meneau --example asset_reload --features asset-reload
```

- `Theme` 安装前校验对比度。成功后解析组件覆盖。
- `Keymap` 需要用 `register_action` 登记已知操作。显示快捷键提示前先排除前缀冲突。
- `Catalog` 校验语言标签与消息。读取已安装的本地化对象来更新翻译标签。
- `Wgsl` 需要 GPU 后端。模块通过解析后仍可能在创建管线时失败。检查诊断并保留旧着色器。

<!-- anchor: recovery -->
## 设备变化后恢复

将 `on_shader_device` 事件转交 `AssetRegistry::set_device`。暂停时注册表保留源码，但渲染可能失败。恢复时先重建已安装的着色器，保持修订不变，再重试待处理候选。逐个记录返回的诊断。只有新安装成功才推进修订。

> [!WARNING]
> 一次成功交换只覆盖一项注册。不同文件可以处于不同修订。先保存有效内容，再试错误 TOML，修正后确认计数仍在。另见 [registry.rs](../../../crates/meneau/src/assets/registry.rs)。
