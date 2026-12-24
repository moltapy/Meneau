# RFC-0405：`meneau-window` 声明式多窗口、有回执命令与平台宿主规范

- **所属文档集**：[Meneau 0.4.0 RFC 总纲](README.md)
- **对应 Crate**：`meneau-window`（Layer 3，全仓唯一允许经审计 `unsafe` + `// SAFETY:` 门禁的 crate）
- **核心目标**：解除窗口宿主对 GPU 渲染器及窗口存活数的刚性耦合，建立**声明式窗口拓扑 + 有回执原生命令 + OS 确认事件**三元多窗口协议，并打通跨窗口标签拖出、异步父窗口弹窗、原生菜单与三平台系统托盘。

---

## 1. 宿主解耦：解除 GPU 强绑定与“最后一窗即退出”限制

修复 `0.3.1` 的两个底层耦合：

1. **呈现后端可插拔**：当前 [meneau-window/Cargo.toml](../../../crates/meneau-window/Cargo.toml#L27) 强制依赖 `meneau-render/gpu` 与 `wgpu`。`0.4.0` 中 `meneau-window` 仅抽象窗口句柄（`raw-window-handle 0.6`）与 `SurfaceHost` 生命周期回调，由 `meneau`（Layer 5）按需装配：
   - 默认 GPU 模式：`wgpu` 共享设备 + 自研合成器；
   - 纯软件桌面模式：`softbuffer 0.4` + `vello_cpu 0.5`（零 `wgpu` 依赖即可弹窗运行）。
2. **应用生命周期独立于窗口列表**：修复 [app.rs](../../../crates/meneau-window/src/app.rs#L221) 中最后一个窗口关闭即强行 `event_loop.exit()` 与 [host/mod.rs](../../../crates/meneau/src/host/mod.rs#L180) 依赖最早存活窗口驱动更新的缺陷。引入应用级 `AppExitPolicy`：
   ```rust
   #[derive(Clone, Copy, Debug, PartialEq, Eq)]
   pub enum AppExitPolicy {
       /// 最后一个窗口销毁后自动退出（传统单/多窗应用默认）
       OnLastWindowClosed,
       /// 仅在应用显式发出 AppCommand::Exit 时退出（托盘常驻、macOS 风格无窗后台、守护任务）
       ExplicitOnly,
   }
   ```
   全局定时器、后台任务完成回流、系统托盘事件与全局菜单事件统一由事件循环顶层驱动，即使当前存活窗口数为 `0` 也能按需唤醒并重新打开新窗口。

---

## 2. 三元多窗口协议：拓扑、命令、事件严格分离

纯声明式无法表达一次性原生动作（抢焦点、开始拖拽、弹文件框），纯命令式容易让窗口状态与应用数据失步。`0.4.0` 强制划分为三层契约：

### 2.1 声明式窗口拓扑（长期事实）

应用在每次窗口级投影中声明期望存在的异构窗口集合，每个窗口绑定唯一稳定逻辑身份 `WindowKey`：

```rust
pub struct WindowDesc {
    pub key: WindowKey,
    pub kind: WindowKind,                        // Normal / Tool / Modal { parent: WindowKey } / Popup
    pub title: String,
    pub initial_geometry: WindowGeometrySpec,    // 仅在首次创建时生效，不覆盖用户后续拖动
    pub min_size: Option<Size>,
    pub max_size: Option<Size>,
    pub resizable: bool,
    pub decorations: WindowDecorations,
    pub background: WindowBackground,            // FollowTheme / Fixed(Color) / Transparent
    pub menu_bar: Option<MenuBarSpec>,           // 对接 muda 原生菜单
    pub root_region: RegionId,                   // 该窗口的根投影区域
}
```

- 新增一个 `WindowKey` → 宿主异步发起原生窗口创建；
- 保留的 `WindowKey` → 仅对变化属性（标题、最小尺寸、背景色、菜单栏）做增量更新；
- 移除一个 `WindowKey` → 宿主执行销毁流程并清理对应的 `WindowTree`、`MountId` 与 Surface。

### 2.2 有回执的一次性原生命令（瞬时动作）

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CommandId(pub u64);

pub enum WindowCommand {
    RequestFocus { id: CommandId, window: WindowKey },
    BeginNativeDrag { id: CommandId, window: WindowKey },
    RequestAttention { id: CommandId, window: WindowKey, critical: bool },
    SetOuterPosition { id: CommandId, window: WindowKey, pos: DesktopPoint },
    SetInnerSize { id: CommandId, window: WindowKey, size: Size },
    Minimize { id: CommandId, window: WindowKey, minimized: bool },
    Maximize { id: CommandId, window: WindowKey, maximized: bool },
    ShowDialog {
        id: DialogId,
        parent: WindowKey,
        mount: MountId,
        request: DialogRequest,
    },
    ResolveClose { ticket: CloseTicket, decision: CloseDecision },
}
```

### 2.3 操作系统确认事件（现实事实）

应用的“期望状态”与 OS 的“确认状态”必须分离（例如应用发出 `RequestFocus`，但 Wayland 或 Windows 焦点抢占策略可能拒绝）：

```rust
pub enum WindowEvent {
    Created { window: WindowKey, physical_size: (u32, u32), scale_factor: f32 },
    CreationFailed { window: WindowKey, error: WindowError },
    FocusChanged { window: WindowKey, focused: bool },
    Resized { window: WindowKey, physical_size: (u32, u32) },
    Moved { window: WindowKey, position: DesktopPoint },
    ScaleFactorChanged { window: WindowKey, scale_factor: f32 },
    CloseRequested { window: WindowKey, ticket: CloseTicket },
    Destroyed { window: WindowKey },
    CommandFinished { id: CommandId, outcome: CommandOutcome },
    DialogCompleted { id: DialogId, mount: MountId, result: DialogResult },
}
```

---

## 3. 复杂多窗口事务规范

### 3.1 拖出标签页成为独立窗口（原子迁移，防丢失）

禁止先从源窗口删除 Tab 再尝试建窗。标准事务状态机如下：

```text
1. 用户将 Tab 拖出源窗口边界 → 应用创建临时 PendingDetach { from_window, from_pane, tab, target_key }
2. 应用在 WindowSet 中加入新 WindowDesc(target_key)（此时源窗口原 Tab 仍处于挂起占位状态，未被删除）
3. 宿主请求 OS 创建新原生窗口：
   - 若收到 WindowEvent::Created(target_key)：
       提交 DockOp::DetachTabToWindow → 源窗口移除 Tab 占位、释放 Pointer Capture
       → 目标窗口绑定 PaneId/EditorViewId 并建立新平台资源（IME/Surface）→ 请求目标窗焦点
   - 若收到 WindowEvent::CreationFailed(target_key, err)：
       回滚 PendingDetach → 源窗口原 Tab 完好保留，向用户报告错误
```

### 3.2 异步父窗口模态与文件对话框

- 每个对话框请求强制绑定 `(parent: WindowKey, mount: MountId, id: DialogId)`；
- 平台实现异步非阻塞挂载到父窗口（Windows `HWND` 线程隔离、`macOS` `NSOpenPanel`/`NSSavePanel`/`NSAlert` 主线程 Sheet/Modal、Linux `ashpd` XDG Desktop Portal）；
- 若在用户响应前父窗口被销毁或 `MountId` 卸载，宿主必须**至多投递一次** `DialogResult::ParentClosed` / `Cancelled`，之后任何迟到系统回调一律丢弃，严禁作用于复用后的新窗口。

---

## 4. `winit`、`ui-events` 与原生桌面能力路线

1. **事件标准化（`ui-events 0.3`）**：`meneau-window` 负责将 `winit` 的指针、滚轮、键盘与 IME 事件翻译为 `ui-events` / `meneau-core` 平台中立输入事件，使上层 `meneau-kernel`、`meneau-editor` 与 `meneau-test` 彻底脱离 `winit` 类型。
2. **`winit 0.30.13` 默认 + `winit 0.31` 并行适配**：
   - 上游 `accesskit_winit 0.34.3` 目前锁定 `winit ^0.30.5`，与 `winit 0.31.0-beta.5` 存在依赖冲突；
   - 因此 `0.4.0` 默认发行保持 `winit 0.30.13`，同时借助 `ui-events` 隔离层在独立 feature/分支并行验证 `winit 0.31`（评估其原生 `WindowType::Dialog`、`with_modal()`、Wayland 父子窗级联销毁与 `Ime::DeleteSurrounding`），待 AccessKit 适配就绪后平滑切换。
3. **MSRV `1.92` 解锁的原生桌面服务**：
   - **原生菜单栏**：接入 `muda 0.22`（macOS 全局 `NSApp` 菜单栏 + Windows/Linux 窗口菜单）；
   - **三平台系统托盘**：评估以 `tray-icon 0.29` 替换仅支持 Windows 的手写托盘，补齐 macOS `NSStatusItem` 与 Linux `ksni`/StatusNotifierItem；
   - **原生弹窗与 Linux Portal**：升级 `rfd 0.18`，Linux 侧辅以 `ashpd 0.14` 统一处理 Portal 文件选择器、系统主题监听与文件定位；
   - **保留已实机验证的平台硬资产**：完整保留 [erase_background.rs](../../../crates/meneau-window/src/erase_background.rs) 的 Win32 `WM_ERASEBKGND` 动态画刷子类化（消除缩窗白闪）、Win32 Snap Layouts 与 `DeviceGeneration` 跨窗 GPU 恢复状态机。
