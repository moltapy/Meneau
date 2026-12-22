const CRATES = {
  "meneau": {
    "safety": "forbid(unsafe_code)",
    "warn": false,
    "defaults": "theme-config, ui-editing, render, window",
    "optin": "devtools, ui-testing, automation, asset-reload, software",
    "deps": [
      "meneau-config",
      "meneau-core",
      "meneau-i18n",
      "meneau-render?",
      "meneau-text",
      "meneau-theme",
      "meneau-ui",
      "meneau-window?"
    ],
    "snippet": "meneau = { path = \"../Meneau/crates/meneau\" }",
    "desc": {
      "en": "Top-level facade crate providing the prelude, unified Application & WindowHost, native system_locale(), and single-document TOML Config.",
      "zh": "顶层门面 crate，提供 prelude、统一 Application 与 WindowHost、原生 system_locale() 与单文件 TOML Config。"
    },
    "external": [
      "getrandom?",
      "png?",
      "serde?",
      "serde_json?",
      "thiserror",
      "toml",
      "tracing?"
    ]
  },
  "meneau-ui": {
    "safety": "forbid(unsafe_code) · Miri",
    "warn": false,
    "defaults": "—",
    "optin": "devtools, editing, testing, automation, semantic-driver, diagnostics",
    "deps": [
      "meneau-core",
      "meneau-text",
      "meneau-theme"
    ],
    "snippet": "meneau-ui = { path = \"../Meneau/crates/meneau-ui\", features = [\"editing\"] }",
    "desc": {
      "en": "Hybrid Entity + Signal reactive runtime, three-phase UiElement pipeline, interactive widgets, ControlledTextArea, keymaps, CommandRouter, and scoped tasks.",
      "zh": "Entity 和 Signal 响应式运行时、三阶段 UiElement 管线、交互控件、受控编辑器、快捷键与作用域任务。"
    },
    "external": [
      "serde",
      "thiserror",
      "toml"
    ]
  },
  "meneau-window": {
    "safety": "unsafe · // SAFETY:",
    "warn": true,
    "defaults": "—",
    "optin": "asset-reload",
    "deps": [
      "meneau-core",
      "meneau-i18n",
      "meneau-render",
      "meneau-text"
    ],
    "snippet": "meneau-window = { path = \"../Meneau/crates/meneau-window\" }",
    "desc": {
      "en": "Cross-platform winit event loop, wgpu surface management, Windows DWM synchronized resize, AccessKit adapter, clipboard, dialogs, open/reveal, and ChromeTrace.",
      "zh": "跨平台 winit 事件循环、wgpu Surface、Windows DWM 同步缩放、AccessKit 适配、剪贴板、对话框与 ChromeTrace。"
    },
    "external": [
      "accesskit",
      "accesskit_winit",
      "arboard",
      "objc2",
      "objc2-app-kit",
      "objc2-foundation",
      "pollster",
      "raw-window-handle",
      "rfd",
      "thiserror",
      "tracing",
      "wgpu",
      "windows-sys",
      "winit"
    ]
  },
  "meneau-render": {
    "safety": "forbid(unsafe_code)",
    "warn": false,
    "defaults": "gpu",
    "optin": "software, asset-reload",
    "deps": [
      "meneau-core",
      "meneau-text"
    ],
    "snippet": "meneau-render = { path = \"../Meneau/crates/meneau-render\", default-features = false, features = [\"software\"] }",
    "desc": {
      "en": "wgpu GPU backend (9 WGSL shaders, scissored damage repaints, MSAA, isolated blend groups, LRU glyph atlas) plus deterministic CPU rasterizer.",
      "zh": "wgpu GPU 后端（9 套 WGSL 着色器、scissor 损伤重绘、MSAA、隔离混合组、LRU 字形图集）及确定性 CPU 光栅器。"
    },
    "external": [
      "bytemuck?",
      "pollster?",
      "thiserror",
      "tracing",
      "wgpu?"
    ]
  },
  "meneau-theme": {
    "safety": "forbid(unsafe_code)",
    "warn": false,
    "defaults": "config",
    "optin": "—",
    "deps": [
      "meneau-core"
    ],
    "snippet": "meneau-theme = { path = \"../Meneau/crates/meneau-theme\" }",
    "desc": {
      "en": "Semantic dark/light/high-contrast palettes with WCAG AA/AAA contrast validation, sparse TOML ThemePatch overrides, and ColorVision simulation.",
      "zh": "语义化深/浅/高对比度配色体系，支持 WCAG AA/AAA 对比度校验、稀疏 TOML 补丁与色觉模拟。"
    },
    "external": [
      "serde",
      "thiserror",
      "toml?"
    ]
  },
  "meneau-text": {
    "safety": "forbid(unsafe_code)",
    "warn": false,
    "defaults": "—",
    "optin": "editing",
    "deps": [
      "meneau-config",
      "meneau-core"
    ],
    "snippet": "meneau-text = { path = \"../Meneau/crates/meneau-text\", features = [\"editing\"] }",
    "desc": {
      "en": "Line-oriented Unicode shaping (cosmic-text), soft wrapping, visible-window caching, swash glyph rasterization, and bounded undo/IME editing state.",
      "zh": "面向行的 Unicode 排版（cosmic-text）、软换行、可视窗口缓存、swash 字形光栅化与受限撤销/IME 状态。"
    },
    "external": [
      "cosmic-text",
      "fontdb",
      "swash",
      "thiserror",
      "tracing",
      "unicode-script",
      "unicode-segmentation"
    ]
  },
  "meneau-i18n": {
    "safety": "forbid(unsafe_code)",
    "warn": false,
    "defaults": "—",
    "optin": "—",
    "deps": [
      "meneau-core"
    ],
    "snippet": "meneau-i18n = { path = \"../Meneau/crates/meneau-i18n\" }",
    "desc": {
      "en": "Locale fallback, catalogs, selected integer cardinal families and text direction. Regions share language rules.",
      "zh": "区域回退、消息目录、部分整数基数复数规则与文本方向。同一主语言的地区共用规则。"
    },
    "external": [
      "thiserror"
    ]
  },
  "meneau-core": {
    "safety": "forbid(unsafe_code) · Miri",
    "warn": false,
    "defaults": "—",
    "optin": "—",
    "deps": [],
    "snippet": "meneau-core = { path = \"../Meneau/crates/meneau-core\" }",
    "desc": {
      "en": "Zero-window geometry, typed coordinates (Pixels/DevicePixels), retained Taffy Flexbox & Grid layout, display-list Scene, RTL mirroring, and A11yTree.",
      "zh": "零窗口依赖的几何、强类型像素、保留式 Taffy 布局、Scene 显示列表、无障碍树与 RTL 镜像。"
    },
    "external": [
      "taffy",
      "thiserror",
      "tracing"
    ]
  },
  "meneau-config": {
    "safety": "forbid(unsafe_code)",
    "warn": false,
    "defaults": "—",
    "optin": "—",
    "deps": [],
    "snippet": "meneau-config = { path = \"../Meneau/crates/meneau-config\" }",
    "desc": {
      "en": "Shared typography defaults, standard OS application data/log paths, and strict TOML configuration validation.",
      "zh": "跨 crate 共享排版默认值、标准系统数据/日志目录与严格 TOML 配置校验。"
    },
    "external": [
      "thiserror",
      "toml"
    ]
  }
};

