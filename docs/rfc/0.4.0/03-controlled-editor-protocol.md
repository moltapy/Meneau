# RFC-0403：`meneau-editor` 受控文档协议、六坐标空间与 IME 会话规范

- **所属文档集**：[Meneau 0.4.0 RFC 总纲](README.md)
- **对应 Crate**：`meneau-editor`（Layer 3，`#![forbid(unsafe_code)]`，仅依赖 `meneau-core` 与 `meneau-text`）
- **核心目标**：将 `0.3.1` 中已验证的 [controlled.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/text_area/controlled.rs) 与 [projection.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/text_area/projection.rs) 彻底从 `Entity`/`AppContext` 解耦为独立的一等编辑协议 crate，确保 10 万行以上双视图编辑、CRLF 保留、中文 IME 与屏幕阅读器无障碍编辑具备严格数学语义。

---

## 1. 六种强类型坐标空间（严禁裸 `usize` 跨界）

编辑器里绝大多数微妙 Bug（CRLF 偏移错 1、Emoji/ZWJ 撕裂、UTF-16 LSP 坐标错位、屏幕阅读器定位漂移）都源于裸 `usize` 在不同坐标系之间隐式混用。`meneau-editor` 在类型系统层面强制隔离六种坐标空间：

```rust
/// 1. 权威文档存储的原始 UTF-8 字节偏移（包含 \r\n）
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RawByteOffset(pub usize);

/// 2. 投影视口使用的 LF 归一化 UTF-8 字节偏移（\r\n 折叠为 \n）
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LfByteOffset(pub usize);

/// 3. Unicode Extended Grapheme Cluster 逻辑光标位置（用户可见字符步进）
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GraphemeOffset(pub usize);

/// 4. UTF-16 代码单元偏移（对接 LSP、Win32/macOS IME 与部分平台 API）
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Utf16Offset(pub usize);

/// 5. 软换行与整形后的视觉行及逻辑像素坐标（排版与指针命中测试）
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VisualPoint {
    pub visual_line: usize,
    pub x_px: f32,
}

/// 6. AccessKit 无障碍文本位置（绑定稳定 SemanticId + Run 内字节偏移）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct A11yTextPos {
    pub run_node: SemanticId,
    pub byte_in_run: usize,
}
```

所有跨空间转换必须通过显式、可报错的映射器完成（如 `CrlfProjectionMap::raw_to_lf`、`lf_to_raw`、`snap_to_grapheme_boundary`），转换函数在遇到非法 UTF-8 边界、CRLF 内部 `\r|\n` 或超界偏移时必须返回显式错误或安全吸附，绝不 panic。

---

## 2. 应用拥有的 `DocumentSnapshot` 与版本化编辑事务

`meneau-editor` **不规定、也不内置** Rope 或 CRDT 实现。应用可以用 `ropey`、Piece Table、Gap Buffer、CRDT 或 `String` 实现以下只读快照接口：

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Revision(pub u64);

pub trait DocumentSnapshot {
    fn document_id(&self) -> DocumentId;
    fn revision(&self) -> Revision;
    fn line_count(&self) -> usize;
    fn byte_len(&self) -> RawByteOffset;

    /// 有限范围读取（10 万行滚动只读可见窗口 + 预取缓冲区，绝不拷贝全文）
    fn read_lines(&self, lines: std::ops::Range<usize>) -> TextSlice<'_>;

    /// 任意行号与偏移互查（支持超视口跳转与屏幕阅读器按需查询）
    fn line_start(&self, line: usize) -> Option<RawByteOffset>;
    fn offset_to_line(&self, offset: RawByteOffset) -> usize;

