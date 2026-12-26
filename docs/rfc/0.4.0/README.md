# Meneau 0.4.0 架构规范总纲（RFC-0400）

- **版本目标**：`0.4.0`（面向 `1.0.0` 的独立架构定型版）
- **状态**：Approved Architecture Direction — Ready for Implementation
- **架构路线**：**Route E — Retained UI Kernel + Explicit Data Projection（保留式 UI 内核 + 显式数据投影）**
- **最低支持 Rust 版本（MSRV）**：**Rust `1.92`**（Edition 2024）
- **开源许可**：`MIT OR Apache-2.0`

---

## 1. 设计使命与彻底独立宣言

> **Meneau 0.4.0 的核心能力，是让一个完全不知道 Meneau 存在的纯 Rust 应用内核，通过明确的数据投影与领域操作协议，获得一个高性能、可观察、可测试的原生桌面界面。**

Meneau `0.3.x` 完成了可验证渲染、受控文档与无头测试的工程闭环，但其上层编程模型依然耦合在 GPUI 的核心假设之中——即将**应用对象所有权（`AppContext`/`Entity<T>`）、UI 挂载生命周期、状态失效通知（`notify()`）与绘制驱动**绑定在同一套中央可变竞技场里，并叠加了 `Entity` + `Signal` 两套并存的状态体系。

`0.4.0` 是一次彻底的范式重构，明确**否决**以下路线作为主线：

- **否决继续沿用 `AppContext` + `Entity<T>` + `notify()`**（与 GPUI 心智同构，夺走应用对自身数据的原生 Rust 所有权）；
- **否决将通用 `Copy Signal<T>` Arena 作为应用状态默认存储**（本质仍是运行时托管句柄，难以表达跨窗文档所有权与多表联动领域事务）；
- **否决全树强类型嵌套泛型 View Diff**（在递归 Dock、异构面板与运行时插件场景下导致编译膨胀与类型擦除泄漏）；
- **否决全局单一封闭 `Msg` 宇宙**（大型多面板与插件化应用退化为手工消息路由器）；
- **否决无约束的通用 `HotChannel<T>`**（会演化出应用状态 + 控件局部状态 + 热通道三套割裂状态与双调度器撕裂）。

---

## 2. 三条不可妥协的架构铁律

### 铁律一：每一份逻辑状态只能有一个权威写入者

- **应用层**拥有文档正文、Undo/Redo 历史、Workspace/Dock 拓扑、业务数据与命令语义；
- **内核层（`meneau-kernel`）**拥有交互瞬态（Hover、Pointer Capture、焦点、IME 组合会话、挂载生命周期）与可重建缓存；
- **渲染层（`meneau-render`）**拥有 GPU 设备、纹理、图集与分代资源。

> **唯一性检验准则**：如果销毁并重新创建全部 `WidgetNode`，用户的文档、业务数据、工作区布局和撤销历史必须仍然 100% 完整。框架严禁通过 `Entity`、全局 `Signal` 或通用 `HotChannel` 重新取得应用数据的隐式所有权。

### 铁律二：所有更新必须服从同一个事务与提交协议

高频路径（动画、滚动、虚拟列表、文档增量、终端 Cell、3D 视口、分割条拖拽、光标闪烁）可以跳过无关的投影、协调、布局或绘制阶段，但**绝对禁止出现第二套状态传播体系、第二套事件调度中心或绕过版本一致性检查的编辑通道**。布局、命中测试、无障碍树与呈现结果必须共享明确的帧与事务版本关系。

### 铁律三：所有核心行为必须可以脱离原生窗口运行和验证

纯领域逻辑零 UI Context 依赖；控件、布局、输入路由、IME 会话与多窗口拓扑全部在真实 `meneau-kernel` 中无头运行。生产宿主、自动化测试与外部 Inspector 共享同一份内核行为定义。

---

## 3. 分册规范索引

本规范拆分为 6 份可直接指导编码的分册文档，连同本总纲构成 `0.4.0` 的完整契约：