const I18N = {
  "en": {
    "skip": "Skip to main content",
    "nav.examples": "Examples",
    "nav.architecture": "Architecture",
    "nav.platforms": "Platforms",
    "nav.docs": "Docs",
    "hero.eyebrow": "Unreleased candidate · Rust 1.89+ · MIT OR Apache-2.0",
    "hero.title1": "Verifiable Native UI",
    "hero.title2": "for Rust Desktop Apps",
    "hero.lead": "Build complex multi-pane desktop apps, editors, and custom graphics or canvas surfaces in Rust—with read-only views, explicit `Signal` to `PaintSlotId` updates, `FrameReport` diagnostics, and native semantic automation.",
    "hero.ctaStart": "Get Started",
    "hero.ctaDocs": "Inspect the demos",
    "hero.ctaRepo": "View on GitHub",
    "code.title": "From a window to a pixel test",
    "code.subtitle": "Describe the window with a read-only `View`. Use actions to update its model and check the rendered pixels with the CPU backend.",
    "code.tabHello": "Hello Window",
    "code.tabSignal": "Counter Action",
    "code.tabAsync": "Background Task",
    "code.tabHeadless": "Headless CPU Test",
    "features.title": "Inside the framework",
    "features.subtitle": "How views, layout and rendering work together.",
    "feat.1.title": "Hybrid Entity + Signal Arena",
    "feat.1.desc": "Store view state in `Entity<T>`. Bind a `Signal<T>` or read-only `Memo<T>` to a paint slot. Use `WeakEntity` for back references.",
    "feat.2.title": "wgpu GPU + Deterministic CPU",
    "feat.2.desc": "Golden tests compare selected GPU frames to CPU references within 1 LSB per RGB channel, including light and dark scenes at four scales.",
    "feat.3.title": "Retained Taffy + In-Scene Text",
    "feat.3.desc": "Flexbox and Grid layout, `cosmic-text` shaping, `swash` rasterization and revision checks in `ControlledTextArea`.",
    "feat.4.title": "Built-In AccessKit & WCAG Themes",
    "feat.4.desc": "Inspect incremental `AccessKit` updates and check theme colors with contrast tests and `ColorVision` simulation.",
    "feat.5.title": "Language and direction",
    "feat.5.desc": "Selected CLDR integer cardinal families share rules across regions. Core supports `RTL` mirroring. Some runtime paths still default to LTR.",
    "feat.6.title": "Audited Safety & Contract Gates",
    "feat.6.desc": "The panic guard audits library calls to `.unwrap()`, `.expect()`, `assert!()` and `panic!()`. Only the window crate permits audited unsafe blocks.",
    "arch.title": "Five layers, nine crates",
    "arch.subtitle": "Select a crate to see its dependencies, features and path configuration. The headless runtime keeps GPU and window dependencies out of `meneau-ui`.",
    "arch.defaults": "Default features",
    "arch.optin": "Opt-in features",
    "arch.deps": "Workspace dependencies (? optional)",
    "platforms.title": "Desktop verification",
    "platforms.subtitle": "Windows x64 DX12 readback on an RTX 5080 is VERIFIED-HARDWARE and CPU rendering is VERIFIED-SOFTWARE. Interactive desktop checks (Native Smoke, DWM resize, tray, screen reader, device removal, IME and cadence) remain pending. macOS, Linux X11, Linux Wayland and Windows/Linux ARM64 remain experimental.",
    "platforms.cap": "Capability",
    "platforms.gpu": "Window & GPU",
    "platforms.clip": "Clipboard (Text / RGBA / Files)",
    "platforms.dialog": "File Dialogs",
    "platforms.reveal": "Reveal File",
    "platforms.tray": "System Tray",
    "platforms.locale": "System Locale",
    "footer.tag": "Dual-licensed MIT OR Apache-2.0",
    "footer.docs": "Documentation",
    "footer.gov": "Governance",
    "footer.contrib": "Contributing",
    "footer.sec": "Security",
    "footer.disc": "Discussions",
    "common.copy": "Copy",
    "common.copied": "Copied",
    "aria0": "Meneau Home",
    "aria1": "Primary",
    "aria2": "Switch language",
    "aria3": "Cycle theme (Dark, Light, High Contrast)",
    "aria4": "Cargo dependency snippet",
    "aria5": "CPU gallery",
    "aria6": "Code examples",
    "aria7": "Workspace crates",
    "tag0": "01 · REACTIVITY",
    "tag1": "02 · RENDERING",
    "tag2": "03 · LAYOUT & TEXT",
    "tag3": "04 · ACCESSIBILITY",
    "tag4": "05 · GLOBALIZATION",
    "tag5": "06 · ENGINEERING",
    "tier0": "Facade · Application · WindowHost",
    "tier1": "Runtime · Widgets · Keymaps",
    "tier2": "winit · wgpu Surface · AccessKit",
    "tier3": "wgpu + CPU",
    "tier4": "WCAG Tokens",
    "tier5": "Shaping · Wrap",
    "tier6": "CLDR · Locales",
    "tier7": "Taffy Layout · Scene · A11y",
    "tier8": "Defaults · Paths · TOML",
    "status0": "Native",
    "status1": "Explorer request",
    "status2": "Finder request",
    "status3": "Open parent directory",
    "status4": "Native icon and menu",
    "status5": "Unsupported",
    "status6": "POSIX environment",
    "status7": "XDG Desktop Portal",
    "menu": "Menu",
    "gallery": "Notebook · CPU rendering",
    "source": "Source",
    "darkAlt": "Dark notebook with switches, progress and an editor",
    "lightAlt": "Light notebook with switches, progress and an editor",
    "title": "Meneau 0.3.0 candidate · Verifiable Native UI for Rust Desktop Apps",
    "description": "Build complex multi-pane desktop apps, editors, and custom graphics or canvas surfaces in Rust—with read-only views, explicit Signal to PaintSlotId updates, FrameReport diagnostics, and native semantic automation.",
    "reports": "Test evidence and hardware checklist",
    "manifest": "Version manifest",
    "arch.external": "External dependencies (all targets)",
    "common.failed": "Select and copy manually",
    "nav.bench": "Benchmarks",
    "nav.demos": "Demos",
    "release": "0.3.0 unreleased candidate · Public release `NO-GO`. Platform verification and publication checks remain open.",
    "demo.title": "Inspect a frame, an edit and a test failure",
    "demo.about": "Run the examples from the workspace root. Open a capture at full resolution to inspect the actual output.",
    "inspector.alt": "Inspector overlay with a highlighted paint slot and 30 frames of history",
    "inspector.title": "10,000 nodes · F12 Inspector",
    "inspector.body": "Press `F10` to change a color through a `Memo`. With `F12` open, pin a frame with Enter and compare the next one with →. Check damage, scene copies and layout passes. `F11` changes width and triggers `LayoutChanged`.",
    "document.alt": "Two document projections after Chinese input and formatting",
    "document.title": "100,000 lines · Two views",
    "document.body": "Scroll each pane independently. The app owns CRLF storage, revisions and undo. `ControlledTextArea` submits an `EditRequest` for Chinese IME input. Run with `--verify-json` to check stale edits and projected reads.",
    "automation.alt": "TestSession raster after IME and button activation",
    "automation.title": "Semantic automation · HTML diff",
    "automation.body": "The opt-in `automation` bridge drives `TestSession` over private stdio. Locate the editor, commit 中文, click Increment, then assert text and frame counters. The PNG uses deterministic glyph masks. Separate snapshot tests isolate pixel and semantic changes.",
    "diff.baseline": "Baseline",
    "diff.actual": "Actual",
    "diff.heatmap": "Pixel heatmap",
    "diff.pixel": "Pixel-only report",
    "diff.semantic": "Semantic-only report",
    "diff.evidence": "Capture metadata",
    "bench.title": "Reproduce local benchmarks",
    "bench.body": "Run the Criterion layout suite and the interactive `frame_gate` probe from the workspace root to measure your own host.",
    "bench.protocol": "Verification commands and interpretation"
  },
  "zh": {
    "skip": "跳到正文内容",
    "nav.examples": "代码示例",
    "nav.architecture": "架构分层",
    "nav.platforms": "平台支持",
    "nav.docs": "文档中心",
    "hero.eyebrow": "未发布候选版 · Rust 1.89+ · MIT OR Apache-2.0",
    "hero.title1": "可验证增量式",
    "hero.title2": "Rust 原生桌面 UI",
    "hero.lead": "用 Rust 构建复杂多面板桌面应用、代码编辑器与自定义图形/画布/3D 视口。只读视图、显式 `Signal` 到 `PaintSlotId` 增量更新、每帧 `FrameReport` 验证与原生语义自动化。",
    "hero.ctaStart": "快速开始",
    "hero.ctaDocs": "查看演示",
    "hero.ctaRepo": "查看 GitHub",
    "code.title": "从窗口到像素测试",
    "code.subtitle": "用只读 `View` 描述窗口，通过动作更新模型，并用 CPU 渲染后端校验像素。",
    "code.tabHello": "最小窗口",
    "code.tabSignal": "计数器动作",
    "code.tabAsync": "前台任务",
    "code.tabHeadless": "无头 CPU 测试",
    "features.title": "框架能力",
    "features.subtitle": "视图、布局和渲染如何协作。",
    "feat.1.title": "Entity + Signal 双层反应式模型",
    "feat.1.desc": "用 `Entity<T>` 管理视图状态，将 `Signal<T>` 或只读 `Memo<T>` 绑定到绘制槽，用 `WeakEntity` 保存反向引用。",
    "feat.2.title": "wgpu GPU + 确定性 CPU 双后端",
    "feat.2.desc": "黄金测试对指定场景逐个 RGB 通道比较 GPU 和 CPU 输出，容差为 1 LSB，包含四档缩放的深浅主题帧。",
    "feat.3.title": "保留式 Taffy 布局与场景内文本",
    "feat.3.desc": "支持 Flexbox 和 Grid 布局、`cosmic-text` 排版、`swash` 光栅化与 `ControlledTextArea` 的版本校验。",
    "feat.4.title": "开箱即用的无障碍与 WCAG 主题",
    "feat.4.desc": "查看 `AccessKit` 增量更新，用对比度测试和 `ColorVision` 模拟检查主题颜色。",
    "feat.5.title": "语言与书写方向",
    "feat.5.desc": "仅近似支持部分 CLDR 整数基数复数规则，同一主语言下不区分地区。核心支持 `RTL` 镜像，部分运行时路径仍默认 LTR。",
    "feat.6.title": "严格安全边界与自动化门禁",
    "feat.6.desc": "库代码会检查 `.unwrap()`、`.expect()`、`assert!()` 和 `panic!()`。仅窗口 crate 允许经审计的 unsafe 块。",
    "arch.title": "五层架构，九个 crate",
    "arch.subtitle": "选择一个 crate 查看依赖、特性及路径配置。无窗口运行时 `meneau-ui` 不依赖 GPU 或窗口层。",
    "arch.defaults": "默认特性",
    "arch.optin": "可选特性",
    "arch.deps": "内部依赖（? 表示可选）",
    "platforms.title": "桌面平台验证",
    "platforms.subtitle": "Windows x64 的 RTX 5080 已通过 DX12 回读验证（VERIFIED-HARDWARE），CPU 渲染为 VERIFIED-SOFTWARE。交互式桌面验证（Native Smoke、DWM 缩放、托盘、读屏、设备移除、IME 与帧节奏）仍待采集。macOS、Linux X11、Linux Wayland 和 Windows/Linux ARM64 均为实验性平台。",
    "platforms.cap": "桌面能力",
    "platforms.gpu": "窗口与 GPU 渲染",
    "platforms.clip": "系统剪贴板（文本/图像/文件）",
    "platforms.dialog": "系统文件对话框",
    "platforms.reveal": "文件管理器定位",
    "platforms.tray": "系统托盘",
    "platforms.locale": "系统语言检测",
    "footer.tag": "MIT OR Apache-2.0 双许可开源",
    "footer.docs": "文档中心",
    "footer.gov": "项目治理",
    "footer.contrib": "贡献指南",
    "footer.sec": "安全策略",
    "footer.disc": "社区讨论",
    "common.copy": "复制",
    "common.copied": "已复制",
    "aria0": "Meneau 主页",
    "aria1": "主导航",
    "aria2": "切换语言",
    "aria3": "切换深色、浅色和高对比度主题",
    "aria4": "Cargo 依赖配置",
    "aria5": "CPU 渲染图",
    "aria6": "代码示例",
    "aria7": "工作区组件",
    "tag0": "01 · 响应式",
    "tag1": "02 · 渲染",
    "tag2": "03 · 布局与文本",
    "tag3": "04 · 无障碍",
    "tag4": "05 · 国际化",
    "tag5": "06 · 工程",
    "tier0": "门面 · 应用 · 窗口宿主",
    "tier1": "运行时 · 控件 · 快捷键",
    "tier2": "winit · wgpu 表面 · 无障碍",
    "tier3": "wgpu 与 CPU",
    "tier4": "WCAG 语义色",
    "tier5": "排版 · 换行",
    "tier6": "复数 · 区域设置",
    "tier7": "布局 · 场景 · 无障碍",
    "tier8": "默认值 · 路径 · TOML",
    "status0": "原生",
    "status1": "请求 Explorer 定位",
    "status2": "请求 Finder 定位",
    "status3": "打开父目录",
    "status4": "原生图标与菜单",
    "status5": "暂不支持",
    "status6": "POSIX 环境变量",
    "status7": "XDG 桌面门户",
    "menu": "菜单",
    "gallery": "笔记本 · CPU 渲染",
    "source": "示例源码",
    "darkAlt": "深色笔记本，含开关、进度条和文本编辑器",
    "lightAlt": "浅色笔记本，含开关、进度条和文本编辑器",
    "title": "Meneau 0.3.0 候选版 · 可验证增量式 Rust 原生桌面 UI",
    "description": "用 Rust 构建复杂多面板桌面应用、代码编辑器与自定义图形/画布/3D 视口。只读视图、显式 Signal 到 PaintSlotId 增量更新、每帧 FrameReport 验证与原生语义自动化。",
    "reports": "测试证据与实机验收清单",
    "manifest": "版本清单",
    "arch.external": "外部依赖（含各平台）",
    "common.failed": "请选中文本手动复制",
    "nav.bench": "基准",
    "nav.demos": "演示",
    "release": "0.3.0 未发布候选版 · 公开发布 `NO-GO`。平台实机验证与发布检查仍待完成。",
    "demo.title": "检查一帧渲染、一次编辑和一份失败报告",
    "demo.about": "在工作区根目录运行示例。点击截图可查看原尺寸输出。",
    "inspector.alt": "检查器覆盖层显示高亮绘制槽和 30 帧历史",
    "inspector.title": "10,000 个布局节点 · F12 检查器",
    "inspector.body": "按 `F10` 通过 `Memo` 更新颜色。用 `F12` 打开检查器，按 Enter 固定一帧，再按 → 比较下一帧。检查损伤区域、场景复制和布局次数。按 `F11` 改变宽度以触发 `LayoutChanged`。",
    "document.alt": "中文输入和格式化后的两个独立文档投影",
    "document.title": "100,000 行 · 双视图",
    "document.body": "两个视图可独立滚动。应用管理 CRLF 存储、版本和撤销记录。`ControlledTextArea` 通过 `EditRequest` 提交中文输入。追加 `--verify-json` 检查过期编辑与投影读取量。",
    "automation.alt": "输入法提交及按钮激活后的 TestSession 图像",
    "automation.title": "语义自动化 · HTML 差异报告",
    "automation.body": "显式启用 `automation` 后，私有标准输入输出管道驱动 `TestSession` 查找编辑框、提交“中文”、点击计数按钮，并断言文本和帧计数。PNG 使用确定性字形掩码。独立快照测试分别展示像素和语义变化。",
    "diff.baseline": "基准图",
    "diff.actual": "实际图",
    "diff.heatmap": "像素热图",
    "diff.pixel": "仅像素变化报告",
    "diff.semantic": "仅语义变化报告",
    "diff.evidence": "采集元数据",
    "bench.title": "复现本地基准测试",
    "bench.body": "在工作区根目录运行 Criterion 布局基准与交互式 `frame_gate` 探测，在本机复现测量结果。",
    "bench.protocol": "验证命令与结果解读"
  }
};

