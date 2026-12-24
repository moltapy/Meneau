# RFC-0406：`meneau-devtools` 外部 Inspector、`meneau-test` 五层测试与验收指标

- **所属文档集**：[Meneau 0.4.0 RFC 总纲](README.md)
- **对应 Crate**：`meneau-devtools`（Layer 4）、`meneau-test`（Layer 4）
- **核心目标**：以结构化诊断数据流 + 独立外部 Inspector 进程取代 GPUI 式的“主窗口内 F12 覆层”，以同内核五层测试金字塔和三原型量化验收确保 `0.4.0` 架构真实成立而非纸面成立。

---

## 1. 统一结构化诊断模型（`KernelDiagnostics`）

实施顺序遵循 **先数据模型，后外部工具**：所有诊断信息由生产 `meneau-kernel` 在同一提交管线内产生，禁止测试或 Inspector 自己维护一套影子树。

```rust
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FrameTraceRecord {
    pub frame_id: u64,
    pub window: WindowKey,
    pub transaction_ids: Vec<u64>,
    pub work_scope: FrameWorkScope,
    /// 逐区域记录本帧是跳过还是重投影及其触发因果
    pub regions: Vec<RegionTrace>,
    /// 本帧实际重排/重绘的节点数量与受影响节点 ID 样本
    pub nodes_reconciled: u32,
    pub nodes_laid_out: u32,
    pub paint_slots_patched: u32,
    pub full_damage_reason: Option<FullDamageReason>,
    /// 交互归属快照
    pub focused_node: Option<SemanticId>,
    pub pointer_capture: Option<SemanticId>,
    pub active_ime_mount: Option<MountId>,
    /// 各阶段微秒耗时（含每个 GpuViewport 插件的 GPU 编码耗时）
    pub timings_us: FrameTimingsUs,
    /// 本帧因版本过期或 MountId 卸载被拒绝的异步/编辑结果
    pub rejected_async_events: Vec<RejectedEventTrace>,
}
```

### 诊断模型必须能直接回答的八个核心问题

1. 为什么这个区域在本帧重新投影了？（`RegionTrace::Reprojected { old_version, new_version, trigger_tx }`）
2. 哪个操作使这批节点进入布局或重绘？
3. 哪些节点发生了 Taffy 布局，哪些节点命中了布局/绘制缓存？
4. 为什么出现全帧 `Damage`？
5. 当前键盘焦点、Pointer Capture 与 IME 组合会话归属于哪个 `SemanticId` / `MountId`？
6. 哪个 `GpuViewport` 插件占用了本帧多少 CPU/GPU 时间？
7. 哪个异步任务、对话框回调或 `EditRequest` 因为版本过期或卸载被拒绝？
8. 当前所有活跃窗口与持久 `WidgetNode` 的树形拓扑、Taffy 约束与计算盒模型是什么？

---

## 2. 独立外部 Inspector 与版本化 IPC 协议（`meneau-devtools/v1`）

主窗口内的轻量 F12 面板仅可作为开发期可选便利入口，**不再承担独占调试能力**。标准调试架构为：

```text
生产应用 (meneau-kernel)
   └─ KernelDiagnostics
        ├─ In-process Observer (日志 / 性能埋点)
        ├─ Trace Recorder (环形缓冲 / Chrome Trace 导出)
        ├─ Headless Test Assertions (meneau-test 直接断言)
        └─ Local IPC Server (meneau-devtools/v1: UDS / Windows Named Pipe)
                └─ 独立 meneau-inspector 桌面进程 (零污染被测窗口渲染与截图)
```

### 安全与稳定性硬约束

1. **默认关闭、显式本地开启**：生产构建不监听任何 IPC 端点；启用需显式配置本地 Named Pipe / Unix Domain Socket，禁止暴露公网端口；
2. **默认只读与脱敏**：默认仅支持只读观察、节点拾取高亮与帧时间轴回看；文本内容与剪贴板字段支持按策略自动脱敏（防泄露用户文档隐私）；
3. **非阻塞有界背压**：诊断通道采用固定容量环形缓冲区；当外部 Inspector 慢消费、崩溃或断开连接时，主应用直接丢弃旧诊断帧，**绝不阻塞 UI 线程或影响帧率**。

---

## 3. 五层同内核测试金字塔（`meneau-test`）

测试体系延续 `0.3.1` 中 [session.rs](../../../crates/meneau/src/testing/session.rs) 与 [report.rs](../../../crates/meneau/src/testing/report.rs) 共享生产帧管线与单文件 HTML 差异报告的优势，彻底消除测试对 `AppContext`/`Entity` 的依赖——**生产与测试运行同一个 `meneau-kernel`，只替换时钟、输入与副作用执行器**：

