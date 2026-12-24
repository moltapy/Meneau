//! Probes for the multisampled render path.

use std::sync::LazyLock;

use meneau_core::{Color, Rect, Scene, SceneCommand};
use meneau_render::Renderer;
use meneau_text::{FontWeight, GlyphImage, GlyphRasterizer, ShapedGlyph, TextError};
use parking_lot::Mutex;

// Creating several GPU contexts at once crashes the AMD OpenGL driver used by
// some CI machines, so the probes share one device and run one at a time.
static GPU_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

const SHADER: &str = r#"
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    return vec4<f32>(positions[index], 0.0, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return vec4<f32>(0.25, 0.5, 0.75, 1.0);
}
"#;

struct UnusedRasterizer;

impl GlyphRasterizer for UnusedRasterizer {
    fn rasterize(
        &mut self,
        _glyph: &ShapedGlyph,
        _weight: FontWeight,
    ) -> Result<GlyphImage, TextError> {
        panic!("this test does not render text")
    }
}

fn device_and_queue() -> (wgpu::Device, wgpu::Queue) {
    static DEVICE: LazyLock<(wgpu::Device, wgpu::Queue)> = LazyLock::new(|| {
        let gpu = meneau_render::GpuRenderer::new(wgpu::TextureFormat::Rgba8Unorm, 1, 1)
            .expect("a GPU adapter is available");
        (gpu.device().clone(), gpu.queue().clone())
    });
    DEVICE.clone()
}

fn read_pixel(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture) -> [u8; 4] {
    const SIZE: u32 = 4;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded_row = SIZE * 4;
    let padded_row = padded_row.div_ceil(align) * align;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("probe readback"),
        size: u64::from(padded_row) * u64::from(SIZE),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("probe readback encoder"),
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_row),
                rows_per_image: Some(SIZE),
            },
        },
        wgpu::Extent3d {
            width: SIZE,
            height: SIZE,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(Some(encoder.finish()));
    let slice = buffer.slice(..);
    let (sender, receiver) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = sender.send(result);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("the readback completes");
    receiver
        .recv()
        .expect("the readback sends a result")
        .expect("the readback succeeds");
    let mapped = slice.get_mapped_range().expect("the buffer is mapped");
    let pixel = [mapped[0], mapped[1], mapped[2], mapped[3]];
    drop(mapped);
    buffer.unmap();
    pixel
}

#[test]
fn a_resolve_pass_without_draws_keeps_the_multisampled_content() {
    let _guard = GPU_LOCK.lock();
    let (device, queue) = device_and_queue();

    let msaa = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("probe msaa"),
        size: wgpu::Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 4,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let resolve = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("probe resolve"),
        size: wgpu::Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let msaa_view = msaa.create_view(&wgpu::TextureViewDescriptor::default());
    let resolve_view = resolve.create_view(&wgpu::TextureViewDescriptor::default());

    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("probe shader"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("probe pipeline"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState {
            count: 4,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba8Unorm,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("probe encoder"),
    });
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("probe draw pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &msaa_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&pipeline);
        pass.draw(0..3, 0..1);
    }
    {
        // The resolve happens when the pass ends, so a pass that draws
        // nothing still resolves the attachment it loaded.
        let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("probe resolve pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &msaa_view,
                depth_slice: None,
                resolve_target: Some(&resolve_view),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    }
    queue.submit(Some(encoder.finish()));

    let pixel = read_pixel(&device, &queue, &resolve);
    // The shader writes 0.25, 0.5, and 0.75, which the unorm resolve stores
    // as 63.75, 127.5, and 191.25. The middle value sits exactly on a half
    // step, so Metal's round-to-nearest may store either neighbour.
    for (channel, expected) in [64u8, 128, 191].into_iter().enumerate() {
        assert!(
            pixel[channel].abs_diff(expected) <= 2,
            "the resolved pixel is {pixel:?}, expected about {expected} in channel {channel}"
        );
    }
    assert_eq!(pixel[3], 255, "the resolved pixel");
}

#[test]
fn a_multisampled_frame_antialiases_the_edges() {
    let _guard = GPU_LOCK.lock();
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(4.5, 4.0, 8.0, 8.0),
        color: Color::rgb(255, 255, 255),
        radius: [0.0; 2],
    });

    let mut rasterizer = UnusedRasterizer;
    let (device, queue) = device_and_queue();
    let mut plain =
        Renderer::new_with_device_and_samples(device.clone(), queue.clone(), 16, 16, 1).unwrap();
    let mut sampled = Renderer::new_with_device_and_samples(device, queue, 16, 16, 4).unwrap();
    let plain_image = plain.render(&scene, &mut rasterizer).unwrap();
    let sampled_image = sampled.render(&scene, &mut rasterizer).unwrap();

    // The shader covers the pixel with its own distance field, and the
    // resolve adds the coverage of the quad itself. The edge of the box runs
    // through the middle of the pixel, so a single sample covers half of it
    // while four samples cover the part of it inside the box.
    let plain_edge = plain_image.pixel(4, 4).unwrap();
    let sampled_edge = sampled_image.pixel(4, 4).unwrap();
    assert!(
        plain_edge[3] > 120 && plain_edge[3] < 136,
        "the plain edge is half covered: {plain_edge:?}"
    );
    assert!(
        sampled_edge[3] > 0 && sampled_edge[3] < plain_edge[3],
        "the sampled edge is covered by the samples only: {sampled_edge:?}"
    );
    assert_eq!(
        plain_image.pixel(8, 8).unwrap(),
        sampled_image.pixel(8, 8).unwrap(),
        "the inside of the box is the same"
    );
}
