# ADR-0001: Meneau 架构地基决策记录（Phase 0）

> **0.2.0 实现边界**　仅缓存的 bg、border_color、opacity 等绘制槽可绕过父 render，文本内容、宽高绑定触发重建与重排。

- **日期**：2026-12-13
- **状态**：已拍板（Accepted）
- **基线**：`HEAD 6c82dd5`
- **关联审计台账**：2026-12-13 架构审查记录（历史基线）

---

## 背景

通过对 Meneau 全量 10 个 crate（71,640 LOC + 8 WGSL shaders）的对标审查（参考 **GPUI** 与 **MyGo**），识别出 7 项核心架构断层（文本游离于 `Scene`/`Element` 之外、单根巨石 `View` 与无事件冒泡、物理/逻辑像素混用、`meneau-window`/`meneau-ui`/`meneau-theme` 彻底割裂、图形原语缺少圆角裁剪与逐角圆角、自研且零内部消费的 `meneau-io` 存在 6 处 P0 缺陷）。

在动工编码前，团队对以下 7 项顶层架构决策及 `Entity` / `Signal` 职责边界达成一致并永久留档。

---

## 决策清单

### ADR-01（选定 1C）：核心编程模型 —— GPUI 骨架 + 轻量 Signal 混合架构
- **决定**：
  - 底层渲染管线、组件树、实体所有权、事件捕获/冒泡、焦点链 `Action`、自定义自绘全部采用 **GPUI 三阶段 `Element`（`request_layout` → `prepaint` → `paint`）+ 强引用 `Entity<T>` + `Window`/`App`** 模型。
  - 在同一套 `App` 槽位存储之上提供轻量 **`Signal<T>` / `Memo<T>`** 与 `Reactive<T>` 元素属性直绑，在缓存命中且仅绘制槽变化时跳过父级 `RenderView::render()`。
- **`Entity<T>` 与 `Signal<T>` 强边界规范（类型系统互斥）**：
  - **`Entity<T>` = 结构、视图、行为、事件**：实现 `Render` 的子视图、领域模型/Store、多字段聚合状态；支持 `cx.notify()`、`EventEmitter` / `cx.emit`、`cx.observe` / `cx.subscribe`、`cx.spawn`；**不可**直接绑定为元素属性。
  - **`Signal<T>` = 无行为的叶值 / 属性**：标量、字符串、颜色、尺寸、透明度、进度等高频叶值；自动 `PartialEq` 短路去重；缓存绘制槽可局部更新，文本与宽高需重建；在 `render()` 内做条件分支读取（`sig.read(cx)`）时显式登记当前视图订阅；**禁止**实现 `Render`、`EventEmitter` 或 `cx.spawn`。
  - **所有权一致性**：`Signal<T>` 与 `Entity<T>` 统一采用强引用 `Clone` 句柄 + `Weak` 句柄，由 `App` 槽位表自动回收，杜绝 `Rc<RefCell>` 双借 panic 与悬垂泄漏。

### ADR-02（选定 2A）：文本与富文本纳入 `Element` / `Scene` 管线
- **决定**：
  - 在 `meneau-core` 定义与具体排版后端解耦的 `TextLayoutProvider` / `TextRun` / `ShapedText` 抽象与场景文本命令（支持单行多样式 Span 与下划线/删除线/波浪线等装饰）。
  - **落地命名**　上述抽象沿用决策时的名称。0.2 由 `Scene::push_text` 保存 `SceneTextRun`，并以 `SceneCommand::Text` 中的 `TextId` 引用该文本。
  - 文本布局期通过 `Element` 测量并缓存 `Arc<ShapedText>`，绘制期写入 `Scene`，天然参与 `z_index`、圆角裁剪、`PushOpacity`、`PushBlend` 与 `HitTree` 命中。
  - 内置控件（`Button`、`Menu`、`TabBar`、`TextField`、`TextArea` 等）自身绘制文字并参与 Flexbox 自适应布局，消除外部 `TextItem` 胶水。

