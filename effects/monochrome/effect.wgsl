fn aa_effect(color: vec4f, uv: vec2f, ctx: AaContext) -> vec4f {
    let gray = dot(color.rgb, vec3f(0.299, 0.587, 0.114));
    return vec4f(mix(color.rgb, vec3f(gray), ctx.params[0].x), color.a);
}
