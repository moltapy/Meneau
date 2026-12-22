struct Viewport {
    size: vec2<f32>,
    linear_colors: f32,
    _padding: f32,
};

@group(0) @binding(0)
var<uniform> viewport: Viewport;

struct Instance {
    // Painted quad, including the blur margin.
    @location(0) rect: vec4<f32>,
    // Shadow rectangle after offset and spread.
    @location(1) shape: vec4<f32>,
    @location(2) color: vec4<f32>,
    @location(3) clip: vec4<f32>,
    @location(4) clip_head: vec4<f32>,
    @location(5) radius: vec2<f32>,
    @location(6) blur: f32,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) size: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) radius: vec2<f32>,
    @location(4) clip: vec4<f32>,
    @location(5) @interpolate(flat) clip_head: vec4<f32>,
    @location(6) blur: f32,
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
    let position = instance.rect.xy + corner * instance.rect.zw;
    let ndc = vec2<f32>(
        position.x / viewport.size.x * 2.0 - 1.0,
        1.0 - position.y / viewport.size.y * 2.0,
    );

    var output: VertexOutput;
    output.position = vec4<f32>(ndc, 0.0, 1.0);
    output.local = position - (instance.shape.xy + instance.shape.zw * 0.5);
    output.size = instance.shape.zw;
    output.color = instance.color;
    output.radius = min(instance.radius, instance.shape.zw * 0.5);
    output.clip = instance.clip;
    output.clip_head = instance.clip_head;
    output.blur = max(instance.blur, 0.0);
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
    let half_size = input.size * 0.5;
    let point = input.local;
    let radii = max(input.radius, vec2<f32>(0.0));
    var pixel_distance = 0.0;

    if (radii.x <= 0.0 || radii.y <= 0.0 || abs(radii.x - radii.y) < 0.01) {
        let radius = min(radii.x, radii.y);
        let box_size = half_size - vec2<f32>(radius, radius);
        let distance_to_box = abs(point) - box_size;
        pixel_distance = length(max(distance_to_box, vec2<f32>(0.0)))
            + min(max(distance_to_box.x, distance_to_box.y), 0.0)
            - radius;
    } else {
        let box_size = half_size - radii;
        let distance = ellipse_distance(point, box_size, radii);
        let dx = abs(
            ellipse_distance(point + vec2<f32>(0.5, 0.0), box_size, radii)
            - ellipse_distance(point - vec2<f32>(0.5, 0.0), box_size, radii)
        );
        let dy = abs(
            ellipse_distance(point + vec2<f32>(0.0, 0.5), box_size, radii)
            - ellipse_distance(point - vec2<f32>(0.0, 0.5), box_size, radii)
        );
        let gradient = max(length(vec2<f32>(dx, dy)), 0.0001);
        pixel_distance = distance / gradient;
    }

    // The soft edge spans roughly +/- blur pixels. A small floor keeps hard
    // shadows antialiased. This is a distance-field falloff, not a Gaussian.
    let edge = max(input.blur, 0.5);
    let coverage = (1.0 - smoothstep(-edge, edge, pixel_distance)) * clip_cov;
    if (coverage <= 0.0) {
        discard;
    }
    let alpha = input.color.a * coverage;
    return vec4<f32>(input.color.rgb * alpha, alpha);
}
