# MN-0013　绘制、几何观察与有状态表面

**状态**　已接受（Accepted）　·　2026-12-22　·　[0.3.0 M1](../spec/0.3.0-spec.md)

**背景**　[MN-0008](0008-presentation.md) 的 Scene 和现有输入树要同时支持简单图标、布局反馈和带输入法的资源视图。

**决定**　canvas 用逻辑坐标和受限 Painter 记录绘制。observe_bounds 复用子节点布局，采集最终矩形、裁剪、比例和直接子矩形。layout_anchor 提供零尺寸位置。窗口按挂载代次、稳定键和种类去重。仅在 render_root 成功、归还布局引擎并完成 retained 决策后按顺序投递观察事务。失败帧和纯重绘均不投递。

Surface 状态按窗口、owner 代次、键与具体类型复用。prepaint 先 prepare 再局部记录 draw，均成功才发布区域、焦点、IME 客户端及语义。paint 经 Scene 资源接口提交。失败留诊断，卸载释放状态。捕获、裁剪与语义动作复用既有输入树。业务资源、快捷键与产品策略由应用持有。

**事件预算**　仅批准 [0.3.0 事件基线](../baselines/0.3.0/domain-purity.json) 中的 SurfaceEvent 与 HitRegion，后者仅有 new、focus、cursor、on_input、accessibility，且不允许任何产品域 helper。

**验证**　canvas_contract、bounds_observation、layout_anchor、surface 系列及独立消费者检查资源、失败恢复、IME、命中与像素。
