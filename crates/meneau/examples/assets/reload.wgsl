@vertex fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let corners = array(vec2f(-1, -1), vec2f(3, -1), vec2f(-1, 3));
    return vec4f(corners[i], 0, 1);
}

@fragment fn fs_main() -> @location(0) vec4f {
    return vec4f(0.18, 0.64, 0.79, 1);
}
