# RFC-0404：`meneau-render` 合成器协议、`GpuViewport` 插件接口与 `vello_cpu`

- **所属文档集**：[Meneau 0.4.0 RFC 总纲](README.md)
- **对应 Crate**：`meneau-render`（Layer 2，`#![forbid(unsafe_code)]`，禁止依赖任何具体 Widget）
- **核心目标**：以 `kurbo` / `peniko` / `color` 统一 2D 词汇层，保留并强化已验证的自研 `wgpu` 增量合成器，新增第一公民 **`GpuViewport` 离屏纹理合成协议**服务 3D/图像插件，并用 **`vello_cpu 0.5`** 替代手写软件光栅器。

---

## 1. 统一 2D 词汇与后端中立 `Scene` 协议

1. **词汇标准化**：在 `meneau-core` / `meneau-render` 中对接 `kurbo 0.13`（路径曲线 `BezPath`、变换 `Affine`、几何原语）、`peniko 0.6`（渐变、填充规则、混合模式、画刷）与 `color 0.3`（sRGB / Linear sRGB / Oklab / Display-P3 广色域基础），与 Rust 2D 图形生态保持零转换成本互操作。
2. **矢量路径下沉**：彻底移除 `0.3.1` 中在 UI runtime 里提前用 `zeno` 栅格化路径为 `ImageData` 的设计（原 [path/raster.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/path/raster.rs)）。路径绘制统一作为后端中立的 `SceneCommand::FillPath` / `SceneCommand::StrokePath` 进入 `Scene`，由渲染后端决定最优栅格化与缓存策略。
3. **新增合成命令**：在 `Scene` 中增加 `SceneCommand::ViewportTexture`，用于将外部 `GpuViewport` 产出的离屏纹理按指定圆角、裁剪、透明度与变换合入主场景。

---

## 2. 自研 `wgpu` 增量合成器架构（为什么不全面切向 `anyrender` / `vello_gpu`）

