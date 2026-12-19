fn aa_effect(color:vec4f, uv:vec2f, ctx:AaContext)->vec4f {
    let px = ctx.params[0].x / ctx.grid.zw;
    let axis = select(vec2f(0.,px.y), vec2f(px.x,0.), ctx.info.x == 0.);
    return 0.5*color + 0.25*(aa_sample(uv-axis)+aa_sample(uv+axis));
}
