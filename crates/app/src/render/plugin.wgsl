// Host-owned interface for the single-input, zero-padding pixel interface.
struct AaContext {
    // Input width, height, local time in seconds, normalized progress.
    frame: vec4f,
    params: array<vec4f, 4>,
}
@group(0) @binding(0) var aa_source: texture_2d<f32>;
@group(0) @binding(1) var<uniform> aa_context: AaContext;

@vertex
fn aa_vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let corners = array<vec2f, 3>(vec2f(-1, -1), vec2f(3, -1), vec2f(-1, 3));
    return vec4f(corners[index], 0, 1);
}

@fragment
fn aa_fragment(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let pixel = textureLoad(aa_source, vec2i(pos.xy), 0);
    let result = aa_effect(pixel, pos.xy / aa_context.frame.xy, aa_context);
    let alpha = clamp(result.a, 0., 1.);
    return vec4f(clamp(result.rgb, vec3f(0.), vec3f(alpha)), alpha);
}