const CODE = {
  hello: document.getElementById("code-output").textContent,
  signal: `use meneau::prelude::*;

struct Counter {
    count: u32,
}

impl View for Counter {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let tint = match self.count % 2 {
            0 => Color::rgb(34, 67, 144),
            _ => Color::rgb(18, 104, 85),
        };
        div()
            .size_full()
            .bg(tint)
            .items_center()
            .justify_center()
            .on_activate(ui.action(|model, tx| {
                model.count = model.count.wrapping_add(1);
                tx.notify();
            }))
            .child(text(format!("Clicks: {}", self.count)).color(Color::WHITE))
            .into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new().run_view(|_, app| app.new_entity(|_| Counter { count: 0 }))
}`,
  headless: `use meneau_core::{Color, Rect, Scene, SceneCommand};
use meneau_render::CpuRenderer;
use meneau_text::CosmicTextEngine;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut scene = Scene::new();
    for (x, width, color) in [
        (0., 64., Color::rgb(20, 22, 27)),
        (16., 32., Color::rgb(48, 108, 220)),
    ] {
        scene.push(SceneCommand::FillRect {
            rect: Rect::new(x, 0., width, 32.),
            color,
            radius: [0.; 2],
        });
    }
    let mut cpu = CpuRenderer::new(64, 32)?;
    let image = cpu.render(&scene, &mut CosmicTextEngine::new())?;
    assert_eq!(image.pixel(32, 16), Some([48, 108, 220, 255]));
    assert_eq!(image.pixel(8, 16), Some([20, 22, 27, 255]));
    Ok(())
}`,
  async: `use meneau::prelude::*;

struct Status {
    label: Signal<SharedString>,
    _task: Task<()>,
}

impl View for Status {
    fn view(&self, _: &Ui<Self>) -> Node {
        div().p(24.).child(text(self.label.clone())).into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new().run_view(|_, app| {
        let label = app.signal(SharedString::from("Starting"));
        let output = label.clone();
        let wake = app.wake_handle();
        let task = app.spawn_local(TaskScope::App, async move {
            let status = wake.post(TaskScope::App, Delivery::Latest(WakeKey(1)), None, move |cx| {
                output.set(SharedString::from("Ready"), cx);
            });
            if let Err(error) = status { eprintln!("Status update failed: {error}"); }
        });
        app.new_entity(|_| Status { label, _task: task })
    })
}`,
};

