# RFC-0402：`meneau-view` 显式数据投影、动作协议与 `meneau-widgets` 契约

- **所属文档集**：[Meneau 0.4.0 RFC 总纲](README.md)
- **对应 Crate**：`meneau-view`（Layer 4）、`meneau-widgets`（Layer 4）
- **核心目标**：让业务代码回归**纯 Rust 数据结构与纯函数组件**，彻底删除 `Entity<T>`、`AppContext`、`notify()` 与全局 `Signal`，同时避免全树泛型爆炸和 MVU 巨型消息套娃。

---

## 1. 应用数据所有权模型：纯 Rust 结构体，零框架侵入

在 Meneau `0.4.0` 中，应用的业务核心可以放在一个**完全不依赖任何 `meneau-*` crate** 的普通 Rust 库中：

```rust
// 纯领域层：普通 Rust struct，天然可 Serialize / Debug / Clone / 单元测试
pub struct Workspace {
    pub documents: DocumentStore,
    pub panes: PaneGraph,
    pub selection: HashMap<EditorViewId, EditorSelection>,
    pub theme_mode: ThemeMode,
    pub revision: u64,
}

impl Workspace {
    pub fn open_document(&mut self, path: PathBuf) -> DomainOutcome { /* ... */ }
    pub fn close_tab(&mut self, pane: PaneId, tab: TabId) -> DomainOutcome { /* ... */ }
}
```

### 强类型组件输入 + 统一类型擦除 `Node` 输出

组件函数接收强类型、带生命周期的只读输入结构体（保证编译期属性校验与清晰的重构提示），统一返回轻量值类型 `Node`（向当前帧的 `DescriptionArena` 写入一条 `NodeDesc`）：

```rust
pub struct ToolbarProps<'a> {
    pub title: &'a str,
    pub can_undo: bool,
    pub can_redo: bool,
    pub dirty_count: usize,
}

pub fn toolbar(ui: &mut ViewBuilder<'_>, props: ToolbarProps<'_>) -> Node {
    ui.row()
        .height(px(36.0))
        .padding_x(px(12.0))
        .gap(px(8.0))
        .children([
            ui.label(props.title).weight(FontWeight::SEMIBOLD).into(),
            ui.spacer().into(),
            ui.button("Undo")
                .disabled(!props.can_undo)
                .on_click(WorkspaceAction::Undo)
                .into(),
            ui.button("Redo")
                .disabled(!props.can_redo)
                .on_click(WorkspaceAction::Redo)
                .into(),
        ])
}
```

### 为什么强制在组件边界类型擦除为 `Node`

1. **编译时间可控**：递归 `PaneGraph`（Split 嵌套 Split 嵌套 Tabs 嵌套异构面板）不再产生深度嵌套元组泛型 `Split<Tabs<Either<Editor, Terminal>>, ...>`，增量编译时间不随界面复杂度指数恶化；
2. **动态扩展自然**：条件分支 `if` / `match`、循环 `for`、动态注册的插件面板统一产出 `Node`，无需 `Either3`/`Either8` 宏体操；
3. **无每节点堆装箱**：`ViewBuilder<'_>` 将 `NodeDesc`、Style 和 Props 线性追加到当前帧可复用的 `DescriptionArena`（Bump/Vec 池），`Node` 本身只是一个 `u32` 索引句柄（`Copy` 大小仅 4 字节）。

---

## 2. 两档显式数据投影（解决普通 `AppState` 的增量失效问题）

普通 `&mut AppState` 不会自动告诉框架哪些字段变了。`meneau-view` 提供**同一状态模型下的两档渐进式增量机制**：

### 第一档：零样板默认模式（小型工具 / 常规对话框）

```rust
pub trait AppProjection {
    type State: 'static;
    type Action: 'static;

    fn windows(&self, state: &Self::State, ui: &mut WindowBuilder<'_>);
    fn apply(
        &mut self,
        state: &mut Self::State,
        action: Self::Action,
        commands: &mut CommandQueue<Self::Action>,
    );
}
```

- 每次 `apply` 执行完毕，默认仅将触发该动作的投影区域（或未分区时的根区域）标记为脏；
- 简单应用无需写任何版本号、无需手动调用 `notify()`，立即可跑且结果严格正确。

### 第二档：显式分区投影与版本短路（大型 IDE / 多面板工作区）

大型工作区将界面划分为具名区域（`RegionId`），每个区域绑定一个廉价可比较的 `DataVersion`（例如文档版本号、工作区拓扑版本号、主题版本号的组合哈希）：

```rust
ui.region(RegionKey::editor(view_id), (doc_rev, sel_rev, theme_rev), |ui| {
    editor_panel(ui, EditorPanelProps {
        snapshot: state.documents.snapshot(doc_id),
        selection: state.selection[&view_id],
        view_id,
    })
});
```

- **版本未变即短路**：当 `apply` 仅修改了文档 A 的内容（`doc_a_rev += 1`）时：
  - `ExplorerProjection` 的 `(tree_rev, filter_rev)` 未变 → **0 函数调用、0 协调**；
  - `EditorProjection(doc_b)` 的版本号未变 → **0 函数调用、0 协调**；
  - 只有 `EditorProjection(doc_a)` 与 `StatusBarProjection` 运行投影与局部协调。
- **可诊断性**：`KernelDiagnostics` 自动记录每个 `RegionKey` 本帧是 `Skipped(version_unchanged)` 还是 `Reprojected(old_ver -> new_ver, trigger_tx)`，彻底消除黑盒重绘。

---

## 3. 动作路由与副作用 `Command` 协议

