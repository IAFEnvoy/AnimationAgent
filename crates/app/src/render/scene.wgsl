struct Raster {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
    @location(1) tint: vec4f,
    @location(2) local: vec3f,
    @location(3) fx: vec4f,
    @location(4) mask: vec4f,
    @location(5) light: vec4f,
    @location(6) rgb: vec4f,
    @location(7) screen: vec2f,
}
@group(0) @binding(0) var img: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
struct Illumination {
    ambient:vec4f,
    position:array<vec4f,8>,
    color:array<vec4f,8>,
    cone:array<vec4f,8>,
}
@group(1) @binding(0) var<uniform> lamps:Illumination;
struct Clip { x:vec4f,y:vec4f }
@group(1) @binding(1) var<storage,read> clips:array<Clip>;
@vertex
fn vertex(@builtin(vertex_index) i:u32,
    @location(0) a:vec4f,@location(1) b:vec4f,@location(2) tint:vec4f,
    @location(3) ma:vec4f,@location(4) mb:vec4f,@location(5) fx:vec4f,
    @location(6) light:vec4f,@location(7) rgb:vec4f,@location(8) row0:vec4f,@location(9) row1:vec4f)->Raster{
    var uv=array<vec2f,6>(vec2f(0,0),vec2f(1,0),vec2f(0,1),vec2f(0,1),vec2f(1,0),vec2f(1,1))[i%6u];
    var pos=uv;
    if fx.x==5. || fx.x==6. {
        let grid=max(1u,u32(fx.z));
        let cell=i/6u;
        let node=vec2f(f32(cell%grid),f32(cell/grid))+uv;
        uv=node/f32(grid);
        if fx.x==6. {
            pos=aa_ribbon_position(uv,node,fx,rgb);
        } else {
            pos=aa_wave_position(uv,node,fx,rgb);
        }
    }
    if fx.x==10. {
        // Break the original grid into independently moving triangular fragments.
        let grid=rgb.xw;
        let columns=u32(grid.x);
        let cell=i/6u;
        let coord=vec2f(f32(cell%columns),f32(cell/columns));
        let half_id=select(0.,1.,i%6u>=3u);
        let center=(coord+vec2f((1.+half_id)/3.))/grid;
        uv=(coord+uv)/grid;
        pos=aa_fragments(uv,i,center,fx,rgb);
    }
    if fx.x==9. || fx.x==8. {
        uv=(uv-.5)*(1.+2.*fx.zw)+.5;
        pos=uv;
    }
    let v=vec3f(pos-0.5,1);
    let xy=vec2f(dot(a.xyz,v),dot(b.xyz,v));
    let screen=vec3f(xy,1.);
    let projected=vec2f(dot(row0.xyz,screen),dot(row1.xyz,screen));
    return Raster(vec4f(projected.x*2-1,1-projected.y*2,0,1),uv,tint,ma.xyz,fx,vec4f(ma.w,mb.w,a.w,b.w),light,rgb,xy);
}
fn shade(v:Raster)->vec4f{
    var uv=v.uv;
    let kind=v.fx.x;
    let px=textureSampleLevel(img,samp,uv,0);
    var color=px*v.tint;
    if v.local.y>.5{color=vec4f(color.rgb/max(px.a,.00001),color.a);}
    if kind==14. {
        color=vec4f(clamp(color.rgb*v.fx.yzw+v.rgb.xyz,vec3f(0.),vec3f(1.)),color.a);
    }
    if kind==13. {
        // Straight RGB. Signed dominance threshold: green (+), blue (-).
        var c=color.rgb;
        if v.fx.y!=0. {
            let green=v.fx.y>0.;
            let primary=select(c.b,c.g,green);
            let other=max(c.r,select(c.g,c.b,green));
            let excess=max(primary-other,0.);
            let threshold=abs(v.fx.y);
            let matte=smoothstep(max(0.,threshold-v.fx.z),min(1.,threshold+v.fx.z),excess);
            color.a*=1.-matte;
            c-=select(vec3f(0.,0.,1.),vec3f(0.,1.,0.),green)*excess*v.fx.w;
        }
        let gray=dot(c,vec3f(.299,.587,.114));
        c=mix(vec3f(gray),c,v.rgb.z);
        c=(c-.5)*v.rgb.y+.5+v.rgb.x+vec3f(v.rgb.w,0.,-v.rgb.w);
        color=vec4f(clamp(c,vec3f(0.),vec3f(1.)),color.a);
    }
    var coverage=1.;
    var ci=u32(round(v.mask.x));
    while ci<u32(round(v.mask.y)){
        let end=ci+1u+u32(clips[ci].x.x);
        ci+=1u;
        var unionAlpha=0.;
        while ci<end {
            let clip=clips[ci];
            ci+=1u;
            let point=vec3f(v.screen,1.);
            let local=vec2f(dot(clip.x.xyz,point),dot(clip.y.xyz,point));
            if any(abs(local)>vec2f(.5)){continue;}
            if clip.x.w==1 || (clip.x.w==2 && length(local)<=.5){unionAlpha=1.;}
            if clip.x.w>=3 {
                let base=u32(clips[0].x.x+clip.x.w-3.);
                let size=vec2u(clips[base].x.xy);
                let p=min(vec2u((local+.5)*vec2f(size)),size-1u);
                let index=p.x+p.y*size.x;
                let block=clips[base+1u+index/24u];
                let word=select(block.x,block.y,index%24u>=12u);
                let byte=(u32(word[(index/3u)%4u])>>((index%3u)*8u))&255u;
                unionAlpha=max(unionAlpha,f32(byte)/255.);
            }
        }
        if unionAlpha<=0.{discard;}
        coverage*=unionAlpha;
    }
    let shapeAlpha=select(1.,1.-smoothstep(.49,.5,length(uv-.5)),v.local.x>.5);
    color.a*=shapeAlpha;
    if kind==2 || kind==3 || kind==12 {
        let q=(uv-v.fx.zw)/max(v.mask.zw,vec2f(0.0001));
        let d=select(length(q),max(abs(q.x),abs(q.y)),kind==3);
        let edge=max(length(vec2f(dpdx(d),dpdy(d))),0.000001);
        if kind==12 {
            let t=clamp(1.-2.*d,0.,1.);
            color.a*=select(select(t,t*t,v.fx.y==1.),smoothstep(0.,1.,t),v.fx.y==2.);
            if any(v.mask.zw<=vec2f(0.)){color.a=0.;}
        } else if all(v.mask.zw>vec2f(0.)) {
            color.a*=smoothstep(0.5-min(0.5,v.fx.y*edge),0.5+edge,d);
        }
    }
    if kind==11 {
        let radius=clamp(v.fx.y,0.,min(v.fx.z,v.fx.w)*0.5);
        let q=(abs(uv-.5)-.5)*v.fx.zw+radius;
        color.a*=1.-smoothstep(-.5,.5,length(max(q,vec2f(0.)))+min(max(q.x,q.y),0.)-radius);
    }
    if kind==4 {color.a*=pow(max(0.,1-2*length(uv-0.5)),2);}
    if kind==7 {
        color=aa_stone(uv,v.rgb,color);
    }
    if kind==8 && v.fx.y>0. {
        color=aa_glow(uv,v.fx,v.rgb,v.tint,px,shapeAlpha,v.local.x,color,img,samp);
    }
    if kind==9 {
        color=aa_motion(uv,v.rgb,v.tint,v.local.xy,img,samp);
    }
    if kind==10 {color.a*=pow(max(0.,1.-v.rgb.z),2.);}
    if v.light.x>0 {
        var energy=0.0;
        var tint=vec3f(0.);
        for(var i=0u;i<u32(lamps.ambient.w);i++){
            let p=lamps.position[i];
            let delta=(v.screen-p.xy)*v.light.yz;
            let d=length(delta);
            var intensity=p.w*(1.-smoothstep(0.45*p.z,p.z,d));
            let cone=lamps.cone[i];
            if cone.w>0. && d>0.001 {
                intensity*=smoothstep(cone.z-cone.w,cone.z,dot(delta/d,cone.xy));
            }
            energy+=intensity;
            tint+=lamps.color[i].rgb*intensity;
        }
        let t=clamp(energy,0.,1.);
        let luma=dot(color.rgb,vec3f(.299,.587,.114));
        let base=mix(color.rgb*lamps.ambient.xyz,color.rgb,mix(t,pow(t,.75),.35));
        color=vec4f(base+tint*(.26-.016*luma),color.a);
    }
    if kind!=8 && kind!=9 && (any(uv<vec2f(0)) || any(uv>vec2f(1))){discard;}
    color.a*=coverage;
    return color;
}
@fragment
fn fragment(v:Raster)->@location(0) vec4f{
    let color=shade(v);
    if v.light.w>0. || v.local.z>.5 {return vec4f(color.rgb*color.a,color.a);}
    return color;
}

