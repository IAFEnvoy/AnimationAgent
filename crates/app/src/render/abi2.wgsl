struct AaContext {
    frame: vec4f, // texture width, height, local seconds, progress
    params: array<vec4f,4>,
    info: vec4f, // pass index, pass count, padding x and y
    grid: vec4f, // columns, rows, logical input width and height
}
@group(0) @binding(0) var aa_source: texture_2d<f32>;
@group(0) @binding(1) var<uniform> aa_context: AaContext;
@group(0) @binding(2) var aa_sampler: sampler;
struct AaVertex {
    @builtin(position) position:vec4f,
    @location(0) uv:vec2f,
    @location(1) opacity:f32,
}
fn aa_sample(uv:vec2f)->vec4f {
    let c=textureSampleLevel(aa_source,aa_sampler,uv,0.);
    return select(c,vec4f(0.),any(uv<vec2f(0.))||any(uv>vec2f(1.)));
}
fn aa_premul(c:vec4f)->vec4f{
    let a=clamp(c.a,0.,1.);
    return vec4f(clamp(c.rgb,vec3f(0.),vec3f(a)),a);
}