为避免 MVU 的全局巨型嵌套 `Msg` 枚举，同时彻底杜绝 `0.3.1` 捕获 `WeakEntity` 的闭包回调泄漏，`0.4.0` 采用**分区动作映射 + 显式副作用命令队列**：

1. **局部强类型动作 + 轻量映射**：
   - 控件发出自身强类型事件（如 `SliderEvent::Changed(f32)`、`TabEvent::Close(TabId)`、`EditorEvent::Request(EditRequest)`）；
   - 组件通过 `.on_click(Action)` 或 `.map_action(ParentAction::Editor)` 将局部动作投影到当前区域动作类型，不强制全应用共享同一个封闭枚举；
   - 插件面板可通过 `PluginAction { plugin_id: PluginId, payload: Box<dyn Any + Send> }`（进程内受信任扩展）进入插件独立处理器，避免污染主工作区枚举。
2. **所有副作用统一走 `CommandQueue`**（绝不在 `view` 投影期执行任何 I/O 或发任务）：

```rust
pub enum Command<A> {
    /// 窗口级一次性原生命令（见 RFC-0405）
    Window(WindowCommand),
    /// 异步父窗口对话框（绑定 WindowKey + MountId + DialogId）
    Dialog {
        parent: WindowKey,
        mount: MountId,
        request: DialogRequest,
        on_result: Box<dyn FnOnce(DialogResult) -> A>,
    },
    /// 后台计算/I/O 任务（完成后有序回流至主线程事务队列）
    Spawn {
        tag: &'static str,
        cancel_token: Option<CancelToken>,
        future: Pin<Box<dyn Future<Output = A> + Send>>,
    },
    /// 一次性或周期定时器（受 VirtualClock 驱动，测试零 wall-clock 依赖）
    Timer {
        id: TimerId,
        delay: Duration,
        action: A,
    },
    /// 剪贴板写入 / 系统文件管理器定位 / 打开 URL
    Platform(PlatformCommand),
}
```

> [!IMPORTANT]
> `Command` 是纯数据/可拦截对象：在 L0/L1/L2 测试中，测试宿主可以直接检查 `apply` 产出的 `Command` 列表、注入模拟的 `DialogResult` 或推进 `VirtualClock`，无需真实文件系统、网络或 OS 弹窗。

---

## 4. Docking / `PaneGraph` 一等数据结构协议

Docking 不再是隐藏在某个有状态 Widget 内部的私有树，而是**由应用拥有、由 `meneau-view` 提供标准数据类型与操作算法**的一等可序列化结构：

```rust
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaneGraph {
    pub root: Option<PaneId>,
    pub panes: BTreeMap<PaneId, PaneNode>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PaneNode {
    Split {
        axis: Axis,
        /// 归一化比例列表，长度与 children 相等且总和为 1.0
        ratios: Vec<f32>,
        children: Vec<PaneId>,
    },
    Tabs {
        tabs: Vec<TabId>,
        active: TabId,
    },
}

/// 工作区级原子操作（天然支持 Undo / Redo 与跨窗口迁移）
#[derive(Clone, Debug, PartialEq)]
pub enum DockOp {
    ResizeSplit { split: PaneId, divider_index: usize, new_ratios: Vec<f32> },
    ActivateTab { pane: PaneId, tab: TabId },
    MoveTab { from: PaneId, tab: TabId, target: DropTarget },
    SplitPane { target: PaneId, direction: SplitDirection, new_tab: TabId },
    CloseTab { pane: PaneId, tab: TabId },
    DetachTabToWindow { from_window: WindowKey, from_pane: PaneId, tab: TabId, new_window: WindowKey },
}
```

- **拖拽中的权责分离**：拖动分割条或标签页时，内核仅持有**临时拖拽预览与 Pointer Capture**，按 60/120Hz 走分割条局部布局快路径；松手落位时才向应用发出一条 `DockOp`，由应用校验并原子提交到 `Workspace.panes`（跨窗拖出事务见 [05-multiwindow-and-platform-host.md](05-multiwindow-and-platform-host.md)）。

---

## 5. `meneau-widgets` 控件契约规范

在阶段 4 批量建设标准控件库时，每个控件必须满足以下 5 条硬性契约：

1. **受控 / 非受控单一写入者声明**：每个交互属性（如选中项、展开态、滚动位置、输入文本）必须在文档与类型签名中明确声明是 **应用受控（Controlled）** 还是 **内核持有（Uncontrolled）**，绝不允许双写竞态。
2. **零业务数据混装**：彻底消除 `0.3.1` 中 `DataGridModel` 将数据行、排序索引、滚动模型与布局缓存揉成一团的问题（见 [data_grid.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/data_grid.rs#L184)）。虚拟列表、虚拟树、虚拟表格统一采用只读数据源协议：
   ```rust
   pub trait VirtualListSource {
       fn len(&self) -> usize;
       fn item_key(&self, index: usize) -> Key;
       fn estimated_height(&self, index: usize) -> f32;
       fn project_item(&self, index: usize, ui: &mut ViewBuilder<'_>) -> Node;
   }
   ```
3. **零 `Instant::now()` 裸调用**：控件动画、长按、双击、悬浮延迟、光标闪烁必须全部消费内核传入的单调逻辑时间 `KernelClock`。
4. **原生无障碍与键盘闭环**：每个交互控件必须声明 `AccessibilityRole`、可聚焦策略、键盘导航（含 Roving Focus 与模态惰性边界）以及 `Action` 映射。
5. **零 GPU / 零窗口依赖**：`meneau-widgets` 全量可在无头 `meneau-test` 下跑完布局、交互、无障碍与像素快照验证。