const captions = {
  hello: ["Minimal desktop window with Application + View", "用 Application 和 View 启动桌面窗口"],
  signal: ["Click to update the count and background color", "点击更新计数和背景色"],
  async: ["The Status view owns the foreground task", "由 Status 视图持有前台任务"],
  headless: ["Run the CPU pixel test", "运行纯 CPU 像素测试"],
};
const themes = {
  dark: ["Dark", "深色"], light: ["Light", "浅色"], "high-contrast": ["High Contrast", "高对比度"],
};
const byId = id => document.getElementById(id);
const all = selector => [...document.querySelectorAll(selector)];
const tabs = all(".tab-btn");
const nodes = all(".crate-node");
const menu = byId("menu-toggle");
const pending = new WeakMap();

function preference(key, value) {
  try {
    if (value === undefined) return localStorage.getItem(key);
    localStorage.setItem(key, value);
  } catch {
    // Privacy settings can disable both the getter and storage operations.
  }
}

let lang = (preference("meneau-lang") || navigator.language || "en").startsWith("zh") ? "zh" : "en";
let theme = preference("meneau-theme");
if (!Object.hasOwn(themes, theme)) theme = window.matchMedia?.("(prefers-color-scheme: light)").matches ? "light" : "dark";
let currentTab = "hello";
let currentCrate = "meneau";

