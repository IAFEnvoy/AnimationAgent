fn aa_effect(color: vec4f, uv: vec2f, ctx: AaContext) -> vec4f {
    let tint = vec3f(
        dot(color.rgb, vec3f(.393, .769, .189)),
        dot(color.rgb, vec3f(.349, .686, .168)),
        dot(color.rgb, vec3f(.272, .534, .131))
    );
    return vec4f(mix(color.rgb, min(tint, vec3f(color.a)), ctx.params[0].x), color.a);
}
