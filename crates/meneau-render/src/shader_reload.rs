//! A standalone fullscreen shader. Built-in scene pipelines never depend on it.

use super::{GpuRenderer, Image, RenderError, Renderer, TARGET_FORMAT, create_target, read_back};
use std::sync::Arc;

/// A particular window device incarnation. Clones refer to the same incarnation.
#[derive(Clone, Debug)]
pub struct ShaderDevice {
    device: wgpu::Device,
    queue: wgpu::Queue,
    generation: u64,
}

impl ShaderDevice {
    /// Generation supplied by the window manager or offscreen host.
    pub fn generation(&self) -> u64 {
        self.generation
    }
}

impl GpuRenderer {
    /// Shares this renderer's device and queue with an independent shader slot.
    pub fn shader_device(&self, generation: u64) -> ShaderDevice {
        ShaderDevice {
            device: self.device().clone(),
            queue: self.queue().clone(),
            generation,
        }
    }
}

impl Renderer {
    /// Shares the offscreen device with custom shaders.
    pub fn shader_device(&self, generation: u64) -> ShaderDevice {
        self.gpu.shader_device(generation)
    }
}

/// An error raised without modifying the retained shader source.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ShaderError {
    /// The shader text failed validation.
    #[error("WGSL validation failed: {0}")]
    ShaderValidation(String),
    /// The entry points, bindings or target format are incompatible.
    #[error("custom pipeline creation failed: {0}")]
    PipelineCreation(String),
    /// The device has gone away or the candidate belongs to an earlier device.
    #[error("custom shader device unavailable or changed")]
    DeviceChanged,
    /// A newer request superseded this candidate.
    #[error("custom shader candidate superseded")]
    StaleCandidate,
    /// No pipeline has been installed yet.
    #[error("no active custom shader pipeline")]
    Empty,
    /// Failed to read the rendered pixels back.
    #[error(transparent)]
    Render(#[from] RenderError),
}

/// An owned compilation job. It can be moved off the UI thread.
pub struct ShaderRequest {
    ticket: Arc<()>,
    device: ShaderDevice,
    source: Arc<str>,
}

/// A validated pipeline, still invisible until installation on its owning slot.
pub struct ShaderCandidate {
    request: ShaderRequest,
    pipeline: wgpu::RenderPipeline,
}

impl ShaderRequest {
    /// Creates a candidate with explicit, empty binding layout and an RGBA8 output.
    /// The WGSL must provide `vs_main` and `fs_main` for one fullscreen triangle.
    pub async fn compile(self) -> Result<ShaderCandidate, ShaderError> {
        let device = &self.device.device;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("meneau custom WGSL"),
            source: wgpu::ShaderSource::Wgsl(self.source.as_ref().into()),
        });
        if let Some(error) = scope.pop().await {
            return Err(ShaderError::ShaderValidation(error.to_string()));
        }

        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("meneau custom shader layout"),
            bind_group_layouts: &[],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("meneau custom shader pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(TARGET_FORMAT.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        if let Some(error) = scope.pop().await {
            return Err(ShaderError::PipelineCreation(error.to_string()));
        }
        Ok(ShaderCandidate {
            request: self,
            pipeline,
        })
    }
}

/// An independent shader with last-known-good source retained through GPU loss.
#[derive(Default)]
pub struct ShaderSlot {
    device: Option<ShaderDevice>,
    ticket: Option<Arc<()>>,
    source: Option<Arc<str>>,
    pipeline: Option<wgpu::RenderPipeline>,
}

impl ShaderSlot {
    /// Creates an empty slot on an existing device.
    pub fn new(device: ShaderDevice) -> Self {
        Self {
            device: Some(device),
            ..Self::default()
        }
    }

    /// Revokes all old tickets, drops device resources and rebuilds the last
    /// successful source when a replacement device becomes available.
    pub fn set_device(&mut self, device: Option<ShaderDevice>) -> Result<(), ShaderError> {
        self.pipeline = None;
        self.ticket = None;
        self.device = device;
        if self.device.is_some()
            && let Some(source) = self.source.clone()
        {
            self.reload(source)?;
        }
        Ok(())
    }

    /// Reserves the latest request ticket before starting background work.
    pub fn request(&mut self, source: impl Into<Arc<str>>) -> Result<ShaderRequest, ShaderError> {
        let device = self.device.clone().ok_or(ShaderError::DeviceChanged)?;
        let ticket = Arc::new(());
        self.ticket = Some(ticket.clone());
        Ok(ShaderRequest {
            ticket,
            device,
            source: source.into(),
        })
    }

    /// Installs only a validated pipeline from this slot's newest request.
    pub fn install(&mut self, candidate: ShaderCandidate) -> Result<(), ShaderError> {
        let request = candidate.request;
        let current = self.device.as_ref().ok_or(ShaderError::DeviceChanged)?;
        if current.generation != request.device.generation
            || current.device != request.device.device
        {
            return Err(ShaderError::DeviceChanged);
        }
        if !self
            .ticket
            .as_ref()
            .is_some_and(|ticket| Arc::ptr_eq(ticket, &request.ticket))
        {
            return Err(ShaderError::StaleCandidate);
        }
        self.ticket = None;
        self.source = Some(request.source);
        self.pipeline = Some(candidate.pipeline);
        Ok(())
    }

    /// Compiles and installs on the calling thread, preserving the prior
    /// pipeline and source on validation or layout failure.
    pub fn reload(&mut self, source: impl Into<Arc<str>>) -> Result<(), ShaderError> {
        let request = self.request(source)?;
        self.install(pollster::block_on(request.compile())?)
    }

    /// Executes the installed shader into a separate RGBA8 target. Fragment
    /// colors use the same premultiplied output convention as scene pipelines.
    pub fn render(&self, width: u32, height: u32) -> Result<Image, ShaderError> {
        let gpu = self.device.as_ref().ok_or(ShaderError::DeviceChanged)?;
        let pipeline = self.pipeline.as_ref().ok_or(ShaderError::Empty)?;
        let limits = gpu.device.limits();
        let row = u64::from(width) * 4;
        let stride = row.next_multiple_of(u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT));
        if width == 0
            || height == 0
            || width.max(height) > limits.max_texture_dimension_2d
            || stride.saturating_mul(height.into())
                > limits.max_buffer_size.min(u64::from(u32::MAX))
        {
            return Err(RenderError::InvalidSize.into());
        }
        let (texture, view) = create_target(&gpu.device, width, height);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("meneau custom shader pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.draw(0..3, 0..1);
        }
        gpu.queue.submit(Some(encoder.finish()));
        Ok(read_back(&gpu.device, &gpu.queue, &texture, width, height)?)
    }
}
