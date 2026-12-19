// Linear interpolation in the host's premultiplied RGBA8 color space.
fn aa_effect(color: vec4f, uv: vec2f, ctx: AaContext) -> vec4f {
    let inverted = vec3f(color.a) - color.rgb;
    return vec4f(mix(color.rgb, inverted, ctx.params[0].x), color.a);
}
