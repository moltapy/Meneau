# Meneau Architecture Decision Records (ADRs)

> **0.3.0 未发布候选版**。0001–0010 记录历史设计，0011–0017 说明 0.3 的只读视图、增量帧和单轨迁移。早期文档中的宿主、任务和测试接口只适用于对应版本。早期归档审计与历史验收不能替代[当前候选的验证记录](../verification.md)。

> See the [architecture guide](../architecture.md) for the current implementation and the [migration guide](../migration-0.3.md) for removed APIs.

[0001 架构地基](0001-architecture-foundation.md) 是历史基线。下列决策按各篇历史关系修订相关条款。

以下决策已接受（Accepted）。各项验证进度单独记录，跨端发行仍需实机证据。

| 编号 | 决策 | 验收项 |
| --- | --- | --- |
| [MN-0002](0002-desktop-capabilities.md) | 同一份应用源码与桌面能力 | G04、G05、G06、G07、G02、G03 |
| [MN-0003](0003-application-host.md) | 唯一应用宿主和窗口生命周期 | G06、G07、G02、G03、G22、G36 |
| [MN-0004](0004-scheduler.md) | 主线程更新与绘制解耦 | G15、G17、G16、G37 |
| [MN-0005](0005-identity-invalidation.md) | 上下文身份、实体与分级失效 | G08、G17、G18、G19、G37 |
| [MN-0006](0006-input-focus-semantics.md) | 输入事务、指针所有权与语义树 | G09、G10、G11、G12 |
| [MN-0007](0007-units-and-text.md) | 强类型坐标与可复用文本布局 | G05、G13、G14、G24 |
| [MN-0008](0008-presentation.md) | 合成语义、损伤与设备恢复 | G19、G20、G21、G22、G37 |
| [MN-0009](0009-controlled-text.md) | 受控编辑控件与简单输入框分离 | G05、G10、G14、G23、G24 |
| [MN-0010](0010-distribution.md) | 门面、依赖裁剪与破坏性升级 | G02、G36、G38 |
| [MN-0011](0011-read-only-view.md) | 只读视图与显式适配 | M1 · C1 |
| [MN-0012](0012-action-transactions.md) | 动作与受限更新事务 | M1 · C1 |
| [MN-0013](0013-extension-tiers.md) | 绘制、几何观察与有状态表面 | M1 · C1 |
| [MN-0014](0014-facade-prelude.md) | 门面与显式导出 | M1 · C1 |
| [MN-0015](0015-incremental-core.md) | 增量帧、呈现确认与实时检查器 | M2 · C2、C3、C6 |
| [MN-0016](0016-single-track-cutover-and-controlled-document.md) | 单一视图模型、作用域任务与受控文档 | M3 · C1、C4、C5、M3-E01 |
| [MN-0017](0017-verification-automation-and-asset-reload.md) | 帧验证、语义自动化与资产热重载 | M3 · C5–C8 |
