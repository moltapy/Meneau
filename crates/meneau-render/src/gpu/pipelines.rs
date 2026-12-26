//! wgpu pipeline setup, device initialization, resize, and glyph atlas growth.

use std::mem::size_of;
use std::num::NonZeroU64;

use meneau_core::{BlendMode, Rect};

use crate::RenderError;
use crate::atlas::GlyphAtlas;
use crate::clip::ClipStack;

use super::images::ImageIndex;
use super::instances::{
    GlyphInstance, GradientInstance, GradientStopRaw, ImageInstance, RectInstance, ShadowInstance,
};
use super::{GpuRenderer, INITIAL_INSTANCE_CAPACITY, UNIFORM_SIZE, create_instance_buffer};

/// Only these modes need fixed-function pipelines.
pub(super) const BLEND_MODES: [BlendMode; 3] =
    [BlendMode::Normal, BlendMode::Screen, BlendMode::PlusLighter];

/// The pipelines that draw one primitive.
///
/// The blend state is fixed in the pipeline, so every blend mode needs a
/// pipeline of its own.
pub(super) struct BlendPipelines {
    pipelines: [wgpu::RenderPipeline; BLEND_MODES.len()],
}

impl BlendPipelines {
    /// Returns the pipeline that draws with `mode`.
    pub(super) fn get(&self, mode: BlendMode) -> &wgpu::RenderPipeline {
        &self.pipelines[blend_index(mode)]
    }
}

/// Returns the index of a blend mode in the pipeline tables.
pub(super) fn blend_index(mode: BlendMode) -> usize {
    match mode {
        BlendMode::Normal => 0,
        BlendMode::Screen => 1,
        BlendMode::PlusLighter => 2,
        BlendMode::Multiply | BlendMode::Darken | BlendMode::Lighten => 0,
        _ => 0,
    }
}

/// Returns the fixed-function blend state of a mode.
///
/// The modes combine premultiplied colors, which is what the CPU backend
/// does as well, so both backends draw the same pixels.
pub(super) fn blend_state(mode: BlendMode) -> wgpu::BlendState {
    let component = |src_factor, dst_factor, operation| wgpu::BlendComponent {
        src_factor,
        dst_factor,
        operation,
    };
    match mode {
        BlendMode::Normal => wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
        BlendMode::Screen => wgpu::BlendState {
            color: component(
                wgpu::BlendFactor::One,
                wgpu::BlendFactor::OneMinusSrc,
                wgpu::BlendOperation::Add,
            ),
            alpha: component(
                wgpu::BlendFactor::One,
                wgpu::BlendFactor::OneMinusSrc,
                wgpu::BlendOperation::Add,
            ),
        },
        BlendMode::Multiply | BlendMode::Darken | BlendMode::Lighten => {
            wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING
        }
        BlendMode::PlusLighter => wgpu::BlendState {
            color: component(
                wgpu::BlendFactor::One,
                wgpu::BlendFactor::One,
                wgpu::BlendOperation::Add,
            ),
            alpha: component(
                wgpu::BlendFactor::One,
                wgpu::BlendFactor::One,
                wgpu::BlendOperation::Add,
            ),
        },
        _ => wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
    }
}

/// Returns the multisample state of the scene pipelines.
pub(super) fn sample_state(sample_count: u32) -> wgpu::MultisampleState {
    wgpu::MultisampleState {
        count: sample_count,
        mask: !0,
        alpha_to_coverage_enabled: false,
    }
}

/// Creates a pipeline that draws one primitive of the scene.
#[allow(clippy::too_many_arguments)]
pub(super) fn create_scene_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    label: &str,
    module: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    buffer: &wgpu::VertexBufferLayout<'static>,
    blend: wgpu::BlendState,
    sample_count: u32,
) -> wgpu::RenderPipeline {
    let targets = [Some(wgpu::ColorTargetState {
        format,
        blend: Some(blend),
        write_mask: wgpu::ColorWrites::ALL,
    })];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(buffer.clone())],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: sample_state(sample_count),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Creates the multisampled attachment the scene is drawn into.
