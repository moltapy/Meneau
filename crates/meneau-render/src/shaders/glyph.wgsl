struct Viewport {
    size: vec2<f32>,
    linear_colors: f32,
    _padding: f32,
};

@group(0) @binding(0)
var<uniform> viewport: Viewport;

@group(0) @binding(1)
var glyph_atlas: texture_2d<f32>;

@group(0) @binding(2)
var glyph_sampler: sampler;

struct Instance {
    @location(0) rect: vec4<f32>,
    @location(1) uv: vec4<f32>,
    @location(2) color: vec4<f32>,
    @location(3) params: vec4<f32>,
    @location(4) clip: vec4<f32>,
    @location(5) clip_head: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) is_color: f32,
    @location(3) clip: vec4<f32>,
    @location(4) @interpolate(flat) clip_head: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32, instance: Instance) -> VertexOutput {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );
    let corner = corners[vertex_index];
    let local = corner * instance.rect.zw;
    var position = instance.rect.xy + local;
    let turns = u32(instance.params.y + 0.5);
    if (turns != 0u) {
        let pivot = instance.params.zw;
        let relative = position - pivot;
        var rotated = relative;
        if (turns == 1u) {
            rotated = vec2<f32>(-relative.y, relative.x);
        } else if (turns == 2u) {
            rotated = -relative;
        } else {
            rotated = vec2<f32>(relative.y, -relative.x);
        }
        position = pivot + rotated;
    }
    let ndc = vec2<f32>(
        position.x / viewport.size.x * 2.0 - 1.0,
        1.0 - position.y / viewport.size.y * 2.0,
    );

    var output: VertexOutput;
    output.position = vec4<f32>(ndc, 0.0, 1.0);
    output.uv = mix(instance.uv.xy, instance.uv.zw, corner);
    output.color = instance.color;
    output.is_color = instance.params.x;
    output.clip = instance.clip;
    output.clip_head = instance.clip_head;
    return output;
}

fn box_coverage(dist: f32, normal: vec2<f32>) -> f32 {
    let a = abs(normal.x);
    let b = abs(normal.y);
    let hi = max(a, b);
    let lo = min(a, b);
    let s = 0.5 * (hi + lo);
    if (dist <= -s) {
        return 1.0;
    }
    if (dist >= s) {
        return 0.0;
    }
    if (lo <= 0.0001) {
        return clamp(0.5 - dist / max(hi, 0.0001), 0.0, 1.0);
    }
    let m = 0.5 * (hi - lo);
    if (dist < -m) {
        let t = dist + s;
        return 1.0 - 0.5 * t * t / (hi * lo);
    }
    if (dist > m) {
        let t = s - dist;
        return 0.5 * t * t / (hi * lo);
    }
    return 0.5 - dist / hi;
}

fn shape_clip_coverage(pos: vec2<f32>, clip: vec4<f32>, radii: vec4<f32>) -> f32 {
    if (pos.x < clip.x || pos.y < clip.y || pos.x >= clip.z || pos.y >= clip.w) {
        return 0.0;
    }
    let max_r = max(max(radii.x, radii.y), max(radii.z, radii.w));
    if (max_r <= 0.0) {
        return 1.0;
    }
    let half_size = (clip.zw - clip.xy) * 0.5;
    let p = pos - (clip.xy + half_size);
    let top_r = select(radii.y, radii.x, p.x < 0.0);
    let bot_r = select(radii.z, radii.w, p.x < 0.0);
    let r = clamp(select(bot_r, top_r, p.y < 0.0), 0.0, min(half_size.x, half_size.y));
    let q = abs(p) - (half_size - vec2<f32>(r, r));
    if (r <= 0.0001) {
        return clamp(0.5 - q.x, 0.0, 1.0) * clamp(0.5 - q.y, 0.0, 1.0);
    }
    let outside = max(q, vec2<f32>(0.0));
    let outside_len = length(outside);
    let dist = outside_len + min(max(q.x, q.y), 0.0) - r;
    var normal = select(vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), q.x > q.y);
    if (outside_len > 0.0001) {
        normal = outside / outside_len;
    }
    return box_coverage(dist, normal);
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let clip_cov = rounded_clip_coverage(input.position.xy, input.clip, input.clip_head);
    if (clip_cov <= 0.0) {
        discard;
    }
    let texel = textureSampleLevel(glyph_atlas, glyph_sampler, input.uv, 0.0);
    let alpha = input.color.a * texel.a * clip_cov;
    let mask = vec4<f32>(input.color.rgb * alpha, alpha);
    var color_glyph = texel;
    if (input.is_color > 0.5) {
        var rgb = texel.rgb;
        if (viewport.linear_colors > 0.5) {
            let low = rgb / 12.92;
            let high = pow((rgb + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
            rgb = select(high, low, rgb <= vec3<f32>(0.04045));
        }
        let color_alpha = texel.a * input.color.a * clip_cov;
        color_glyph = vec4<f32>(rgb * color_alpha, color_alpha);
    }
    return mix(mask, color_glyph, input.is_color);
}