// Only draws needing destination samples bind this snapshot. RGB in the
// render target is premultiplied; the fixed-function stage applies source-over.
@group(2) @binding(0) var backdrop: texture_2d<f32>;
fn blend_rgb(b:vec3f,s:vec3f,mode:u32)->vec3f {
    let one=vec3f(1.);
    let half_rgb=vec3f(.5);
    switch mode {
        case 1u: {return b*s;}
        case 4u: {return select(2.*b*s,one-2.*(one-b)*(one-s),b>half_rgb);}
        case 5u: {return select(2.*b*s,one-2.*(one-b)*(one-s),s>half_rgb);}
        case 6u: {
            let d=select(((16.*b-vec3f(12.))*b+vec3f(4.))*b,sqrt(b),b>vec3f(.25));
            return select(b-(one-2.*s)*b*(one-b),b+(2.*s-one)*(d-b),s>half_rgb);
        }
        case 7u: {return min(b,s);}
        case 8u: {return max(b,s);}
        case 9u: {return abs(b-s);}
        case 10u: {return b+s-2.*b*s;}
        case 11u: {return min(one,b+s);}
        case 12u: {return max(vec3f(0.),b+s-one);}
        case 13u: {return min(one,b/max(one-s,vec3f(.000001)));}
        case 14u: {return one-min(one,(one-b)/max(s,vec3f(.000001)));}
        default: {return s;}
    }
}
@fragment
fn blend_fragment(v:Raster)->@location(0) vec4f {
    let src=shade(v);
    let dst=textureLoad(backdrop,vec2i(v.pos.xy),0);
    let b=clamp(dst.rgb/max(dst.a,.000001),vec3f(0.),vec3f(1.));
    let s=clamp(src.rgb,vec3f(0.),vec3f(1.));
    return vec4f(mix(s,blend_rgb(b,s,u32(round(v.light.w))),dst.a),src.a);
}
