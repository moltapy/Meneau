struct Viewport {
    size: vec2<f32>,
    linear_colors: f32,
    _padding: f32,
};

@group(0) @binding(0)
var<uniform> viewport: Viewport;

struct Instance {
    @location(0) rect: vec4<f32>,
    @location(1) color: vec4<f32>,
    @location(2) clip: vec4<f32>,
    @location(3) clip_head: vec4<f32>,
    // When flags.x > 0.5: elliptical [rx, ry, 0, 0].
    // Otherwise: per-corner circular [top_left, top_right, bottom_right, bottom_left].
    @location(4) radii: vec4<f32>,
    // Per-side inset stroke widths [top, right, bottom, left].
    @location(5) stroke: vec4<f32>,
    @location(6) flags: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) size: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) radii: vec4<f32>,
    @location(4) clip: vec4<f32>,
    @location(5) @interpolate(flat) clip_head: vec4<f32>,
    @location(6) stroke: vec4<f32>,
    @location(7) flags: vec4<f32>,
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
    // Expand rounded quads by 1 physical pixel on each side so the analytical
    // antialiasing halo is never clipped on curved corners or tangency edges,
    // while keeping sharp zero-radius quads tight for MSAA edge resolution.
    let has_radius = select(
        max(max(instance.radii.x, instance.radii.y), max(instance.radii.z, instance.radii.w)) > 0.0,
        min(instance.radii.x, instance.radii.y) > 0.0,
        instance.flags.x > 0.5,
    );
    let pad = select(0.0, 1.0, has_radius);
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
    output.color = instance.color;
    output.radii = instance.radii;
    output.clip = instance.clip;
    output.clip_head = instance.clip_head;
    output.stroke = instance.stroke;
    output.flags = instance.flags;
    return output;
}

// Exact analytical area of a 1x1 square pixel clipped by a half-plane with
// unit normal `normal` at signed distance `dist` (negative inside).
//
// Along horizontal/vertical edges this reduces to `clamp(0.5 - dist, 0, 1)`
// so pixel-aligned straight lines remain razor sharp; along curved corners it
// integrates the true rotated pixel footprint (up to sqrt(2) at 45 degrees),
// eliminating staircase aliasing without blurring straight borders.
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
    let q = abs(point) - box_size;
    let normalized = q / radii;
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
    let point = input.local - half_size;
    var coverage = 0.0;
    var elliptical = false;
    var ellipse_dist = 0.0;
    var ellipse_normal = vec2<f32>(1.0, 0.0);
    var resolved_radii = max(input.radii, vec4<f32>(0.0));

    if (input.flags.x > 0.5) {
        let radii = min(max(input.radii.xy, vec2<f32>(0.0)), half_size);
        if (radii.x <= 0.0 || radii.y <= 0.0 || abs(radii.x - radii.y) < 0.01) {
            let radius = min(radii.x, radii.y);
            resolved_radii = vec4<f32>(radius, radius, radius, radius);
            coverage = corners_coverage(point, half_size, resolved_radii);
        } else {
            elliptical = true;
            let box_size = half_size - radii;
            let distance = ellipse_distance(point, box_size, radii);
            let dx = ellipse_distance(point + vec2<f32>(0.5, 0.0), box_size, radii)
                - ellipse_distance(point - vec2<f32>(0.5, 0.0), box_size, radii);
            let dy = ellipse_distance(point + vec2<f32>(0.0, 0.5), box_size, radii)
                - ellipse_distance(point - vec2<f32>(0.0, 0.5), box_size, radii);
            let grad = vec2<f32>(dx, dy);
            let gradient = max(length(grad), 0.0001);
            ellipse_dist = distance / gradient;
            ellipse_normal = abs(grad) / gradient;
            coverage = box_coverage(ellipse_dist, ellipse_normal);
        }
    } else {
        coverage = corners_coverage(point, half_size, resolved_radii);
    }

    let st = max(input.stroke, vec4<f32>(0.0));
    let max_stroke = max(max(st.x, st.y), max(st.z, st.w));
    if (max_stroke > 0.0) {
        let uniform_stroke = abs(st.x - st.y) < 0.001
            && abs(st.x - st.z) < 0.001
            && abs(st.x - st.w) < 0.001;
        if (uniform_stroke) {
            let stroke_width = clamp(st.x, 0.0, min(half_size.x, half_size.y));
            if (elliptical) {
                let inner = box_coverage(ellipse_dist + stroke_width, ellipse_normal);
                coverage = max(coverage - inner, 0.0);
            } else {
                let inner_half = max(half_size - vec2<f32>(stroke_width, stroke_width), vec2<f32>(0.0));
                if (inner_half.x > 0.0 && inner_half.y > 0.0) {
                    let inner_r = max(resolved_radii - vec4<f32>(stroke_width), vec4<f32>(0.0));
                    let inner = corners_coverage(point, inner_half, inner_r);
                    coverage = max(coverage - inner, 0.0);
                }
            }
        } else {
            // Per-side inset stroke: top=st.x, right=st.y, bottom=st.z, left=st.w
            let inner_size = max(input.size - vec2<f32>(st.w + st.y, st.x + st.z), vec2<f32>(0.0));
            if (inner_size.x > 0.0 && inner_size.y > 0.0) {
                let inner_half = inner_size * 0.5;
                let inner_center = vec2<f32>(st.w, st.x) + inner_half;
                let inner_point = input.local - inner_center;
                let base_r = select(resolved_radii, vec4<f32>(min(input.radii.x, input.radii.y)), input.flags.x > 0.5);
                let inner_r = vec4<f32>(
                    max(base_r.x - max(st.w, st.x), 0.0),
                    max(base_r.y - max(st.y, st.x), 0.0),
                    max(base_r.z - max(st.y, st.z), 0.0),
                    max(base_r.w - max(st.w, st.z), 0.0),
                );
                let inner = corners_coverage(inner_point, inner_half, inner_r);
                coverage = max(coverage - inner, 0.0);
            }
        }
    }

    coverage = coverage * clip_cov;
    if (coverage <= 0.0) {
        discard;
    }
    let alpha = input.color.a * coverage;
    if (alpha <= 0.0) {
        discard;
    }
    return vec4<f32>(input.color.rgb * alpha, alpha);
}
