fn aa_glow(uv:vec2f,fx:vec4f,rgb:vec4f,tint:vec4f,px:vec4f,shapeAlpha:f32,ellipse:f32,inputColor:vec4f,img:texture_2d<f32>,samp:sampler)->vec4f{
    var color=inputColor;
    let distance=fx.y;
    let step=min(round(2.e7/distance)*1.e-7,6.2831853);
    let directions=ceil(6.2831853/step);
    let pixel=fx.zw/distance;
    var halo=0.;
    if any(uv<vec2f(0.))||any(uv>vec2f(1.)){color=vec4f(0.);}
    let coverage=select(px.a*shapeAlpha,0.,any(uv<vec2f(0.))||any(uv>vec2f(1.)));
    if coverage<1. {
        for(var j=0;j<i32(directions);j++){
        let angle=f32(j)*step;
        let ray=vec2f(cos(angle),sin(angle))*pixel;
        for(var k=1;k<=i32(distance);k++){
            let q=uv+ray*f32(k);
            let alpha=textureSampleLevel(img,samp,q,0).a;
            let edge=clamp((min(q,1.-q)/pixel)+.5,vec2f(0.),vec2f(1.));
            let shape=select(edge.x*edge.y,1.-smoothstep(.49,.5,length(q-.5)),ellipse>.5);
            halo+=alpha*shape*(distance+1.-f32(k));
        }
        }
    }
    let ratio=halo/(directions*distance*(distance+1.)*.5);
    let glow=(1.-coverage)*min(1.,ratio*rgb.w)*tint.a;
    let alpha=color.a+glow;
    color=vec4f((color.rgb*color.a+rgb.xyz*glow)/max(alpha,.00001),alpha);
    return color;
}

// AA package entry
fn aa_effect(c:vec4f,uv:vec2f,ctx:AaContext)->vec4f{
    let p=ctx.params[0];
    let size=round(p.x);
    if size<=0. {return c;}
    let result=aa_glow(uv,vec4f(8.,size,size/ctx.grid.zw),vec4f(p.zw,ctx.params[1].x,p.y),vec4f(1.),c,1.,0.,vec4f(c.rgb/max(c.a,.00001),c.a),aa_source,aa_sampler);
    return vec4f(result.rgb*result.a,result.a);
}