| 编号 | 文档 | 核心范围 |
| --- | --- | --- |
| RFC-0400 | [总纲（本文档）](README.md) | 铁律、Crate 拓扑、依赖基线、0.3.1 处置清单与三阶段实施路线 |
| RFC-0401 | [01-kernel-and-reconciler.md](01-kernel-and-reconciler.md) | `meneau-kernel`：七种身份、紧凑持久树、Keyed 协调、增量 `TaffyTree`、统一帧提交、专用快路径、AccessKit 稳定语义桥 |
| RFC-0402 | [02-view-projection-and-actions.md](02-view-projection-and-actions.md) | `meneau-view` & `meneau-widgets`：强类型输入 + 统一 `Node` 输出、两档显式分区投影、动作与 `Command`、应用拥有 `PaneGraph` |
| RFC-0403 | [03-controlled-editor-protocol.md](03-controlled-editor-protocol.md) | `meneau-editor`：独立受控文档协议、六种强类型坐标空间、CRLF 投影、中文 IME 状态机、屏幕阅读器超视口访问 |
| RFC-0404 | [04-compositor-vello-and-gpu-viewport.md](04-compositor-vello-and-gpu-viewport.md) | `meneau-render`：`kurbo`/`peniko`/`color` 词汇、自研 `wgpu` 合成器、`GpuViewport` 离屏纹理协议、`vello_cpu` 与矢量评估 |
| RFC-0405 | [05-multiwindow-and-platform-host.md](05-multiwindow-and-platform-host.md) | `meneau-window`：解除 GPU 强绑定、应用存活与窗口解耦、声明式 `WindowSet` + 有回执 `WindowCommand` + `WindowEvent`、标签拖出事务 |
| RFC-0406 | [06-devtools-testing-and-verification.md](06-devtools-testing-and-verification.md) | `meneau-devtools` & `meneau-test`：结构化 `KernelDiagnostics`、版本化本地 IPC 外部 Inspector、L0–L4 测试金字塔与三原型验收指标 |

---

## 4. 0.4.0 Crate 拓扑与硬依赖边界

彻底拆解 `0.3.1` 中超过 6.4 万行的超级 crate `meneau-ui`，建立清晰的 **6 层 14-crate** 无环工作区（由 `scripts/layer_guard.py` 强制门禁）：

```mermaid
flowchart TD
    L5["L5 · meneau (入口门面 · Application 组装 · 显式 prelude)"]
    L4A["L4 · meneau-view (组件 DSL · 显式分区投影 · PaneGraph)"]
    L4B["L4 · meneau-widgets (标准控件 · 虚拟列表/树/表格)"]
    L4C["L4 · meneau-test (L2/L3 无头内核测试 · HTML 差异报告)"]
    L4D["L4 · meneau-devtools (诊断模型 · IPC 服务端与协议)"]
    L3A["L3 · meneau-kernel (持久节点树 · Keyed 协调 · 增量布局 · 输入/焦点/提交)"]
    L3B["L3 · meneau-editor (受控文档协议 · 六坐标空间 · IME 会话)"]
    L3C["L3 · meneau-window (winit 宿主 · 多窗命令/事件 · 原生菜单/托盘/弹窗/AccessKit)"]
    L2A["L2 · meneau-render (wgpu 合成器 · GpuViewport · vello_cpu)"]
    L2B["L2 · meneau-text (cosmic-text 整形 · 软换行 · swash · VisualLineCache)"]
    L2C["L2 · meneau-theme (语义主题 · WCAG · ColorVision · TOML)"]
    L2D["L2 · meneau-i18n (Locale · 目录 · 复数 · RTL)"]
    L1["L1 · meneau-core (几何/kurbo 词汇 · 身份 ID · ui-events 桥 · Scene · A11y)"]
    L0["L0 · meneau-config (共享默认值 · OS 路径 · TOML 校验)"]

    L5 --> L4A & L4B & L4C & L4D & L3A & L3B & L3C & L2A
    L4B --> L4A & L3A & L3B & L2C & L2D
    L4A --> L3A & L2C & L1
    L4C --> L3A & L3B & L2A & L2B & L4D
    L4D --> L3A & L1
    L3A --> L1 & L2B & L2C
    L3B --> L2B & L1
    L3C --> L1 & L2D
    L2A --> L2B & L1
    L2B --> L1 & L0
    L2C --> L1
    L2D --> L1
```

### 四条不可突破的依赖红线