### ADR-03（选定 3A）：GPU 优先补齐现代图形原语并解耦 `software.rs`
- **决定**：
  - 优先在 `Scene` 与 WGSL 着色器中补齐：逐角圆角 `Corners<f32>`、逐边边框 `Edges<f32>`、**圆角裁剪 `PushClip { rect, corners }`**、修正 `Multiply/Darken/Lighten` 混合模式、WGSL uniformity 导数修复、线性 sRGB 混合与 Emoji 预乘修复。
  - `software.rs` 降级为可选无头参考实现，不再以逐像素强制一致来阻塞 GPU 管线质量与性能演进。

### ADR-04（选定 4A）：逻辑像素（`Pixels`）与物理像素（`DevicePixels`）强类型边界
- **决定**：
  - 引入 `Pixels`（逻辑像素）、`ScaledPixels`、`DevicePixels`（物理像素）newtype（配合 `px()` 与 `Into<Pixels>` 保持书写简洁）。
  - 布局、样式、`Element`、输入事件、`HitTree`、`TextStyle::font_size` 全部统一为逻辑 `Pixels`；仅在 `meneau-window` 平台事件入口、字形光栅化（`font_size * scale_factor`）与 `meneau-render` GPU 提交边界乘除 `scale_factor`。

### ADR-05（选定 5A）：在门面 `meneau` 提供统一 `Application` / `WindowHost` 与子模块命名空间
- **决定**：
  - `meneau` 门面通过默认 features 集成 `core + text + theme + ui + render + window`（保留无头裁剪能力），提供开箱即用的 `Application` / `WindowHost`，自动串联窗口循环、布局、命中、焦点、IME、剪贴板、AccessKit、主题与异步执行器。
  - 清理 200+ 扁平导出，改以 `meneau::{core, text, theme, ui, render, window, prelude}` 组织；将 `ui-testing` 移出生产默认 features。

### ADR-06（选定 6A）：移除自研 `meneau-io`，纯 UI 框架专注做好 UI 执行器
- **决定**：
  - 从 workspace 移除 `crates/meneau-io` 及 `mio` 依赖。
  - 纯 UI 框架聚焦做好与 `winit` 主循环整合的 `ForegroundExecutor`（非 `Send`、可访问 `AsyncApp`、修复定时器饿死、最小化不冻死）与安全的 `BackgroundExecutor`（`Task` Drop 即取消）；网络/文件异步 IO 由业务按需选用 `tokio` / `smol` 等成熟生态。

### ADR-07（选定 7A）：0.1 阶段允许彻底 Breaking Change，一步到位打牢地基
- **决定**：
  - 直接演进并替换旧 `WindowView`、旧物理像素签名与旧无字被动控件壳，复用高质量核心算法（Taffy 适配、SDF 着色器、cosmic-text/swash、Keymap/Command、AccessKit diff），同步迁移测试与核心示例（`hello_window`、`text_field`、`pane_shell`）。

---

## 执行里程碑
1. **M0**：ADR 与审计台账落盘归档（本文件 + `meneau-framework-audit-2026-12-13.html`）。
2. **M1**：移除 `meneau-io` 并验证全 workspace 编译与测试通过。
3. **M2**：全仓 P0 严重缺陷止血修复（`core` / `text` / `render` / `ui` / `window`）。
4. **M3**：落地 `Pixels`/`DevicePixels` 强类型体系、`Corners<f32>` 逐角圆角、逐边边框、圆角裁剪 `PushClip` 与 `SceneCommand::Text` 一体化管线。
5. **M4**：落地新核心运行时（强引用 `Entity<T>` + `Signal<T>`/`Memo<T>` + 三阶段 `Element` trait + `InteractiveElement` 捕获/冒泡 + `Action` + 主题注入）。
6. **M5**：落地统一 `Application` / `WindowHost` 与 `meneau` 门面重组，重写 `pane_shell` 验证架构成果与全套测试。
