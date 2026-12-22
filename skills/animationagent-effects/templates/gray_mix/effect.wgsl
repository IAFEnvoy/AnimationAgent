fn aa_effect(color: vec4f, uv: vec2f, ctx: AaContext) -> vec4f {
    let y = dot(color.rgb, vec3f(0.2126, 0.7152, 0.0722));
    return vec4f(mix(color.rgb, vec3f(y), ctx.params[0].x), color.a);
}
