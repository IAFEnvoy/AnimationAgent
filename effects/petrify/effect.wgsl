fn random2(p:vec2f)->f32{return fract(sin(fma(p.x,12.9898,p.y*78.233))*43758.5453);}
fn stone_noise(p:vec2f)->f32{
    let base=floor(p);
    let weight=smoothstep(vec2f(0.),vec2f(1.),fract(p));
    let low=mix(random2(base),random2(base+vec2f(1.,0.)),weight.x);
    let high=mix(random2(base+vec2f(0.,1.)),random2(base+vec2f(1.)),weight.x);
    return mix(low,high,weight.y);
}
fn aa_stone(uv:vec2f,rgb:vec4f,inputColor:vec4f)->vec4f{
    var color=inputColor;
    let grain=.8+.4*stone_noise(uv*10.+rgb.y);
    let edge=1.-1.2*rgb.x+.05*stone_noise(uv*20.);
    let gray=dot(color.rgb,vec3f(.299,.587,.114));
    let stone=mix(color.rgb,vec3f(gray),rgb.z)*vec3f(.376,.396,.416)*1.5*grain;
    color=vec4f(mix(color.rgb,stone,clamp(smoothstep(edge,edge+.1,uv.y)*rgb.w,0.,1.)),color.a);
    return color;
}

// AA package entry
fn aa_effect(c:vec4f,uv:vec2f,ctx:AaContext)->vec4f{
    let p=ctx.params[0];
    let result=aa_stone(uv,vec4f(ctx.frame.w,p.xyz),vec4f(c.rgb/max(c.a,.00001),c.a));
    return vec4f(result.rgb*c.a,c.a);
}
