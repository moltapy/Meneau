#![cfg(all(feature = "gpu", feature = "asset-reload"))]

use meneau_render::{Renderer, ShaderError, ShaderSlot};

const RED: &str = r#"
@vertex fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let corners = array(vec2f(-1, -1), vec2f(3, -1), vec2f(-1, 3));
    return vec4f(corners[i], 0, 1);
}
@fragment fn fs_main() -> @location(0) vec4f { return vec4f(1, 0, 0, 1); }
"#;

fn pixel(slot: &ShaderSlot) -> [u8; 4] {
    let image = slot.render(9, 7).expect("GPU shader draw and readback");
    image.pixel(4, 3).expect("center pixel")
}

#[test]
fn validation_rollback_and_recovery_preserve_actual_pixels() {
    let gpu = Renderer::new(9, 7).expect("GPU adapter required");
    let mut slot = ShaderSlot::new(gpu.shader_device(1));
    slot.reload(RED).unwrap();
    assert_eq!(pixel(&slot), [255, 0, 0, 255]);
    let old = pollster::block_on(slot.request(RED).unwrap().compile()).unwrap();
    slot.reload(RED.replace("1, 0, 0, 1", "0, 1, 0, 1"))
        .unwrap();
    assert_eq!(pixel(&slot), [0, 255, 0, 255]);
    assert!(matches!(
        slot.install(old),
        Err(ShaderError::StaleCandidate)
    ));
    assert!(matches!(
        slot.reload("not wgsl"),
        Err(ShaderError::ShaderValidation(_))
    ));
    assert_eq!(pixel(&slot), [0, 255, 0, 255]);
    let wrong_layout = format!(
        "@group(0) @binding(0) var<uniform> color: vec4f;\n{}",
        RED.replace("vec4f(1, 0, 0, 1)", "color")
    );
    assert!(matches!(
        slot.reload(wrong_layout),
        Err(ShaderError::PipelineCreation(_))
    ));
    assert_eq!(pixel(&slot), [0, 255, 0, 255]);
    let delayed = slot.request(RED).unwrap();
    slot.set_device(None).unwrap();
    assert!(matches!(slot.render(9, 7), Err(ShaderError::DeviceChanged)));
    let recovered = Renderer::new(9, 7).expect("replacement device");
    slot.set_device(Some(recovered.shader_device(2))).unwrap();
    let stale = pollster::block_on(delayed.compile()).unwrap();
    assert!(matches!(
        slot.install(stale),
        Err(ShaderError::DeviceChanged)
    ));
    assert_eq!(pixel(&slot), [0, 255, 0, 255]);
}