1. **`meneau-kernel` 禁止依赖 `meneau-view`**：内核不认识任何上层 DSL 或应用泛型状态。
2. **`meneau-kernel` 禁止依赖 `winit`、`wgpu` 或任何平台 FFI**：内核开启 `#![forbid(unsafe_code)]`，必须可全量跑在 Miri 与无头测试下。
3. **`meneau-render` 禁止依赖任何具体 Widget**：渲染器只消费中立的 `Scene`、矢量命令与 `GpuViewport` 纹理。
4. **`meneau-window` 解除对 `meneau-render/gpu` 的强制绑定**：窗口宿主层仅通过 `raw-window-handle` 与可插拔呈现接口协作，由 `meneau` 组装层将 `wgpu` 合成器或 `softbuffer`/CPU 呈现器绑定到窗口。
5. **`meneau-test` 与 `meneau-devtools` 禁止拥有专属 UI 执行逻辑**：所有测试与诊断数据必须由生产 `meneau-kernel` 自身产出。

---

## 5. 锁定依赖基线（MSRV Rust `1.92`）

| 领域 | 选型与版本目标 | 关键约束与说明 |
| --- | --- | --- |
| Rust 工具链 | **MSRV `1.92`**（Edition 2024） | 解锁原生桌面生态（`rfd 0.18`、`muda`、`tray-icon`），暂不为 `parley 0.14` 提前跳到 `1.96` |
| 窗口与事件循环 | `winit 0.30.13`（默认）+ `ui-events 0.3` | 因 `accesskit_winit 0.34.x` 仍锁定 `winit ^0.30.5`，稳定主线保留 `0.30`，用 `ui-events` 隔离事件边界并独立验证 `winit 0.31` 适配 |
| 平台桌面集成 | `accesskit 0.25`、`muda 0.22`、`tray-icon 0.29`、`rfd 0.18`、Linux `ashpd 0.14` | 平台专属能力通过 `meneau-window` 适配层统一封装；保留已实机验证的 Win32 `WM_ERASEBKGND` 无白闪缩放画刷 |
| 布局与持久树 | `taffy 0.17`、`slotmap 1.1` | 直接复用 `taffy::TaffyTree` 持久节点做局部脏标增量计算；`slotmap` 提供世代 `NodeId` |
| 2D 词汇与渲染 | `kurbo 0.13`、`peniko 0.6`、`color 0.3`、`wgpu 31`、`vello_cpu 0.5` | 保留并升级自研 `wgpu` 合成器（支持 `GpuViewport` 离屏纹理）；CPU 渲染逐步切换至 `vello_cpu 0.5`；GPU 矢量是否引入 `vello_gpu` 须由同场景基准决定 |
| 文本排版 | `cosmic-text 0.19`、`swash 0.2.11` | 保持稳定与 `1.92` 兼容；Rope（如 `ropey`）由应用按需选用，不强绑进 `meneau-editor` 公共 API |
| 明确不引入核心运行时 | `reactive_graph`、`floem_reactive`、`salsa`、`masonry`、`xilem`、`anyrender`、`imbl` | 规避隐式 Arena、停更风险、高 MSRV（`1.95`–`1.100`）、MPL 许可证冲突及抽象层不匹配 |

---

## 6. 对 `0.3.1` 现有代码的处置与必修历史缺陷

复用按**契约**而非按 crate 划分，必须同步根治 4 个在 `0.3.1` 实查中确认的底层问题：

