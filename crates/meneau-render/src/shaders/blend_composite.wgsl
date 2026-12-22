@group(0) @binding(0)
var source: texture_2d<f32>;

// Four scalars keep the uniform at one 16-byte vector. Padding with a vec3
// would round the struct up to 32 bytes because its alignment is 16.
struct Opacity {
    alpha: f32,
    mode: f32,
    _pad1: f32,
    _pad2: f32,
};

@group(0) @binding(1)
var<uniform> opacity: Opacity;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    return vec4<f32>(positions[index], 0.0, 1.0);
}

@group(1) @binding(0) var backdrop: texture_2d<f32>;

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(i32(position.x), i32(position.y));
    let texel = textureLoad(source, pixel, 0);
    let b = textureLoad(backdrop, pixel, 0);
    let s = texel;
    // Premultiplied form of As Ab B(Cb,Cs). No division at zero alpha.
    var overlap = s.rgb * b.rgb;
    if opacity.mode == 2.0 { overlap = min(s.rgb*b.a, b.rgb*s.a); }
    if opacity.mode == 3.0 { overlap = max(s.rgb*b.a, b.rgb*s.a); }
    return vec4<f32>(s.rgb*(1.0-b.a) + overlap + b.rgb*(1.0-s.a),
                     s.a + b.a*(1.0-s.a));
}
