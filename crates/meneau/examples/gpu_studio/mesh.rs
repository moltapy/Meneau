use meneau::render::*;
#[derive(Default)]
pub struct Mesh {
    pipeline: Option<wgpu::RenderPipeline>,
    pub angle: f32,
    pub generation: Option<DeviceGeneration>,
    pub losses: usize,
    pub prepares: usize,
}
impl GpuViewport for Mesh {
    fn prepare(&mut self, cx: &ViewportPrepareContext<'_>) {
        self.prepares += 1;
        if self.generation != Some(cx.generation) {
            self.device_restored(cx.device, cx.queue, cx.generation)
        }
    }
    fn encode(
        &mut self,
        _: &wgpu::Device,
        _: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: ViewportTarget<'_>,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Grid mesh"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target.texture_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.06,
                        g: 0.11,
                        b: 0.16,
                        a: 1.,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        let Some(pipeline) = &self.pipeline else {
            return;
        };
        pass.set_pipeline(pipeline);
        let (w, h) = target.physical_size;
        let aspect = ((w as f32 / h as f32 * 1024.).round() as u32).clamp(1, 65535);
        let state = aspect * 8192 + (self.angle.rem_euclid(std::f32::consts::TAU) * 1000.) as u32;
        pass.draw(0..36, state..state + 1);
    }
    fn device_lost(&mut self) {
        self.pipeline = None;
        self.generation = None;
        self.losses += 1;
    }
    fn device_restored(
        &mut self,
        device: &wgpu::Device,
        _: &wgpu::Queue,
        generation: DeviceGeneration,
    ) {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Mesh"),
            source: wgpu::ShaderSource::Wgsl(include_str!("mesh.wgsl").into()),
        });
        self.pipeline = Some(
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("Mesh"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vertex"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    cull_mode: Some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fragment"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::TextureFormat::Rgba8Unorm.into())],
                }),
                multiview_mask: None,
                cache: None,
            }),
        );
        self.generation = Some(generation)
    }
}