// Only two inline tokens are supported. All content is inserted as text.
function richText(node, value) {
  const parts = value.split(/(`[^`]+`|\*\*[^*]+\*\*)/g);
  node.replaceChildren(...parts.map((part, i) => {
    if (i % 2 === 0) return document.createTextNode(part);
    const code = part.startsWith("`");
    const inline = document.createElement(code ? "code" : "strong");
    inline.textContent = code ? part.slice(1, -1) : part.slice(2, -2);
    return inline;
  }));
}

function resetCopy(button) {
  pending.delete(button);
  button.textContent = I18N[lang]["common.copy"];
}

function renderTab(name) {
  currentTab = name;
  resetCopy(byId("copy-code"));
  for (const tab of tabs) {
    const active = tab.dataset.tab === name;
    tab.tabIndex = active ? 0 : -1;
    tab.setAttribute("aria-selected", String(active));
    tab.classList.toggle("active", active);
    if (active) byId("example-panel").setAttribute("aria-labelledby", tab.id);
  }
  byId("code-output").textContent = CODE[name];
  byId("code-caption").textContent = captions[name][Number(lang === "zh")];
  byId("cpu-command").hidden = name !== "headless";
}

function renderCrate(name) {
  currentCrate = name;
  const info = CRATES[name];
  for (const node of nodes) {
    const active = node.dataset.crate === name;
    node.setAttribute("aria-pressed", String(active));
    node.classList.toggle("active", active);
  }
  byId("crate-name").textContent = name;
  byId("crate-desc").textContent = info.desc[lang];
  byId("crate-safety").classList.toggle("warn", info.warn);
  for (const field of ["defaults", "optin", "safety", "snippet", "deps", "external"]) {
    const value = info[field];
    byId("crate-" + field).textContent = Array.isArray(value) ? value.join(", ") || "—" : value;
  }
}

