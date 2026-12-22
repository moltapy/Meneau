# 无窗口测试与 HTML Diff

选能覆盖目标行为的最小测试边界。验证一个颜色时，绘制核心场景并采样像素。验证带操作、定时器或无障碍信息的视图时，挂载测试会话并比较已提交帧。

<!-- anchor: software -->
## 采样 CPU 帧

关闭默认项，开启 `software`，从 `meneau::render` 导入 `CpuRenderer`。[软件后端](../../../crates/meneau-render/src/software/mod.rs)每次绘制完整帧，直接根据 `Scene` 返回未预乘的像素。

<!-- example: advanced-cpu; profile: software -->
```rust
use meneau::{prelude::*, render::CpuRenderer};

fn main() {
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0., 0., 8., 8.),
        color: Color::BLACK,
        radius: [0.; 2],
    });
    let mut renderer = CpuRenderer::new(8, 8).unwrap();
    let image = renderer.render(&scene, &mut CosmicTextEngine::new()).unwrap();
    assert_eq!(image.pixel(4, 4), Some([0, 0, 0, 255]));
}
```

<!-- anchor: session -->
## 在 TestSession 中控制时间

本程序只需开启 `ui-testing`。`TestSession::new` 创建虚拟时钟，`mount` 提交初始帧。需要用共享存储构造根实体时改用 `open_view`。这里要验证的约束是时间前进后静态面板保持原样。

<!-- example: advanced-session; profile: testing -->
```rust
use meneau::{prelude::*, testing::TestSession};
use std::time::Duration;

struct Panel;
impl View for Panel {
    fn view(&self, _: &Ui<Self>) -> Node {
        div().size_full().bg(Color::BLACK).into_node()
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut session = TestSession::new()?;
    let id = session.mount(Panel)?;
    session.assert_frame_report(id, |frame| frame.views_rebuilt > 0)?;
    let before = session.snapshot(id)?;
    session.advance(Duration::from_secs(1));
    session.pump(id)?;
    session.run_until_idle(16)?;
    session.assert_snapshot(id, "still-panel", &before)?;
    assert_eq!(session.screenshot_png(id)?.as_slice(), before.png());
    Ok(())
}
```

`advance` 推进时钟，无需休眠。`pump` 请求呈现。`run_until_idle` 在步数上限内执行就绪任务，不会推进时间或完成后台工作。通过 `pending_background` 和 `complete_background(index)` 显式选择完成顺序，复现响应晚到。

<!-- anchor: diff -->
## 区分图像与语义变化

`snapshot` 读取最近一次呈现。`assert_visual_snapshot` 检查像素、尺寸和字体身份。`assert_semantic_snapshot` 单独检查语义。`assert_snapshot` 同时检查两者。比较失败后默认在 `target/meneau-reports` 下查找报告。

对照[仅像素差异报告](../../../site/assets/reports/pixel-only.html)和[仅语义差异报告](../../../site/assets/reports/semantic-only.html)。即使截图不变，按钮的无障碍名称也可能已经改变。测试[增量工作量](../cookbook/paint-only.md)时，请在下次呈现前调用 `assert_frame_report`。

> [!WARNING]
> 默认字形掩码便于重复比较。验证排版时通过 `TestOptions::fonts` 提供固定字体字节。平台输入法和 GPU 呈现仍需单独验证。
