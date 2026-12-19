fn aa_ribbon_position(uv:vec2f,node:vec2f,fx:vec4f,rgb:vec4f)->vec2f{
    var pos=uv;
    let delta=sin(node.yx*rgb.z+fx.y)*rgb.xy*pow(uv.yx,vec2f(fx.w));
    if rgb.w!=1. {pos.x+=delta.x;}
    if rgb.w!=0. {pos.y+=delta.y;}
    return pos;
}

// AA package entry
fn aa_deform(uv:vec2f,i:u32,ctx:AaContext)->vec3f{
    let p=ctx.params[0];
    let b=ctx.params[1];
    let phase=ctx.frame.z*6.283185*p.y*p.z;
    let pos=aa_ribbon_position(uv,round(uv*ctx.grid.xy),vec4f(0.,phase,b.x,b.y),vec4f(p.x/ctx.grid.zw,b.z,round(p.w)));
    return vec3f((pos-uv)*ctx.grid.zw,1.);
}