    /// 单行超大文件（如数 MB 压缩 JSON）的分段读取，避免整行分配
    fn read_line_window(
        &self,
        line: usize,
        byte_range_in_line: std::ops::Range<usize>,
    ) -> TextSlice<'_>;
}
```

### 权威编辑提交与跨视图选区变换

所有会修改文档内容的操作（键入、退格、粘贴、IME Commit、无障碍 `ReplaceSelectedText`、撤销/重做）都必须封装为版本校验的 `EditRequest`，交由应用权威文档存储执行：

```rust
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditRequest {
    pub document: DocumentId,
    pub view: EditorViewId,
    pub expected_revision: Revision,
    pub intent: EditIntent,
    pub suggested_selection: Option<LfSelection>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditCommit {
    pub document: DocumentId,
    pub old_revision: Revision,
    pub new_revision: Revision,
    pub delta: TextDelta,                        // 精确的 RawByteOffset 替换区间与插入长度
    pub affected_lines: std::ops::Range<usize>,  // 供整形缓存与视图精准失效
    pub origin_view: EditorViewId,
    pub origin_selection: RawSelection,          // 发起视图的新选区（已做 grapheme/CRLF 边界吸附）
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditRejection {
    StaleRevision { expected: Revision, actual: Revision },
    DocumentMismatch { expected: DocumentId, actual: DocumentId },
    ReadOnly,
    InvalidBoundary,
    RejectedByOwner(String),
}
```

- **跨视图选区重映射**：当文档发生 `EditCommit` 时，`meneau-editor` 提供确定性的 `PositionTransform::map_selection(other_sel, &commit.delta)`，自动将**其他打开同一文档的分屏/跨窗口视图**的选区、光标与滚动锚点同步重映射到 `new_revision`，不覆盖其他视图的焦点与选区所有权。
- **后台异步诊断 / LSP 编辑**：同样校验 `expected_revision`；若版本过期则按策略丢弃或基于历史 `TextDelta` 链做位置变换，绝不允许旧版本覆盖最新用户输入。

---

## 3. 中文 IME 组合输入会话状态机

IME 预编辑文本（Preedit）**绝不直接写入应用权威文档**，而是严格归属当前窗口的活跃输入会话：

```rust
pub struct ImeCompositionSession {
    pub mount_id: MountId,
    pub document: DocumentId,
    pub view: EditorViewId,
    pub base_revision: Revision,
    pub anchor: RawByteOffset,
    pub preedit_text: String,
    pub preedit_cursor: Option<std::ops::Range<usize>>,
}
```

### IME 硬性不变量

1. **视觉叠层投影**：组合期间，编辑器在 `anchor` 处以虚拟叠加层渲染 `preedit_text`（带下划线样式与候选窗精确 `ImeCursorArea` 坐标），应用文档正文保持 `base_revision` 不变；
2. **正式 Commit 走权威事务**：收到平台 `Ime::Commit(text)` 时，先销毁当前 Preedit 叠加态，再生成一条绑定 `base_revision` 的 `EditRequest::ReplaceRange` 提交至应用文档；
3. **并发外部编辑处理**：若组合期间后台任务或另一窗口推进了文档版本（`actual_revision > base_revision`）：
   - 若外部编辑区与 `anchor` 不相交，自动通过 `TextDelta` 迁移 `anchor` 并更新 `base_revision`；
   - 若外部编辑覆盖了 `anchor` 所在区间，确定性取消当前 Preedit 会话并通知平台重置 IME，绝不把旧拼音写入错误位置；
4. **失焦 / 切窗 / 卸载防污染**：节点卸载（`MountId` 失效）、焦点离开或跨窗口切换时，立即终止当前 `ImeCompositionSession`；任何操作系统迟到的 `Ime::Commit` 在核对 `MountId` 失败后必须丢弃；
5. **完整平台扩展支持**：原生处理 `Ime::DeleteSurrounding { before_bytes, after_bytes }`（为 `winit 0.31` 与 Wayland/macOS 输入法纠错做好协议准备）以及平台缺失显式 `Enabled`/`Disabled` 边界标记的容错恢复。

---

## 4. 虚拟化与屏幕阅读器（AccessKit）无障碍编辑

虚拟化不能以牺牲无障碍为代价。`meneau-editor` 必须同时满足：

1. **可见区行级 `TextRun` 同步**：可见视口内每条逻辑行/视觉行映射到稳定的 `SemanticId`，向 AccessKit 暴露精确的字形边界（`character_lengths` / `character_positions` / `character_widths`）与当前 `TextSelection`；
2. **双向选区与编辑动作**：接收来自 `meneau-window` 转换后的 AccessKit `SetTextSelection`（映射回 `RawSelection`）与 `ReplaceSelectedText`（包装为 `EditRequest` 进入同一事务管线）；
3. **非可见区域按需读取**：当屏幕阅读器通过辅助技术 API 请求当前视口外上下文、全文摘要或跳转至指定行时，编辑器通过 `DocumentSnapshot::read_lines` 按需读取并滚动同步，不要求预构造 10 万个 AccessKit 节点。

---

## 5. 极端场景硬验收清单（Stage 2 Editor 原型必过）

- **10 万行双窗口同步编辑**：两扇独立窗口打开同一文档，窗口 A 连续键入与 Undo/Redo，窗口 B 选区与滚动锚点零错位、无关工作区零重投影；
- **数 MB 单行极端文件**：加载 4 MiB 单行文本文件并左右横向滚动、随机定位与输入，单帧整形耗时受限于可见字符窗口，不触发整行全量整形；
- **复杂 Unicode 边界**：中英文混排、CRLF 混合、Emoji、ZWJ 家庭表情与组合音标在光标左右移动、选中删除、粘贴替换下零字符撕裂、零 panic；
- **大范围粘贴与批量替换**：一次性替换上万处命中项，保持 Undo 原子性与视口稳定；
- **中文 IME 并发压测**：预编辑期间发生另一窗口编辑、窗口失焦、Tab 卸载，零脏写入、零挂起死锁；
- **屏幕阅读器联调**：Windows Narrator / macOS VoiceOver 下完成焦点进入、选区播报、输入播报与 `SetTextSelection` 往返验证。
