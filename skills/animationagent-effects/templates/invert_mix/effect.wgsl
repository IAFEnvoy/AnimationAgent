fn aa_effect(c: vec4f, uv: vec2f, ctx: AaContext) -> vec4f {
    let t = ctx.grid.y;
    if u32(ctx.grid.x) == 4u {
        return mix(c, vec4f(c.aaa - c.rgb, c.a), t);
    }
    return mix(c, aa_input(1u, uv), t);
}
