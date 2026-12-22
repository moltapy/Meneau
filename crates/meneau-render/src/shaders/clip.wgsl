
// Rounded ancestors retain their own bounds. The instance supplies the
// rectangular intersection and the one-based index of the innermost arc.
struct RoundedClip {
    bounds: vec4<f32>,
    radii: vec4<f32>,
    parent: vec4<f32>,
}
@group(1) @binding(0) var<storage, read> arcs: array<RoundedClip>;

fn rounded_clip_coverage(pos: vec2<f32>, clip: vec4<f32>, head: vec4<f32>) -> f32 {
    if (any(pos < clip.xy) || any(pos >= clip.zw)) {
        return 0.0;
    }
    var coverage = 1.0;
    var index = u32(head.x);
    while (index > 0u && coverage > 0.0) {
        let arc = arcs[index - 1u];
        coverage = min(coverage, shape_clip_coverage(pos, arc.bounds, arc.radii));
        index = u32(arc.parent.x);
    }
    return coverage;
}
