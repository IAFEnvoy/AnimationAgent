fn aa_effect(c:vec4f,uv:vec2f,ctx:AaContext)->vec4f {
    let op=u32(ctx.grid.x);
    let t=ctx.grid.y;
    let b=aa_input(1u,uv);
    switch op {
        case 1u: { return mix(c,b,t); }
        case 2u: { return c + b*t*(1.-c.a); }
        case 3u: { return c*mix(1.,b.a,t); }
        case 4u: { return mix(c,vec4f(c.aaa-c.rgb,c.a),t); }
        case 5u: { return c+b*t; }
        default: { return c; }
    }
}
