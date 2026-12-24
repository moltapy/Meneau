# RFC-0401：`meneau-kernel` 持久内核、身份体系与统一提交协议

- **所属文档集**：[Meneau 0.4.0 RFC 总纲](README.md)
- **对应 Crate**：`meneau-kernel`（Layer 3，`#![forbid(unsafe_code)]`，零 `winit`/`wgpu` 依赖，全量通过 Miri）
- **核心目标**：建立彻底脱离 `AppContext` / `Entity<T>` / 每帧重建三阶段管线的**保留式 UI 内核（Retained UI Kernel）**，用**单一提交管线 + 多种工作粒度**同时支撑普通界面与 120Hz 高频桌面工作负载。

---

## 1. 七种显式身份体系

`0.3.1` 将布局前序索引 `ElementId` 直接用作无障碍 `NodeId`（见 [layout.rs](../../../crates/meneau-core/src/layout.rs#L30) 与 [accessibility.rs](../../../crates/meneau-window/src/accessibility.rs#L188)），导致节点重排时焦点、语义身份与动画状态漂移。`0.4.0` 强制将身份拆分为 7 种互不混用的新类型：

```rust
/// 业务领域身份（由应用生成并永久拥有）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DocumentId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PaneId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EditorViewId(pub u64);

/// 应用声明的逻辑窗口身份（驱动声明式多窗口协调）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowKey(pub u64);

/// 内核持久节点身份（基于 slotmap 世代键，复用槽位自动递增代际）
slotmap::new_key_type! {
    pub struct NodeId;
}

/// 稳定的无障碍语义身份（非零 u64，与前序遍历位置彻底解耦）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SemanticId(pub std::num::NonZeroU64);

/// 单次挂载生命周期身份（卸载即失效，防止迟到异步/对话框/IME 回调污染复用节点）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MountId(pub u64);
```

### 身份不变量

1. **`NodeId` 绝不跨窗口迁移**：一个 `NodeId` 严格隶属于某棵 `WindowTree`。当某个 `PaneId` 或 `EditorViewId` 从窗口 A 拖出到窗口 B 时，窗口 B 创建新的 `NodeId` 与 `MountId`，但保留相同的业务身份 `PaneId` / `EditorViewId`。
2. **`SemanticId` 在节点存活期内单调不变**：只要节点在 Keyed Reconciliation 中被复用，其 `SemanticId` 绝不因兄弟节点增删、重排或父级局部变更而改变；卸载后永不复用。
3. **`MountId` 绑定一切异步与平台会话**：定时器、异步命令回执、父窗口对话框回调、IME 组合会话、Pointer Capture 全部携带 `MountId`，内核在投递前必须校验 `is_mount_alive(mount_id)`。

---

## 2. 紧凑持久节点树与零过度装箱存储

为避免 `Box<dyn Widget>` 遍地堆分配导致缓存失效率飙升，`meneau-kernel` 采用 **SlotMap 主表 + 内建紧凑枚举 + 扩展分派表** 混合存储：

```rust
pub struct WindowTree {
    pub window_key: WindowKey,
    pub root: Option<NodeId>,
    pub nodes: SlotMap<NodeId, WidgetNode>,
    pub layout: IncrementalLayoutTree,          // 持久 taffy::TaffyTree<MeasureId>
    pub props: PropsArena,                      // 连续属性存储，按 WidgetKind 索引
    pub paint_slots: SlotMap<PaintSlotId, PaintSlotState>,
    pub semantics: SemanticBridgeState,         // SemanticId <-> NodeId 双向映射
    pub interaction: InteractionController,     // Focus / Hover / Capture / IME 会话
    pub extensions: HashMap<NodeId, Box<dyn CustomWidgetHost>>, // 仅复杂扩展/插件支付装箱成本
    pub frame_seq: u64,
}

pub struct WidgetNode {
    pub parent: Option<NodeId>,
    pub children: SmallVec<[NodeId; 4]>,
    pub key: Option<Key>,
    pub mount_id: MountId,
    pub semantic_id: SemanticId,
    pub kind: WidgetKind,
    pub taffy_node: taffy::NodeId,
    pub props: PropsRef,
    pub actions: ActionRange,
    pub local_state: LocalWidgetState,          // 仅内核权威的瞬态（hover/active/scroll/drag preview）
    pub dirty: DirtyFlags,
    pub computed_bounds: Rect,                  // 最近一次已提交布局逻辑边界
    pub paint_clip: Option<Rect>,               // 最近一次已提交有效裁剪边界
}
```

### 内建 `WidgetKind` 与扩展边界

- **高频基础原语**（`Box`/`Stack`/`Text`/`Image`/`VectorPath`/`Scroll`/`Clip`/`OverlayAnchor`/`FocusScope`）直接由 `WidgetKind` 枚举与连续 `PropsArena` 表达，零动态分派开销；
- **有状态专业宿主**（`ControlledEditorHost`、`VirtualViewportHost`、`GpuViewportHost`、`CustomWidget`）通过 `extensions` 表持有独立状态对象，遵循同一份 `WidgetNode` 生命周期与 `DirtyFlags`。

---

## 3. 类型擦除 Keyed Reconciliation 协议

上层 `meneau-view` 将强类型组件输出为扁平、零闭包擦除开销（或紧凑句柄）的描述缓冲区 `DescriptionArena`，其中每个节点对应一个紧凑描述符：

```rust
pub struct NodeDesc {
    pub key: Option<Key>,
    pub kind: WidgetKind,
    pub style: StylePatchId,
    pub props: PropsDescId,
    pub actions: ActionDescRange,
    pub children: ChildDescRange,
    pub region: Option<RegionId>,               // 显式分区投影边界标记
    pub data_version: Option<DataVersion>,      // 该子树对应的应用数据版本号
}
```

### 协调算法硬性规则

1. **版本短路（Projection Skipping）**：若目标 `NodeId` 标记了 `RegionId`，且新提交的 `data_version` 与上次成功协调记录完全一致、且该区域未被外部强制失效，则**直接跳过整棵子树的递归协调**。
2. **双指针 + Key 索引匹配**：
   - 先做首尾相同 `(key, kind)` 线性扫描（覆盖 95% 尾部追加、局部更新和单节点替换，零 HashMap 分配）；
   - 仅在中间段存在错位或重排时，对带 `Key` 的旧子节点构建临时映射表，实现 O(N) 精确复用；
   - `kind` 改变（即使 `key` 相同）视为卸载旧节点 + 挂载新节点（分配新 `MountId` 与 `SemanticId`），绝不复用不兼容的内部状态。
3. **跨父/跨 Dock/跨窗迁移规则**：
   - 同父内带 `Key` 移动：保留 `NodeId`、`SemanticId`、`MountId`、`local_state` 与焦点；
   - 跨父（例如从一个 Split 移入另一个 Split）或跨窗口移动：**不隐式偷搬 `NodeId`**，而是由工作区操作显式触发旧挂载卸载（释放旧窗 Pointer Capture、终止或转移 IME 会话、回收窗口相关缓存）+ 新挂载创建，并通过业务身份（`PaneId` / `EditorViewId`）从应用状态恢复领域视图状态。
4. **卸载级联清理**：卸载任意 `NodeId` 必须深度优先遍历其全部后代，原子清理：`taffy::NodeId`、`PaintSlotId`、`SemanticId`、焦点回退（若焦点在被卸载子树内，触发确定性焦点恢复策略）、取消绑定到该 `MountId` 的 Pointer Capture 与挂起任务。

---

## 4. 增量 `TaffyTree` 布局与精确脏标

彻底废除 `0.3.1` 中 [layout.rs](../../../crates/meneau-core/src/layout.rs#L214) 每帧递归 `sync_node` 并重建 `LayoutNode` 树的做法：

```rust
bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct DirtyFlags: u32 {
        const STYLE           = 1 << 0; // 仅当 Taffy Style 字段实质变化时置位
        const MEASURE         = 1 << 1; // 文本/内容固有尺寸变化，调用 taffy.mark_dirty(taffy_node)
        const LAYOUT_SUBTREE  = 1 << 2; // 子树需读取新布局结果并更新 computed_bounds
        const PAINT_PROP      = 1 << 3; // 仅颜色/透明度/阴影/滚动偏移等非几何绘制属性变化
        const PAINT_STRUCTURE = 1 << 4; // 需要重录本节点 Scene 片段
        const HIT_TREE        = 1 << 5; // 边界/层级/裁剪变化，需增量更新命中索引
        const SEMANTICS       = 1 << 6; // 文本/值/选中/边界/拓扑变化，需产出增量 AccessKit 节点
        const VIEWPORT_FRAME  = 1 << 7; // GpuViewport 请求新帧合成，跳过普通 View/Layout
    }
}
```

### 布局增量不变量

- 协调器仅在 `new_style != old_style` 时调用 `taffy.set_style(node.taffy_node, new_style)`，并在增删子节点时直接调用 `taffy.set_children(...)` / `taffy.remove(...)`；
- 只有当根或任意节点存在 `STYLE | MEASURE` 时才调用 `taffy.compute_layout_with_measure(...)`；
- 布局完成后，只遍历脏标记子树回写 `WidgetNode.computed_bounds`，若某节点新旧 `computed_bounds` 严格相等，则**不置位** `PAINT_STRUCTURE`、`HIT_TREE` 和 `SEMANTICS`；
- **Hover / Focus 零重建硬规则**：指针跨越工具栏触发 Hover 切换或焦点移动时，内核直接更新 `node.local_state.hovered / focused`：
  - 若 Hover 样式仅涉及背景色、边框色、透明度，则仅置位受影响 1–2 个节点的 `PAINT_PROP`（**0 投影、0 协调、0 布局**）；
  - 即使 Hover 样式改变边框宽度或尺寸，也仅对受影响节点置位 `STYLE`，由增量 `TaffyTree` 局部重排，**绝不触发工作区重投影**。

---

## 5. 单一事务与帧提交协议（消灭双调度器）

所有输入事件、异步完成、定时器、动画采样、编辑提交与视口请求，全部进入同一条有序管线：

```mermaid
flowchart TD
    S0["1. Input / Timer / Async Completion / Viewport Request"]
    S1["2. State Transaction (分配唯一 TransactionId)"]
    S2["3. Dependency & Region Invalidation (记录脏 Region 与 DirtyFlags)"]
    S3{"4. 有脏 Region?"}
    S4["Projection + Keyed Reconciliation"]
    S5{"5. 有 STYLE / MEASURE?"}
    S6["Incremental Taffy Layout"]
    S7["6. Hit Index + Incremental Semantics (AccessKit) + Paint / ScenePatch"]
    S8["7. CommittedFrame(FrameId, FrameToken, Damage, Diagnostics)"]
    S9["8. Presentation Result -> acknowledge(token) / retry(token)"]

    S0 --> S1 --> S2 --> S3
    S3 -->|是| S4 --> S5
    S3 -->|否: 快路径跳过| S5
    S5 -->|是| S6 --> S7
    S5 -->|否: 零布局快路径| S7
    S7 --> S8 --> S9
```

### 八条专用高频快路径（同一提交协议，不同跳过粒度）

严禁设立脱离上述管线的通用 `HotChannel<T>`。仅允许以下 8 类具有清晰语义边界的专用快路径：

| 高频工作 | 内核专用更新入口 | 跳过的阶段 | 仍保持一致的阶段 |
| --- | --- | --- | --- |
| 颜色/透明度/阴影动画 | `Kernel::tick_paint_animations(now)` → `PAINT_PROP` | Projection、Reconciliation、Layout | Paint Patch、Damage、Presentation |
| 滚动偏移变化 | `Kernel::apply_scroll_delta(node, delta)` → Scroll Transform | 无关区域 Projection、非虚拟化子树 Layout | Hit Test 逆变换、Semantics 滚动值、Damage |
| 虚拟列表/表格滚动 | `VirtualViewportHost::update_visible_window(range)` | 不可见行创建、工作区重投影 | 可见行局部协调与布局、AccessKit 滚动属性 |
| 文档增量编辑 | `EditorSession::apply_commit(EditCommit)` → `TextDelta` | 无关工作区投影、未受影响行 shaping | 编辑器可见行重排、双视图选区重映射、AccessKit 文本更新 |
| 终端流式输出 | `TerminalHost::apply_cell_damage(rows)` | 普通 Widget Diff、Layout | 局部单元格重绘与 Damage |
| 3D / 图像插件刷新 | `Kernel::mark_viewport_dirty(node)` → `VIEWPORT_FRAME` | **应用 View 零调用**、Reconciliation、Layout | 合成器采样最新 `ViewportTexture`、叠加层合成 |
| 分割条拖动 | `Kernel::update_split_preview(node, ratio)` → `STYLE` | 无关面板投影 | 局部 Taffy 布局、实时边界回写与命中更新（松手提交领域操作） |
| 编辑器光标闪烁 | `Kernel::tick_caret_blink(node)` → `PAINT_PROP` | Projection、Reconciliation、Layout、Text Shaping | 光标矩形极小 Damage |

### 提交与呈现回执不变量（继承自 `0.3.1` 成熟设计）

- 每次准备帧生成唯一 `FrameToken`，维护 CPU 已提交基线与 GPU 已呈现基线分离；
- 若平台呈现失败（如最小化、Swapchain 过期、设备丢失），调用 `kernel.retry_frame(token)`，未确认的 `Damage` 自动累积合并进下一帧，绝不丢脏区；
- 只有真正呈现成功后调用 `kernel.acknowledge_frame(token)`，推进已呈现基线并释放过期缓存。

---

## 6. 稳定语义树与 AccessKit 桥接契约

修复 `0.3.1` 在 [accessibility.rs](../../../crates/meneau-window/src/accessibility.rs#L188-L240) 的两大硬伤：

1. **稳定 ID 映射**：AccessKit 的 `accesskit::NodeId` 直接由 `WidgetNode.semantic_id.0.get()` 构造，彻底脱离前序遍历序号。
2. **增量语义更新**：每帧只收集置位 `DirtyFlags::SEMANTICS` 的节点产出增量 `A11yTreeDelta`，节点卸载时从父节点子列表中移除并通知删除，焦点节点变更独立更新 `TreeUpdate.focus`。
3. **补齐完整文本编辑无障碍动作**：`convert_accessibility_action` 必须覆盖：
   - `Click` / `Focus` / `Blur` / `Increment` / `Decrement`；
   - `ScrollLeft` / `ScrollRight` / `ScrollUp` / `ScrollDown` / `SetScrollOffset`；
   - **`SetValue`** / **`ReplaceSelectedText`** / **`SetTextSelection(TextSelection)`**（映射为 `meneau-editor` 的标准选区或 `EditRequest`，经过同一套事务验证）。
4. **虚拟化超视口查询**：对于虚拟列表与 10 万行受控编辑器，语义桥通过只读回调按需查询非可见行摘要或文本范围，避免屏幕阅读器在虚拟化下失明。
