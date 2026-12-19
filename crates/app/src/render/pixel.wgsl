@vertex
fn aa_vertex(@builtin(vertex_index) index:u32)->AaVertex{
    let corners=array<vec2f,3>(vec2f(-1,-1),vec2f(3,-1),vec2f(-1,3));
    let pos=corners[index];
    return AaVertex(vec4f(pos,0,1),pos*vec2f(.5,-.5)+.5,1.);
}
@fragment
fn aa_fragment(v:AaVertex)->@location(0) vec4f{
    let uv=(v.uv-.5)*(1.+2.*aa_context.info.zw/aa_context.grid.zw)+.5;
    return aa_premul(aa_effect(aa_sample(uv),uv,aa_context));
}