///
/// The attachment belongs to the renderer and is resolved into the target of
/// the caller at the end of the frame.
pub(super) fn create_sample_target(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
    sample_count: u32,
) -> Option<(wgpu::Texture, wgpu::TextureView)> {
    if sample_count <= 1 {
        return None;
    }
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("meneau multisampled target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    Some((texture, view))
}

/// Creates the pipeline of every blend mode for one primitive.
pub(super) fn create_blend_pipelines(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    kind: &str,
    module: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    buffer: &wgpu::VertexBufferLayout<'static>,
    sample_count: u32,
) -> BlendPipelines {
    BlendPipelines {
        pipelines: std::array::from_fn(|index| {
            let mode = BLEND_MODES[index];
            let label = format!("meneau {kind} {mode:?} pipeline");
            create_scene_pipeline(
                device,
                format,
                &label,
                module,
                layout,
                buffer,
                blend_state(mode),
                sample_count,
            )
        }),
    }
}

impl GpuRenderer {
    /// Creates a renderer for `format` and requests a GPU adapter.
    ///
    /// The renderer tries the default adapter first and falls back to a
    /// software adapter when necessary.
    pub fn new(format: wgpu::TextureFormat, width: u32, height: u32) -> Result<Self, RenderError> {
        Self::new_with_samples(format, width, height, 1)
    }

    /// Creates a renderer for `format` that samples every pixel
    /// `sample_count` times.
    ///
    /// The renderer tries the default adapter first and falls back to a
    /// software adapter when necessary.
    ///
    /// A sample count of one draws without antialiasing, which is the
    /// default. A count of four draws into a multisampled attachment that the
    /// renderer owns and resolves into the target of the caller, so the edges
    /// of the shapes in the scene are antialiased. The target of the caller
    /// has to be a render attachment, because the resolve writes into it.
    pub fn new_with_samples(
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        sample_count: u32,
    ) -> Result<Self, RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidSize);
        }
        if !matches!(sample_count, 1 | 4) {
            return Err(RenderError::InvalidSampleCount(sample_count));
        }

        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            ..Default::default()
        }))
        .or_else(|_| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: None,
                force_fallback_adapter: true,
                ..Default::default()
            }))
        })
        .map_err(|error| RenderError::NoAdapter(error.to_string()))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("meneau headless device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .map_err(|error| RenderError::Device(error.to_string()))?;

        Self::new_with_device_and_samples(device, queue, format, width, height, sample_count)
    }

    /// Creates a renderer from an existing device and queue.
    ///
    /// The device must support `format` as a render attachment. This is the
    /// constructor used by windowing layers so the surface and the pipelines
    /// share one device. An sRGB target format converts scene colors from sRGB
    /// to linear before blending; an sRGB view then encodes the result.
    pub fn new_with_device(
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
    ) -> Result<Self, RenderError> {
        Self::new_with_device_and_samples(device, queue, format, width, height, 1)
    }

    /// Creates a renderer from an existing device and queue that samples
    /// every pixel `sample_count` times.
    ///
    /// The device must support `format` as a render attachment. A sample
    /// count of one draws without antialiasing. A count of four draws into a
    /// multisampled attachment that the renderer owns and resolves into the
    /// target of the caller, so the target has to be a render attachment.
    pub fn new_with_device_and_samples(
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        sample_count: u32,
    ) -> Result<Self, RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidSize);
        }
        let limit = device.limits().max_texture_dimension_2d;
        if width > limit || height > limit {
            return Err(RenderError::UnsupportedSize {
                requested: width.max(height),
                limit,
            });
        }
        if !matches!(sample_count, 1 | 4) {
            return Err(RenderError::InvalidSampleCount(sample_count));
        }

        let viewport_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("meneau viewport"),
            size: UNIFORM_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let gradient_stop_capacity = 1usize;
        let gradient_stop_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("meneau gradient stops"),
            size: (gradient_stop_capacity * size_of::<GradientStopRaw>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let rect_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("meneau rect shader"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("../shaders/rect.wgsl"),
                    include_str!("../shaders/clip.wgsl")
                )
                .into(),
            ),
        });
        let gradient_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("meneau gradient shader"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("../shaders/gradient.wgsl"),
                    include_str!("../shaders/clip.wgsl")
                )
                .into(),
            ),
        });
        let image_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("meneau image shader"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("../shaders/image.wgsl"),
                    include_str!("../shaders/clip.wgsl")
                )
                .into(),
            ),
        });
        let shadow_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("meneau shadow shader"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("../shaders/shadow.wgsl"),
                    include_str!("../shaders/clip.wgsl")
                )
                .into(),
            ),
        });
        let glyph_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("meneau glyph shader"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("../shaders/glyph.wgsl"),
                    include_str!("../shaders/clip.wgsl")
                )
                .into(),
            ),
        });
        let clear_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("meneau clear shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/clear.wgsl").into()),
        });
        let blit_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("meneau blit shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/blit.wgsl").into()),
        });

        let clip_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rounded clip chains"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let (clip_buffer, clip_bind_group) = clip_storage(&device, &clip_layout, 4096);
        let viewport_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("meneau viewport layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let rect_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("meneau rect bind group"),
            layout: &viewport_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: viewport_buffer.as_entire_binding(),
            }],
        });
        let rect_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("meneau rect pipeline layout"),
            bind_group_layouts: &[Some(&viewport_layout), Some(&clip_layout)],
            immediate_size: 0,
        });
        let gradient_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("meneau gradient layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let gradient_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("meneau gradient bind group"),
            layout: &gradient_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: viewport_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: gradient_stop_buffer.as_entire_binding(),
                },
            ],
        });
        let gradient_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("meneau gradient pipeline layout"),
                bind_group_layouts: &[Some(&gradient_layout), Some(&clip_layout)],
                immediate_size: 0,
            });
        let image_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("meneau image layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let image_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("meneau image pipeline layout"),
                bind_group_layouts: &[Some(&image_layout), Some(&clip_layout)],
                immediate_size: 0,
            });
        let image_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("meneau image sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let rect_pipelines = create_blend_pipelines(
            &device,
            format,
            "rect",
            &rect_shader,
            &rect_pipeline_layout,
            &RectInstance::layout(),
            sample_count,
        );
        let gradient_pipelines = create_blend_pipelines(
            &device,
            format,
            "gradient",
            &gradient_shader,
            &gradient_pipeline_layout,
            &GradientInstance::layout(),
            sample_count,
        );

        let image_pipelines = create_blend_pipelines(
            &device,
            format,
            "image",
            &image_shader,
            &image_pipeline_layout,
            &ImageInstance::layout(),
            sample_count,
        );

        let shadow_pipeline = create_scene_pipeline(
            &device,
            format,
            "meneau shadow pipeline",
            &shadow_shader,
            &rect_pipeline_layout,
            &ShadowInstance::layout(),
            blend_state(BlendMode::Normal),
            sample_count,
        );

        let atlas = GlyphAtlas::new(&device)?;
        let atlas_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("meneau atlas layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("meneau glyph sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let glyph_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("meneau glyph bind group"),
            layout: &atlas_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: viewport_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&atlas.view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let glyph_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("meneau glyph pipeline layout"),
                bind_group_layouts: &[Some(&atlas_layout), Some(&clip_layout)],
                immediate_size: 0,
            });
        let glyph_pipeline = create_scene_pipeline(
            &device,
            format,
            "meneau glyph pipeline",
            &glyph_shader,
            &glyph_pipeline_layout,
            &GlyphInstance::layout(),
            blend_state(BlendMode::Normal),
            sample_count,
        );

        let clear_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("meneau clear pipeline layout"),
                bind_group_layouts: &[],
                immediate_size: 0,
            });
        let clear_targets = [Some(wgpu::ColorTargetState {
            format,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        })];
        let clear_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("meneau clear pipeline"),
            layout: Some(&clear_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &clear_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: sample_state(sample_count),
            fragment: Some(wgpu::FragmentState {
                module: &clear_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &clear_targets,
            }),
            multiview_mask: None,
            cache: None,
        });

        let blit_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("meneau blit layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let blit_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("meneau blit pipeline layout"),
            bind_group_layouts: &[Some(&blit_layout)],
            immediate_size: 0,
        });
        let blit_targets = [Some(wgpu::ColorTargetState {
            format,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        })];
        let blit_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("meneau blit pipeline"),
            layout: Some(&blit_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &blit_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &blit_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &blit_targets,
            }),
            multiview_mask: None,
            cache: None,
        });

        let composite_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("meneau composite shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/composite.wgsl").into()),
        });
        let composite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("meneau composite layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: NonZeroU64::new(16),
                    },
                    count: None,
                },
            ],
        });
        let composite_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("meneau composite pipeline layout"),
                bind_group_layouts: &[Some(&composite_layout)],
                immediate_size: 0,
            });
        let composite_targets = [Some(wgpu::ColorTargetState {
            format,
            blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        })];
        let composite_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("meneau composite pipeline"),
            layout: Some(&composite_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &composite_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: sample_state(sample_count),
            fragment: Some(wgpu::FragmentState {
                module: &composite_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &composite_targets,
            }),
            multiview_mask: None,
            cache: None,
        });

        let blend_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("W3C blend"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../shaders/blend_composite.wgsl").into(),
            ),
        });
        let blend_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("meneau composite pipeline layout"),
                bind_group_layouts: &[Some(&composite_layout), Some(&blit_layout)],
                immediate_size: 0,
            });
        let composite_targets = [Some(wgpu::ColorTargetState {
            format,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        })];
        let blend_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("meneau composite pipeline"),
            layout: Some(&blend_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &blend_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: sample_state(sample_count),
            fragment: Some(wgpu::FragmentState {
                module: &blend_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &composite_targets,
            }),
            multiview_mask: None,
            cache: None,
        });

        // The composite pass reads the opacity of every group from one slot
        // of this buffer, so a frame allocates no uniform buffer.
        let composite_slot_size = device.limits().min_uniform_buffer_offset_alignment;
        let composite_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("meneau opacity alpha"),
            size: u64::from(composite_slot_size),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let rect_buffer = create_instance_buffer(
            &device,
            "meneau rect instances",
            INITIAL_INSTANCE_CAPACITY,
            size_of::<RectInstance>(),
        );
        let gradient_buffer = create_instance_buffer(
            &device,
            "meneau gradient instances",
            INITIAL_INSTANCE_CAPACITY,
            size_of::<GradientInstance>(),
        );
        let shadow_buffer = create_instance_buffer(
            &device,
            "meneau shadow instances",
            INITIAL_INSTANCE_CAPACITY,
            size_of::<ShadowInstance>(),
        );
        let image_buffer = create_instance_buffer(
            &device,
            "meneau image instances",
            INITIAL_INSTANCE_CAPACITY,
            size_of::<ImageInstance>(),
        );
        let glyph_buffer = create_instance_buffer(
            &device,
            "meneau glyph instances",
            INITIAL_INSTANCE_CAPACITY,
            size_of::<GlyphInstance>(),
        );

        let (sample_texture, sample_view) =
            match create_sample_target(&device, format, width, height, sample_count) {
                Some((texture, view)) => (Some(texture), Some(view)),
                None => (None, None),
            };
        let renderer = Self {
            device,
            queue,
            format,
            linear_colors: format.has_srgb_suffix(),
            width,
            height,
            sample_count,
            sample_texture,
            sample_view,
            viewport_buffer,
            rect_pipelines,
            gradient_pipelines,
            image_pipelines,
            image_layout,
            image_sampler,
            shadow_pipeline,
            glyph_pipeline,
            clear_pipeline,
            blit_pipeline,
            blit_layout,
            blend_pipeline,
            backdrop: None,
            composite_pipeline,
            composite_layout,
            composite_uniform,
            composite_uniform_slots: 1,
            composite_slot_size,
            composite_bind_groups: Vec::new(),
            composite_uniform_allocations: 1,
            composite_bind_group_allocations: 0,
            clip_cache: Vec::new(),
            clip_layout,
            clip_buffer,
            clip_bind_group,
            rect_bind_group,
            gradient_layout,
            gradient_bind_group,
            atlas_layout,
            atlas_sampler: sampler,
            glyph_bind_group,
            rect_buffer,
            rect_capacity: INITIAL_INSTANCE_CAPACITY,
            gradient_buffer,
            gradient_capacity: INITIAL_INSTANCE_CAPACITY,
            gradient_stop_buffer,
            gradient_stop_capacity,
            image_buffer,
            image_capacity: INITIAL_INSTANCE_CAPACITY,
            shadow_buffer,
            shadow_capacity: INITIAL_INSTANCE_CAPACITY,
            glyph_buffer,
            glyph_capacity: INITIAL_INSTANCE_CAPACITY,
            rect_instances: Vec::with_capacity(INITIAL_INSTANCE_CAPACITY),
            gradient_instances: Vec::with_capacity(INITIAL_INSTANCE_CAPACITY),
            gradient_stops: Vec::with_capacity(INITIAL_INSTANCE_CAPACITY),
            image_instances: Vec::with_capacity(INITIAL_INSTANCE_CAPACITY),
            profile: None,
            viewports: Default::default(),
            image_slots: Vec::with_capacity(INITIAL_INSTANCE_CAPACITY),
            shadow_instances: Vec::with_capacity(INITIAL_INSTANCE_CAPACITY),
            glyph_instances: Vec::with_capacity(INITIAL_INSTANCE_CAPACITY),
            rect_cache: Vec::with_capacity(INITIAL_INSTANCE_CAPACITY),
            gradient_cache: Vec::with_capacity(INITIAL_INSTANCE_CAPACITY),
            gradient_stop_cache: Vec::with_capacity(INITIAL_INSTANCE_CAPACITY),
            image_instance_cache: Vec::with_capacity(INITIAL_INSTANCE_CAPACITY),
            shadow_cache: Vec::with_capacity(INITIAL_INSTANCE_CAPACITY),
            glyph_cache: Vec::with_capacity(INITIAL_INSTANCE_CAPACITY),
            image_textures: Vec::new(),
            image_index: ImageIndex::new(),
            image_frame_sequence: 0,
            frame_instance_upload_bytes: 0,
            clip_stack: ClipStack::new(Rect::ZERO, 8),
            draw_ops: Vec::with_capacity(4),
            opacity_layers: Vec::new(),
            opacity_layer_allocations: 0,
            last_render_passes: 0,
            atlas,
        };
        renderer.write_viewport();
        Ok(renderer)
    }

    /// The current target width in pixels.
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// The current target height in pixels.
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// The device that owns the pipelines and atlas.
    pub const fn device(&self) -> &wgpu::Device {
        &self.device
    }

    /// The queue used for uploads and presentation.
    pub const fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    /// The number of glyphs and shelves the atlas evicted to make room.
    ///
    /// The counter only grows: it counts every eviction since the renderer
    /// was created, not the evictions of the last frame. A reset of the
    /// atlas does not clear it.
    pub const fn atlas_evictions(&self) -> u32 {
        self.atlas.evictions
    }

    /// The number of samples per pixel the renderer draws with.
    ///
    /// A value above one means the renderer draws into a multisampled
    /// attachment and resolves it into the target of the caller.
    pub const fn sample_count(&self) -> u32 {
        self.sample_count
    }

    /// Changes the logical target size used by shaders and glyph placement.
    ///
    /// The caller remains responsible for resizing or reconfiguring its own
    /// texture.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidSize);
        }
        // The multisampled attachment and the opacity layers have the size of
        // the target, so a target past the device limit would fail as a wgpu
        // validation error instead of here.
        let limit = self.device.limits().max_texture_dimension_2d;
        if width > limit || height > limit {
            return Err(RenderError::UnsupportedSize {
                requested: width.max(height),
                limit,
            });
        }
        if self.width == width && self.height == height {
            return Ok(());
        }
        self.width = width;
        self.height = height;
        // The retained opacity layers still have the old size, so they are
        // dropped here and recreated with the new size on the next frame.
        // The composite bind groups reference them, so they go as well.
        self.opacity_layers.clear();
        self.backdrop = None;
        self.composite_bind_groups.clear();
        // The multisampled attachment has the size of the target as well.
        let (sample_texture, sample_view) =
            match create_sample_target(&self.device, self.format, width, height, self.sample_count)
            {
                Some((texture, view)) => (Some(texture), Some(view)),
                None => (None, None),
            };
        self.sample_texture = sample_texture;
        self.sample_view = sample_view;
        self.write_viewport();
        Ok(())
    }

    /// Number of opacity layer textures created since construction.
    ///
    /// The count only grows when a texture is created. A count that stays the
    /// same across frames means the layers were reused rather than rebuilt.
    pub const fn opacity_layer_allocations(&self) -> u32 {
        self.opacity_layer_allocations
    }

    /// Number of composite uniform buffers created since construction.
    ///
    /// The count only grows when the buffer is replaced, which happens when
    /// a frame needs more group slots than the buffer holds.
    pub const fn composite_uniform_allocations(&self) -> u32 {
        self.composite_uniform_allocations
    }

    /// Number of composite bind groups created since construction.
    ///
    /// The count only grows when a layer is created, because the groups live
    /// as long as the layers do.
    pub const fn composite_bind_group_allocations(&self) -> u32 {
        self.composite_bind_group_allocations
    }

    pub(super) fn write_viewport(&self) {
        let viewport = [
            self.width as f32,
            self.height as f32,
            if self.linear_colors { 1.0 } else { 0.0 },
            0.0,
        ];
        self.queue
            .write_buffer(&self.viewport_buffer, 0, bytemuck::cast_slice(&viewport));
    }

    pub(super) fn grow_atlas(&mut self) -> bool {
        if !self.atlas.grow(&self.device) {
            return false;
        }
        self.glyph_bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("meneau glyph bind group"),
            layout: &self.atlas_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.viewport_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&self.atlas.view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.atlas_sampler),
                },
            ],
        });
        true
    }
}

pub(super) fn clip_storage(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    size: u64,
) -> (wgpu::Buffer, wgpu::BindGroup) {
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rounded clips"),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("rounded clips"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: buffer.as_entire_binding(),
        }],
    });
    (buffer, group)
}
