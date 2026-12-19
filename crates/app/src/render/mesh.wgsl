@vertex
fn aa_vertex(@builtin(vertex_index) i:u32)->AaVertex{
    let ctx=aa_context;
    let col=u32(ctx.grid.x);
    let cell=i/6u;
    let corner=array<vec2f,6>(vec2f(0,0),vec2f(1,0),vec2f(0,1),vec2f(0,1),vec2f(1,0),vec2f(1,1))[i%6u];
    let node=vec2f(f32(cell%col),f32(cell/col))+corner;
    let uv=node/ctx.grid.xy;
    let result=aa_deform(uv,i,ctx);
    let pad=ctx.info.zw;
    let size=ctx.grid.zw;
    let local=((uv-.5)*size+clamp(result.xy,-pad,pad))/(size+2.*pad);
    return AaVertex(vec4f(local*vec2f(2.,-2.),0.,1.),uv,clamp(result.z,0.,1.));
}
@fragment
fn aa_fragment(v:AaVertex)->@location(0) vec4f{
    return aa_premul(aa_sample(v.uv)*v.opacity);
}
