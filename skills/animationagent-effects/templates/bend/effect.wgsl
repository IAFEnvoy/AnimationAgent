fn aa_deform(uv: vec2f, i: u32, ctx: AaContext) -> vec3f {
    let dx = ctx.params[0].x * sin(uv.y * 3.14159265);
    return vec3f(dx, 0.0, 1.0);
}
