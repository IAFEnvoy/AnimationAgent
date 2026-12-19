fn aa_motion(uv:vec2f,rgb:vec4f,tint:vec4f,local:vec2f,img:texture_2d<f32>,samp:sampler)->vec4f{
    var color=vec4f(0.);
    let taps=i32(rgb.z);
    var sum=vec4f(0.);
    for(var j=0;j<taps;j++){
        let bias=select(2.*f32(j)/f32(max(taps-1,1))-1.,0.,j==taps-1);
        let q=uv+rgb.xy*bias;
        if all(q>=vec2f(0.))&&all(q<=vec2f(1.)){
        let pixel=textureSampleLevel(img,samp,q,0);
        let opacity=pixel.a*select(1.,1.-smoothstep(.49,.5,length(q-.5)),local.x>.5);
        sum+=vec4f(pixel.rgb*select(opacity,1.,local.y>.5),opacity);
        }
    }
    color=vec4f(sum.rgb/max(sum.a,.00001),sum.a/f32(taps))*tint;
    return color;
}

// AA package entry
fn aa_effect(c:vec4f,uv:vec2f,ctx:AaContext)->vec4f{
    let p=ctx.params[0];
    let result=aa_motion(uv,vec4f(.5*p.xy/ctx.grid.zw,round(p.z),0.),vec4f(1.),vec2f(0.,1.),aa_source,aa_sampler);
    return vec4f(result.rgb*result.a,result.a);
}
