struct Viewport {
    size: vec2<f32>,
    linear_colors: f32,
    _padding: f32,
};

@group(0) @binding(0)
var<uniform> viewport: Viewport;

@group(0) @binding(1)
var image_texture: texture_2d<f32>;

@group(0) @binding(2)
var image_sampler: sampler;

struct Instance {
    @location(0) rect: vec4<f32>,
    @location(1) clip: vec4<f32>,
    @location(2) clip_head: vec4<f32>,
    @location(3) radius: vec2<f32>,
    @location(4) uv_origin: vec2<f32>,
    @location(5) uv_x: vec2<f32>,
    @location(6) uv_y: vec2<f32>,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) size: vec2<f32>,
    @location(2) clip: vec4<f32>,
    @location(3) @interpolate(flat) clip_head: vec4<f32>,
    @location(4) radius: vec2<f32>,
    @location(5) uv_origin: vec2<f32>,
    @location(6) uv_x: vec2<f32>,
    @location(7) uv_y: vec2<f32>,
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
    let pad = select(0.0, 1.0, min(instance.radius.x, instance.radius.y) > 0.0);
    let local = corner * (instance.rect.zw + vec2<f32>(2.0 * pad)) - vec2<f32>(pad);
    let position = instance.rect.xy + local;
    let ndc = vec2<f32>(
        position.x / viewport.size.x * 2.0 - 1.0,
        1.0 - position.y / viewport.size.y * 2.0,
    );

    var output: VertexOutput;
    output.position = vec4<f32>(ndc, 0.0, 1.0);
    output.local = local;
    output.size = instance.rect.zw;
    output.clip = instance.clip;
    output.clip_head = instance.clip_head;
    output.radius = min(instance.radius, instance.rect.zw * 0.5);
    output.uv_origin = instance.uv_origin;
    output.uv_x = instance.uv_x;
    output.uv_y = instance.uv_y;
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

fn corners_coverage(point: vec2<f32>, half_size: vec2<f32>, radii: vec4<f32>) -> f32 {
    let top_r = select(radii.y, radii.x, point.x < 0.0);
    let bot_r = select(radii.z, radii.w, point.x < 0.0);
    let r = clamp(select(bot_r, top_r, point.y < 0.0), 0.0, min(half_size.x, half_size.y));
    let q = abs(point) - (half_size - vec2<f32>(r, r));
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
    return corners_coverage(p, half_size, max(radii, vec4<f32>(0.0)));
}

fn ellipse_distance(point: vec2<f32>, box_size: vec2<f32>, radii: vec2<f32>) -> f32 {
    let normalized = (abs(point) - box_size) / radii;
    return length(max(normalized, vec2<f32>(0.0)))
        + min(max(normalized.x, normalized.y), 0.0)
        - 1.0;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let clip_cov = rounded_clip_coverage(input.position.xy, input.clip, input.clip_head);
    if (clip_cov <= 0.0) {
        discard;
    }
    let fraction = clamp(input.local / input.size, vec2<f32>(0.0), vec2<f32>(1.0));
    let uv = input.uv_origin + fraction.x * input.uv_x + fraction.y * input.uv_y;
    if (uv.x < 0.0 || uv.y < 0.0 || uv.x > 1.0 || uv.y > 1.0) {
        discard;
    }

    let half_size = input.size * 0.5;
    let point = input.local - half_size;
    let radii = max(input.radius, vec2<f32>(0.0));
    var shape_cov = 0.0;

    if (radii.x <= 0.0 || radii.y <= 0.0 || abs(radii.x - radii.y) < 0.01) {
        let radius = min(radii.x, radii.y);
        shape_cov = corners_coverage(point, half_size, vec4<f32>(radius));
    } else {
        let box_size = half_size - radii;
        let distance = ellipse_distance(point, box_size, radii);
        let dx = ellipse_distance(point + vec2<f32>(0.5, 0.0), box_size, radii)
            - ellipse_distance(point - vec2<f32>(0.5, 0.0), box_size, radii);
        let dy = ellipse_distance(point + vec2<f32>(0.0, 0.5), box_size, radii)
            - ellipse_distance(point - vec2<f32>(0.0, 0.5), box_size, radii);
        let grad = vec2<f32>(dx, dy);
        let gradient = max(length(grad), 0.0001);
        shape_cov = box_coverage(distance / gradient, abs(grad) / gradient);
    }

    let coverage = shape_cov * clip_cov;
    if (coverage <= 0.0) {
        discard;
    }
    let sampled = textureSampleLevel(image_texture, image_sampler, uv, 0.0);
    // Textures are uploaded premultiplied so bilinear filtering does not
    // introduce dark fringes at transparent boundaries.
    let out_alpha = sampled.a * coverage;
    if (out_alpha <= 0.0) {
        discard;
    }
    return vec4<f32>(sampled.rgb * coverage, out_alpha);
}