function renderTheme() {
  document.documentElement.dataset.theme = theme;
  byId("theme-toggle").textContent = themes[theme][Number(lang === "zh")];
}

function renderLanguage() {
  const dict = I18N[lang];
  document.documentElement.lang = lang === "zh" ? "zh-CN" : "en";
  const docs = "docs/" + document.documentElement.lang + "/";
  byId("docs-top").setAttribute("href", docs + "index.html");
  byId("docs-footer").setAttribute("href", docs + "index.html");
  byId("docs-start").setAttribute("href", docs + "guide/getting-started.html");
  document.title = dict.title;
  for (const node of all("[data-i18n]")) richText(node, dict[node.dataset.i18n]);
  for (const node of all("[data-aria]")) node.setAttribute("aria-label", dict[node.dataset.aria]);
  for (const node of all("[data-alt]")) node.alt = dict[node.dataset.alt];
  for (const node of all('meta[name="description"],meta[property="og:description"]')) node.content = dict.description;
  for (const node of all('meta[property="og:title"]')) node.content = dict.title;
  byId("lang-toggle").textContent = lang === "zh" ? "EN" : "中文";
  resetCopy(byId("copy-install"));
  renderTheme();
  renderTab(currentTab);
  renderCrate(currentCrate);
}

async function copy(button, source) {
  const token = {};
  pending.set(button, token);
  let result = "common.copied";
  try {
    await navigator.clipboard.writeText(source.textContent);
  } catch {
    if (pending.get(button) !== token) return;
    result = "common.failed";
    window.getSelection?.()?.selectAllChildren(source);
  }
  if (pending.get(button) !== token) return;
  button.textContent = I18N[lang][result];
  setTimeout(() => {
    if (pending.get(button) === token) resetCopy(button);
  }, result === "common.failed" ? 4500 : 1500);
}

