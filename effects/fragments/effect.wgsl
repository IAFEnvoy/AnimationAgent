// Integer mixing avoids device-dependent sin hashes for shard velocities.
fn shard_sample(id:u32)->f32{
    var x=id*747796405u+2891336453u;
    x=((x>>((x>>28u)+4u))^x)*277803737u;
    return f32(((x>>22u)^x)>>8u)/16777216.;
}
fn aa_fragments(uv:vec2f,i:u32,center:vec2f,fx:vec4f,rgb:vec4f)->vec2f{
    let id=(u32(fx.y)<<16u)+(i/3u)*4u;
    let t=rgb.z;
    let unit=min(fx.z,fx.w);
    let radial=(center-.5)*fx.zw;
    let heading=atan2(radial.y,radial.x)+(shard_sample(id)-.5)*1.1;
    let speed=.35+.65*shard_sample(id+1u);
    let velocity=unit*rgb.y*(speed*vec2f(cos(heading),sin(heading))-vec2f(0.,.35*shard_sample(id+2u)));
    let travel=velocity*t+vec2f(0.,.65*unit*t*t);
    let angular=(shard_sample(id+3u)-.5)*t*9.;
    let axis=vec2f(cos(angular),sin(angular));
    let local=(uv-center)*fx.zw;
    let spun=vec2f(dot(local,axis*vec2f(1.,-1.)),dot(local,axis.yx));
    return center+(spun+travel)/fx.zw;
 }

// AA package entry
fn aa_deform(uv:vec2f,i:u32,ctx:AaContext)->vec3f{
    let grid=ctx.grid.xy;
    let cell=i/6u;
    let coord=vec2f(f32(cell%u32(grid.x)),f32(cell/u32(grid.x)));
    let center=(coord+vec2f(select(1.,2.,i%6u>=3u)/3.))/grid;
    let p=ctx.params[0];
    let t=ctx.frame.w;
    let pos=aa_fragments(uv,i,center,vec4f(10.,round(p.z),ctx.grid.zw),vec4f(grid.x,p.y*.05,t,grid.y));
    return vec3f((pos-uv)*ctx.grid.zw,(1.-t)*(1.-t));
}
