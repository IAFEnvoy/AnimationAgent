fn aa_effect(color:vec4f, uv:vec2f, ctx:AaContext)->vec4f {
    if ctx.info.x < 2. {
        let step = select(vec2f(1.,0.),vec2f(0.,1.),ctx.info.x==1.) / ctx.grid.zw;
        var sum = vec4f(0.);
        for (var i = 0u; i < 5u; i++) {
            sum += aa_sample(uv + (f32(i)-2.) * step);
        }
        return sum * 0.2;
    }
    let blur = 0.5*(aa_input(1u,uv)+aa_input(2u,uv));
    return mix(color,blur,ctx.params[0].x);
}
