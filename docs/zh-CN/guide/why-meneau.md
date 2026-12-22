# 为什么选 Meneau

想象你正在分栏编辑器中输入。两个面板显示同一文件，滚动位置各异。索引期间状态灯还会变色。哪些变化需要新文档快照？哪些必须重新布局？在 Meneau 中，你可以通过数据模型明确这些决定。

<!-- anchor: ownership -->
## 每个事实只存一份

应用保存文本、修订号和撤销历史。每个面板保存自己的焦点与选区。状态由共享修订号推导。下面的例子无需显示器，关闭默认 Feature 后，`meneau::prelude` 仍提供构建依赖图所需的全部类型。

<!-- example: why-dirty; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let revision = app.signal(7_u64);
    let saved = app.signal(7_u64);
    let dirty = app.memo({
        let current = revision.clone();
        let disk = saved.clone();
        move |cx| current.get(cx) != disk.get(cx)
    });
    assert_eq!(dirty.get(&app), Some(false));
    revision.set(8, &mut app);
    assert_eq!(dirty.get(&app), Some(true));
    saved.set(8, &mut app);
    assert_eq!(dirty.get(&app), Some(false));
}
```

闭包持有句柄，每次读取都使用当前应用上下文，结果会跟随编辑和保存变化。异步保存时要记录送去写盘的修订号。若修订 8 尚未保存完毕就出现了修订 9，未保存标记应保持点亮。

<!-- anchor: tradeoffs -->
## 迁移前做一次小实验

- 面对大文档，在 CRLF 边界两侧测试两个[投影](../advanced/controlled-document.md)，预留实现快照和编辑协议的成本。
- 面对仪表盘，直接绑定背景，测量[仅绘制更新](../cookbook/paint-only.md)。改变宽度仍可能影响所有兄弟节点。
- 在 CI 中用固定字体测试[软件渲染](../advanced/testing.md)，并在目标系统上实测原生焦点、输入法和 GPU 呈现。

> [!WARNING]
> 原生宿主面向桌面应用。无窗口快照通过无法证明平台或版本已满足发布要求。做部署承诺前请查看[平台矩阵](../../verification/0.3.0-matrix.md)。