| 0.3.1 源码位置 | 现状评估 | 0.4.0 处置方式 |
| --- | --- | --- |
| [layout.rs](../../../crates/meneau-core/src/layout.rs#L214) | 已保留 `TaffyTree`，但每次 `layout(&Element)` 仍递归 `sync_node` 并重建输出树 | **必改**：拆分为持久 `LayoutTree` 增量节点增删改接口，局部样式变化只脏标单个 `taffy::NodeId` |
| [retained.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/element/retained.rs#L224) | 已有 `PaintSlotId` 局部更新，但 Hover/Focus 变更归入 `InteractionChanged` 导致退化重建 | **必改**：提取局部 Paint 补丁机制并剥离 `Entity`；Hover/Focus 仅触发局部状态位与最小脏区 |
| [accessibility.rs](../../../crates/meneau-window/src/accessibility.rs#L188) | 直接用前序 `ElementId` 当 AccessKit `NodeId`，且未处理 `SetTextSelection` | **必改**：切换为稳定非零 `SemanticId`，补齐 `SetTextSelection` 与虚拟化超视口文本查询 |
| [app.rs](../../../crates/meneau-window/src/app.rs#L221) & [host/mod.rs](../../../crates/meneau/src/host/mod.rs#L180) | `WindowApp::close_window` 关完最后窗口强退循环；共享更新依赖最早存活窗口 | **必改**：应用生命周期独立于窗口列表，支持 `AppExitPolicy::ExplicitOnly`、托盘常驻与无窗后台任务 |
| [frame_pipeline.rs](../../../crates/meneau/src/host/frame_pipeline.rs) & [app.rs](../../../crates/meneau-window/src/app.rs#L91) | CPU 基线 / 呈现后 damage 确认、`DeviceGeneration` 跨窗分代恢复非常成熟 | **强烈保留并抽象升级** |
| [gpu/mod.rs](../../../crates/meneau-render/src/gpu/mod.rs#L44) & [encode.rs](../../../crates/meneau-render/src/gpu/encode.rs#L94) | 支持外部目标纹理、图集、透明层、混合、MSAA 与增量 damage | **作为 0.4 合成器基线，扩展 `GpuViewport` 合成指令** |
| [controlled.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/text_area/controlled.rs) & [projection.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/text_area/projection.rs) | 已有 10 万行双投影、版本检查与 CRLF 映射 | **抽离为独立 `meneau-editor`，彻底去除 `Entity` 依赖并强类型化六坐标空间** |
| `crates/meneau-ui/src/runtime/{store,element,view,transaction,executor,widgets}` | 深度绑定 GPUI 对象模型与双轨状态 | **彻底废弃移除**（保留可独立复用的纯几何/路径/图标算法与测试用例思路） |

---

## 7. 分阶段实施路线图与验收门槛

> [!WARNING]
> **阶段 4 开发特批**　三个原型已经跑通。仅对 0.4.0 开发，允许在第 1–11 项全部实测通过且已采集完整双窗样本时，将第 12 项与阶段 4 并行推进。任何其他项目失败或证据缺失均不适用。发布前仍须全部 12 项通过，包括指定 120 Hz 物理机的双窗 P99 各不超过 8.33 ms，并独立完成发布签核。

1. **阶段 0 · 脚手架与门禁**：锁定 `0.3.x` 维护分支，建立 `0.4.0` 14-crate 工作区骨架、升级 `layer_guard.py` 依赖红线、搭建 CI 编译耗时/增量编译/二进制大小监控。
2. **阶段 1 · 最小内核（`meneau-kernel` + `meneau-view` + `meneau-test`）**：落地七种身份、Keyed Reconciler、增量 `TaffyTree`、输入/焦点/捕获路由、统一事务提交管线、结构化 `KernelDiagnostics` 与 L0–L3 无头测试，仅内置最少基础原语（容器、文本、按钮、滚动、视口占位）。
3. **阶段 2 · 三大压测原型同步成立（共享同一套状态、投影与提交体系）**：
   - **Workbench 原型**：Dock 拆分/合并、虚拟树、命令面板、跨窗口标签拖出与失败回滚；
   - **Editor 原型**：10 万行文档双窗口同步投影、CRLF、中文 IME 预编辑与并发取消、Undo/Redo、AccessKit 文本选区；
   - **GPU Studio 原型**：自定义 3D `GpuViewport`、矢量画布、局部逆变换输入与拖拽捕获、多窗口共享设备与设备丢失恢复。
4. **阶段 3 · 量化验收与编译预算门禁**：全部达成 [06-devtools-testing-and-verification.md](06-devtools-testing-and-verification.md) 定义的 12 项行为指标、120Hz（8.33ms）帧预算实测与编译性能基线。
5. **阶段 4 · 常规控件库、外部 Inspector 与 `0.4.0` 正式发布**：基于已验证契约补齐 `meneau-widgets`、落地独立 `meneau-inspector` 客户端、完成跨平台实机验证与 crates.io 发布。
