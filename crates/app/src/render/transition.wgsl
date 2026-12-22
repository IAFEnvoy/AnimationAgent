@group(0) @binding(0) var incoming: texture_2d<f32>;
@group(0) @binding(1) var outgoing: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;
// mode, entry progress, exit opacity, has previous scene
@group(0) @binding(3) var<uniform> params: vec4f;
const black = vec4f(0., 0., 0., 1.);

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let points = array(vec2f(-1., -1.), vec2f(3., -1.), vec2f(-1., 3.));
    return vec4f(points[i], 0., 1.);
}
fn next_color(uv: vec2f) -> vec4f {
    return textureSampleLevel(incoming, linear_sampler, uv, 0.);
}
fn prev_color(uv: vec2f) -> vec4f {
    if params.w == 0. { return black; }
    return textureSampleLevel(outgoing, linear_sampler, uv, 0.);
}
fn transition_color(uv: vec2f) -> vec4f {
    let mode = u32(params.x);
    let t = params.y;
    if mode == 0u { return next_color(uv); }
    if mode == 1u { return mix(black, next_color(uv), t); }
    if mode == 2u { return mix(prev_color(uv), next_color(uv), t); }
    let eased = smoothstep(0., 1., t);
    if mode >= 3u && mode <= 6u {
        let directions = array(vec2f(-1.,0.), vec2f(1.,0.), vec2f(0.,-1.), vec2f(0.,1.));
        let dir = directions[mode - 3u];
        let src = uv - dir * eased;
        if all(src >= vec2f(0.)) && all(src < vec2f(1.)) { return prev_color(src); }
        return next_color(src + dir);
    }
    if mode == 9u || mode == 10u {
        let center = vec2f(0.5);
        let zoom = select(1. - eased, eased, mode == 9u);
        let enlarged = center + (uv - center) / (1. + zoom);
        let inset = center + (uv - center) / (0.5 + 0.5 * zoom);
        let inside = all(inset >= vec2f(0.)) && all(inset < vec2f(1.));
        if mode == 9u {
            let bg = prev_color(enlarged);
            return mix(bg, next_color(inset), select(0., eased, inside));
        }
        let bg = next_color(enlarged);
        return mix(bg, prev_color(inset), select(0., 1. - eased, inside));
    }
    let color = select(black, vec4f(1.), mode == 7u);
    let intensity = 1. - abs(2. * t - 1.);
    let pulse = select(intensity * intensity * intensity, intensity, mode == 11u);
    return mix(select(prev_color(uv), next_color(uv), t >= 0.5), color, pulse);
}
@fragment fn fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let uv = pos.xy / vec2f(textureDimensions(incoming));
    return mix(black, transition_color(uv), params.z);
}