tabs.forEach((tab, index) => {
  tab.addEventListener("click", () => renderTab(tab.dataset.tab));
  tab.addEventListener("keydown", event => {
    const target = { ArrowLeft: index - 1, ArrowRight: index + 1, Home: 0, End: tabs.length - 1 };
    if (!Object.hasOwn(target, event.key)) return;
    event.preventDefault();
    const next = tabs[(target[event.key] + tabs.length) % tabs.length];
    renderTab(next.dataset.tab);
    next.focus();
  });
});
for (const node of nodes) node.addEventListener("click", () => renderCrate(node.dataset.crate));
byId("copy-install").addEventListener("click", e => copy(e.currentTarget, byId("install")));
byId("copy-code").addEventListener("click", e => copy(e.currentTarget, byId("code-output")));
byId("lang-toggle").addEventListener("click", () => {
  lang = lang === "en" ? "zh" : "en";
  preference("meneau-lang", lang);
  renderLanguage();
});
byId("theme-toggle").addEventListener("click", () => {
  const names = Object.keys(themes);
  theme = names[(names.indexOf(theme) + 1) % names.length];
  preference("meneau-theme", theme);
  renderTheme();
});

function expand(open) {
  menu.setAttribute("aria-expanded", String(open));
  byId("primary").classList.toggle("open", open);
}
menu.addEventListener("click", () => {
  const opening = menu.getAttribute("aria-expanded") !== "true";
  expand(opening);
  if (opening) byId("primary").querySelector("a").focus();
});
byId("primary").addEventListener("click", () => expand(false));
document.addEventListener("keydown", event => {
  if (event.key === "Escape" && menu.getAttribute("aria-expanded") === "true") {
    expand(false);
    menu.focus();
  }
});
renderLanguage();
document.documentElement.classList.add("js");

// Apply changes made on a documentation page, including a return from the back/forward cache.
function syncPreferences() {
  const selectedTheme = preference("meneau-theme");
  if (Object.hasOwn(themes, selectedTheme) && theme !== selectedTheme) {
    theme = selectedTheme;
    renderTheme();
  }
  const selectedLang = preference("meneau-lang");
  if ((selectedLang === "zh" || selectedLang === "en") && lang !== selectedLang) {
    lang = selectedLang;
    renderLanguage();
  }
}
window.addEventListener?.("storage", syncPreferences);
window.addEventListener?.("pageshow", syncPreferences);
