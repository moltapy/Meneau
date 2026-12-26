#![cfg(all(feature = "gpu", target_os = "windows"))]

use meneau_core::{Color, Rect, Scene, SceneCommand};
use meneau_render::GpuRenderer;
use meneau_text::CosmicTextEngine;

// Driver strings are supplied by the OS. Escape JSON control characters even
// when the driver contains a path, quotes, or multiple lines.
fn quoted(value: &str) -> String {
    let mut result = String::from("\"");
    for c in value.chars() {
        match c {
            '"' | '\\' => {
                result.push('\\');
                result.push(c);
            }
            '\0'..='\x1f' => result.push_str(&format!("\\u{:04x}", c as u32)),
            _ => result.push(c),
        }
    }
    result.push('"');
    result
}

#[test]
#[ignore = "requires a physical Windows DX12 adapter"]
fn hardware_dx12_render_and_readback() {
    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    descriptor.backends = wgpu::Backends::DX12;
    let instance = wgpu::Instance::new(descriptor);
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        ..Default::default()
    }))
    .expect("UNVERIFIED_HARDWARE: no DX12 adapter");
    let info = adapter.get_info();
    let name = info.name.to_ascii_lowercase();
    assert!(
        info.backend == wgpu::Backend::Dx12
            && matches!(
                info.device_type,
                wgpu::DeviceType::DiscreteGpu | wgpu::DeviceType::IntegratedGpu
            )
            && !name.trim().is_empty()
            && !name.contains("warp")
            && !name.contains("basic render")
            && info.vendor != 0x1414
            && info.vendor != 0
            && info.device != 0,
        "UNVERIFIED_HARDWARE: {info:?}"
    );
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        ..Default::default()
    }))
    .expect("DX12 device creation");

    const WIDTH: u32 = 16;
    const HEIGHT: u32 = 16;
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut gpu =
        GpuRenderer::new_with_device(device.clone(), queue.clone(), format, WIDTH, HEIGHT).unwrap();
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("DX12 hardware readback"),
        size: wgpu::Extent3d {
            width: WIDTH,
            height: HEIGHT,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(2.0, 2.0, 12.0, 12.0),
        color: Color::rgb(255, 0, 0),
        radius: [0.0; 2],
    });
    let view = texture.create_view(&Default::default());
    gpu.render(&view, &scene, &mut CosmicTextEngine::new())
        .unwrap();
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("DX12 center pixel"),
        size: 4,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x: 8, y: 8, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: Default::default(),
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(Some(encoder.finish()));
    let slice = buffer.slice(..);
    let (sender, receiver) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        sender.send(result).unwrap()
    });
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    receiver.recv().unwrap().unwrap();
    let actual = slice.get_mapped_range().unwrap().to_vec();
    buffer.unmap();
    let expected = [255, 0, 0, 255];
    println!(
        concat!(
            "DX12_READBACK {{\"backend\":\"{:?}\",\"adapter_name\":{},\"vendor\":{},",
            "\"device\":{},\"device_type\":\"{:?}\",\"driver\":{},\"driver_info\":{},",
            "\"width\":{},\"height\":{},\"expected_pixel\":{:?},",
            "\"actual_pixel\":{:?},\"readback_passed\":{}}}"
        ),
        info.backend,
        quoted(&info.name),
        info.vendor,
        info.device,
        info.device_type,
        quoted(&info.driver),
        quoted(&info.driver_info),
        WIDTH,
        HEIGHT,
        expected,
        actual,
        actual == expected
    );
    assert_eq!(actual, expected);
}
