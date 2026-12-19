@group(0) @binding(3) var aa_tex1: texture_2d<f32>;
@group(0) @binding(4) var aa_tex2: texture_2d<f32>;
@group(0) @binding(5) var aa_tex3: texture_2d<f32>;

fn aa_input(slot:u32, uv:vec2f)->vec4f {
    if any(uv<vec2f(0.)) || any(uv>vec2f(1.)) { return vec4f(0.); }
    switch slot {
        case 0u: { return aa_sample(uv); }
        case 1u: { return textureSampleLevel(aa_tex1,aa_sampler,uv,0.); }
        case 2u: { return textureSampleLevel(aa_tex2,aa_sampler,uv,0.); }
        case 3u: { return textureSampleLevel(aa_tex3,aa_sampler,uv,0.); }
        default: { return vec4f(0.); }
    }
}
