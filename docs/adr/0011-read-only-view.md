# MN-0011　只读视图与显式适配

**状态**　已接受（Accepted）　·　2026-12-22　·　[0.3.0 M1](../spec/0.3.0-spec.md)

**背景**　[MN-0005](0005-identity-invalidation.md) 的实体租借适用于更新。若结构构建也租出根实体，借用模型和建立读依赖就会冲突。为全部 View 实现 RenderView 还会占用应用自己的实现空间。

**决定**　应用实现 `View::view(&self, ui: &Ui<Self>) -> Node`。Ui 只提供窗口快照、主题、焦点、借用的实体读取、Signal 和缓存 Memo 读取，以及 action 和 child 构造。IntoNode 消耗已有元素，子视图通过 `AnyView::from_view` 组合。Application 的 run_view、run_multi_view 与 TestSession 的 open_view 共用既有窗口生命周期。RenderView 仍可显式使用。

每次构建提交完整读取集合，包括空集合。窗口挂载代次和 owner SlotId 共同标识读者。仅跟踪成功的外部实体读取，重复读取合并，条件变化撤销旧边。源 notify 使读者结构失效，GC 和卸载清理双向索引。Memo 继续由写入端更新。

**取舍与验证**　M1 保留原有增量路径。M2 再统一依赖图和多窗口消费。用 view_contract 验证借用、子视图和退订，用 memo_paint_baseline 保护原路径。