| 层级 | 测试对象 | 运行环境与依赖 | 典型断言 |
| --- | --- | --- | --- |
| **L0 · 领域单测** | `DocumentStore`、`PaneGraph`、命令、Undo/Redo、退出策略 | 纯 `cargo test`，零 UI 依赖 | 文档编辑、CRLF、Dock 拆分/合并、版本冲突 |
| **L1 · 投影与协调** | `meneau-view` 组件输出、分区版本短路、Keyed Diff | 无窗口、无 GPU、微秒级 | 无关区域 `Skipped`、重排保留 `NodeId`/`SemanticId` |
| **L2 · 真实内核行为** | `meneau-kernel` 事件分发、焦点/Capture、IME 会话、AccessKit 增量树、多窗口拓扑与对话框回执 | 无头内核 + `VirtualClock` + `ui-events` 注入 + 对话框桩 | Hover 零重投影、标签拖出失败回滚、迟到回调拦截、`SetTextSelection` |
| **L3 · 确定性视觉与语义回归** | `Scene` → `vello_cpu 0.5` 像素快照 + `A11yTree` 语义快照 | 固定内置字体、纯软件确定性渲染，失败自动吐单文件 HTML 像素+语义差异报告 | 布局/圆角/阴影/矢量/文字像素匹配与语义零回归 |
| **L4 · 实机平台集成** | `GpuViewport` 真实 `wgpu` 渲染、多窗口共享设备与设备丢失恢复、Windows/macOS 实机中文 IME、原生模态与 `muda`/`tray-icon` | 物理 GPU 桌面实机与三平台 CI | DX12/Metal 读回、120Hz/60Hz 帧率门禁、真机中文输入法与屏幕阅读器 |

---

## 4. 第二阶段三大压测原型范围（先于常规控件迁移）

在投入大规模常规控件迁移之前，必须用**同一套 `meneau-kernel` + `meneau-view` + 统一提交管线**同时建成以下三个端到端原型（严禁为单个原型另开独立运行时）：

1. **Workbench 原型**：
   - 应用拥有可序列化 `PaneGraph`（嵌套 Split + Tabs）；
   - 10,000+ 节点的虚拟文件树 + 命令面板；
   - 将标签页拖出成为独立原生窗口，覆盖建窗成功迁移与建窗失败回滚；
   - 托盘常驻模式下关闭全部窗口后后台持续运行并重新拉起主窗。
2. **Editor 原型**：
   - 基于 `meneau-editor` 挂载 100,000 行文档与 4 MiB 单行极端文档；
   - 两扇独立窗口同步打开同一文档（独立选区、滚动位置与软换行）；
   - 完整覆盖 CRLF、Emoji/ZWJ、中文 IME 预编辑 + 并发外部编辑冲突处理、Undo/Redo、AccessKit `SetTextSelection` 与屏幕阅读器超视口读取。
3. **GPU Studio 原型**：
   - 在多面板工作区内嵌入真实 3D `GpuViewport`（旋转网格/着色器）与 2D 矢量路径画布；
   - 验证弹出菜单/Tooltip/IME 正确覆盖在 3D 视口之上、圆角裁剪与 DPI 缩放准确；
   - 验证元素局部逆变换坐标与 Pointer Capture 拖拽相机；
   - 验证多窗口共享 `wgpu::Device` 并在模拟/真实设备丢失后分代恢复，业务状态零丢失。

---

## 5. 架构硬验收指标与 CI 编译预算

> 注：下列指标均为 0.4.0 发布前必须实测达标的硬性工程门槛。第 12 项的开发阶段特批范围见[总纲第 7 节](README.md)。

### 5.1 十二项行为与性能验收指标

| # | 压测场景 | 必须达成的量化行为 |
| --- | --- | --- |
| 1 | Hover 跨越工具栏按钮 | `regions_reprojected == 0`、`nodes_laid_out == 0`（仅样式颜色变化时） |
| 2 | 编辑器光标闪烁 | `text_lines_shaped == 0`、`nodes_laid_out == 0`，仅光标极小 `Damage` |
| 3 | `GpuViewport` 连续 60/120fps 刷新 | 应用层 `View` 投影函数调用次数严格为 **`0`** |
| 4 | 10 万行文档连续滚动 | 每帧文本整形与读取范围严格受限于可见行数 + 常量预取窗口 |
| 5 | 双窗口编辑文档 A | 文档 B 投影区域与无关侧边栏区域 `Skipped`（零重投影） |
| 6 | 10 万行虚拟表格滚动 | 内核中活跃行 `WidgetNode` 数量严格有界（仅可见行 + 预取缓冲） |
| 7 | 动态打开/关闭独立预览窗 | 其他已存在窗口的所有 `NodeId`、`SemanticId` 与焦点保持稳定 |
| 8 | 同父列表节点重排 | 既有节点的 `SemanticId`、焦点与关联状态保持逻辑一致 |
| 9 | 关闭最后一扇窗口 | 严格服从 `AppExitPolicy`（`OnLastWindowClosed` 正常退出；`ExplicitOnly` 保持后台/托盘存活） |
| 10 | 平台呈现失败（如最小化/Swapchain 过期） | `retry_frame(token)` 保留未确认的累积 `Damage`，恢复呈现后零残影 |
| 11 | 共享 GPU 设备丢失 | `DeviceGeneration` 自动分代重建全部窗口与 `GpuViewport`，文档与应用状态零丢失 |
| 12 | 120Hz 高频工作负载 | 在指定物理基准硬件上实测 **8.33ms** 帧预算与 P99 长尾并留档 |

### 5.2 CI 编译性能与体量监控

自阶段 0 起在 CI 中持续记录并对比以下指标（防止类型设计或依赖膨胀在应用规模扩大后失控）：

- Workspace **全量干净构建耗时**（Debug / Release）；
- 修改单个 Workbench 视图组件后的**增量编译耗时**；
- `cargo check` / `rustc` **峰值内存占用**；
- 最小桌面示例与 Workbench 原型的 **Release 二进制体积**。