经实查与基准风险评估，`0.4.0` **保留并升级** [gpu/mod.rs](../../../crates/meneau-render/src/gpu/mod.rs#L44) 与 [gpu/encode.rs](../../../crates/meneau-render/src/gpu/encode.rs#L94) 的自研 `wgpu` 合成器，不全面迁移到 `anyrender + vello_gpu`：

- `anyrender 0.16` 仅覆盖 2D Canvas 绘制抽象，不涵盖窗口呈现、跨窗口共享 GPU Device、自定义 3D 插件纹理合成、MSAA 与提交基线级 `Damage` 确认；
- `vello_gpu 0.5.0` 上游文档明确存在部分未实现且可能 panic 的遮罩、复杂滤镜和混合路径，且字形缓存仍属实验性。

### 合成器分层管线

```mermaid
flowchart TD
    Scene["Meneau Scene (带 PaintSlotId 与增量 Damage)"]
    subgraph GPU["GPU 合成路径 (wgpu 31)"]
        G1["基础 UI 图元: Rect / Rounded / Shadow / Gradient / Image / Glyph Atlas"]
        G2["多层透明组 / Clip / Blend / MSAA"]
        G3["GpuViewport 离屏纹理采样合成"]
        G4["可选矢量光栅缓存 (静态图标图集 + 动态矢量后端基准选型)"]
    end
    subgraph CPU["CPU 参照与纯软件路径"]
        C1["vello_cpu 0.5 (SIMD Sparse Strips 多线程光栅器)"]
    end

    Scene --> G1 & G2 & G3 & G4
    Scene --> C1
```

### 矢量渲染升级策略（以数据拍板，不凭热度替换）

1. **立即落地**：将 `meneau-render` 的 `software` 特性后端逐步切换至 **`vello_cpu 0.5`**，消除手写软件光栅器的长期维护负担，并直接支撑 L3 确定性像素回归测试、离线导出与无 GPU 环境（配合 `softbuffer`）。
2. **GPU 矢量准入评测**：提取相同复杂矢量/工程图/SVG 场景，对比（a）现有路径位图缓存管线、（b）`vello_gpu` 子区域离屏后端、（c）Compute `vello` 的 **P95/P99 帧时间、CPU 预处理耗时、显存占用、纹理上传字节数与跨后端像素一致性**，达标后再决定 GPU 矢量默认后端。

---

## 3. 第一公民 `GpuViewport` 扩展协议（3D / 图像插件 / 终端视口）

`0.3.1` 的 [surface.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/surface.rs#L16) 仍是基于 2D 命令流的叶节点，无法满足原生 3D 渲染器或 GPU 图像处理管线的直接 `wgpu` 编码需求。`0.4.0` 提供独立低层扩展接口 **`GpuViewport`**：

```rust
pub struct ViewportTarget<'a> {
    pub texture_view: &'a wgpu::TextureView,
    pub format: wgpu::TextureFormat,
    pub physical_size: (u32, u32),
    pub scale_factor: f32,
    pub color_space: ColorSpace,
    pub generation: DeviceGeneration,
}

pub struct ViewportPrepareContext<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub generation: DeviceGeneration,
    pub physical_size: (u32, u32),
    pub scale_factor: f32,
    pub logical_bounds: Rect,
}

pub trait GpuViewport: 'static {
    /// 资源准备（仅在尺寸/缩放/设备代际或插件状态变更时调用）
    fn prepare(&mut self, cx: &ViewportPrepareContext<'_>);

    /// 向框架分配的离屏目标纹理编码自定义 GPU Pass（不接触窗口 Swapchain）
    fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: ViewportTarget<'_>,
    );

    /// 共享 GPU 设备丢失时立即释放所有旧代际 GPU 句柄（Buffer/Texture/Pipeline）
    fn device_lost(&mut self);

    /// 新代际设备就绪后重建 GPU 资源
    fn device_restored(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, generation: DeviceGeneration);
}
```

### 默认离屏纹理 + 合成器模型

```text
Plugin wgpu Commands → Offscreen Viewport Texture → Meneau Compositor (圆角/裁剪/透明度/DPI)
                                                              ↓
                                              Popup / Overlay / Menu / IME / Tooltip
                                                              ↓
                                                       Window Swapchain
```

### 硬性契约与背压规则

1. **Swapchain 隔离**：视口插件永远不直接获取窗口 Swapchain，也不允许自行决定整窗何时 `present()`；
2. **零应用 View 重建**：插件通过 `ViewportHandle::request_frame()` 仅置位所属节点的 `DirtyFlags::VIEWPORT_FRAME`，本帧**应用层 View 调用次数严格为 0**；
3. **帧队列与输入队列分离**：
   - 高频画面刷新请求采用**有界队列 + 合并过时帧**（始终保留最新状态，防止慢 GPU 堆积延迟）；
   - 键盘、按键与领域编辑事件走**严格有序队列**，绝不套用丢帧合并策略；
4. **完整逆变换与 Capture**：内核负责把屏幕指针坐标精确逆变换（含 DPI、滚动偏移、父级变换）为 `GpuViewport` 元素局部坐标，并统一管理 Pointer Capture 的开始、释放、失焦与窗口销毁取消；
5. **跨窗口共享设备与分代恢复**：沿用并泛化 `0.3.1` 的 [DeviceGeneration](../../../crates/meneau-window/src/app.rs#L91) 机制——所有窗口与全部 `GpuViewport` 共享同一 `wgpu::Device`；设备丢失时暂停全部视口提交并回调 `device_lost()`，新设备就绪后先回调 `device_restored()` 重建资源再恢复合成，应用数据与文档状态零丢失。

---

## 4. 插件边界声明（0.4.0 vs 1.0）

- **`0.4.0` 明确支持**：受信任、**静态链接的 Rust 扩展插件**（实现 `GpuViewport` 或区域投影组件，与主程序同编译器同 `wgpu` 版本编译）。
- **`0.4.0` 明确拒绝**：不承诺任意外部 Rust 动态库（`cdylib`）之间直接共享 `wgpu::Device` / `wgpu::TextureView` 的长期二进制 ABI 兼容性。跨进程或独立动态库插件（共享显存句柄 / 版本化 C ABI 或 IPC）留待 `1.0` 之后按实际需求单独制定规范。
