use super::*;
fn filter_params(item: &mut Item, o: &V, width: f32, height: f32) {
    let mut fx = [0.; 4];
    if !st(o, "_fx").is_empty() {
        fx[0] = crate::effects::builtin(st(o, "_fx")).map_or(0., |b| b.shader as f32);
        fx[1] = n(o, "_phase", 0.);
    }
    item[5] = fx;
    let e = &o["_effectParams"];

    item[7] = match st(o, "_fx") {
        "wave" | "ribbon" => {
            let ribbon = o["_fx"] == "ribbon";
            item[5][2] = n(e, "segments", 10.).round().clamp(1., 100.);
            item[5][3] = if ribbon {
                n(e, "damping", 2.).max(0.01)
            } else {
                1.
            };
            [
                n(e, "amplitude", 10.) / width,
                n(e, "amplitude", 10.) / height,
                if ribbon { n(e, "phaseScale", 0.2) } else { 0.5 },
                match st(e, "direction") {
                    "both" => 2.,
                    "vertical" => 1.,
                    _ => 0.,
                },
            ]
        }
        "motion_blur" => {
            let (sin, cos) = n(e, "angle", 0.).to_radians().sin_cos();
            let v = n(e, "velocity", 0.);
            let (vx, vy) = if e["velocityX"].is_number() && e["velocityY"].is_number()
                || !e["velocity"].is_number()
            {
                (n(e, "velocityX", 0.), n(e, "velocityY", 0.))
            } else {
                (cos * v, sin * v)
            };
            let padding = vx.abs().max(vy.abs()).floor() + 1.;
            item[5][2] = padding / width;
            item[5][3] = padding / height;
            [
                vx * 0.5 / width,
                vy * 0.5 / height,
                n(e, "kernelSize", 5.).round().clamp(1., 2048.),
                0.,
            ]
        }
        "shatter" => {
            // Keep fragments close to square even for long captions.
            let density = n(e, "pieceCount", 5.).clamp(1., 20.) * 3.;
            let cells = |side: f32| (density * side / width.max(height)).round().max(1.);
            item[5][1] = n(e, "aaSeed", 1.).round().clamp(0., 65535.);
            item[5][2] = width;
            item[5][3] = height;
            [
                cells(width),
                n(e, "explodeForce", 10.).clamp(0., 100.) * 0.05,
                n(o, "_progress", 0.).clamp(0., 1.),
                cells(height),
            ]
        }
        "glow" => {
            let mut c = rgb(st(e, "color"));
            if !e["color"].is_string() {
                c = [1.; 4];
            }
            if let Some(color) = e["color"].as_u64() {
                c = rgb(&format!("#{:06x}", color & 0xffffff));
            }
            let radius = n(e, "size", 4.).round().clamp(0., 64.);
            item[5][1] = radius;
            item[5][2] = radius / width;
            item[5][3] = radius / height;
            c[3] = n(e, "intensity", 2.).max(0.);
            c
        }
        "petrify" => [
            n(o, "_progress", 0.),
            n(e, "seed", 17.),
            if e["grayScale"] == false { 0. } else { 1. },
            n(e, "intensity", 1.),
        ],
        _ => [0.; 4],
    };
}
fn vertices(item: &Item) -> u32 {
    let fx = item[5];
    match fx[0] as i32 {
        10 => 6 * item[7][0] as u32 * item[7][3] as u32,
        5 | 6 => 6 * (fx[2] as u32).pow(2),
        _ => 6,
    }
}
fn blend_code(mode: &str) -> f32 {
    match mode {
        "multiply" => 1.,
        "additive" => 2.,
        "screen" => 3.,
        "overlay" => 4.,
        "hardLight" => 5.,
        "softLight" => 6.,
        "darken" => 7.,
        "lighten" => 8.,
        "difference" => 9.,
        "exclusion" => 10.,
        "linearDodge" => 11.,
        "linearBurn" => 12.,
        "colorDodge" => 13.,
        "colorBurn" => 14.,
        _ => 0.,
    }
}
struct LayerPass {
    plugin: Option<plugins::EffectPass>,
    target: g::TextureView,
    draws: Vec<usize>,
    filter: bool,
}
fn isolated(o: &V) -> bool {
    o["type"] == "composite"
        && (o["compositeMode"] == "entity"
            || o["compositeMode"] != "union" && !arr(o, "_passes").is_empty())
}
fn container<'a>(o: &'a V, map: &HashMap<&'a str, &'a V>) -> &'a str {
    let mut id = st(o, "parentId");
    for _ in 0..map.len() {
        let Some(parent) = map.get(id) else { break };
        if isolated(parent) {
            return id;
        }
        id = st(parent, "parentId");
    }
    ""
}
pub(super) fn mask_layer<'a>(objects: &[V], mask: &'a V) -> Option<&'a str> {
    let id = st(mask, "aaMaskGroup");
    (!id.is_empty()
        && objects
            .iter()
            .any(|o| o["id"] == id && o["type"] == "composite")
        && within(objects, mask, id))
    .then_some(id)
}

fn valid_mask_target<'a>(
    objects: &[V],
    map: &HashMap<&'a str, &'a V>,
    mask: &'a V,
    target: &'a V,
) -> bool {
    // XFL contours live inside a mask layer (possibly in nested symbols).
    // The layer clips its siblings, so compare its outer pass with the target's.
    // A detached contour must not inherit its former layer's scope.
    let source = mask_layer(objects, mask)
        .and_then(|id| map.get(id))
        .copied()
        .unwrap_or(mask);
    let id = st(target, "id");
    !id.is_empty()
        && !matches!(st(target, "type"), "light" | "audio" | "camera")
        && container(source, map) == container(target, map)
        && !within(objects, mask, id)
        && !within(objects, target, st(mask, "id"))
}
#[test]
fn xfl_contours_clip_sibling_layers_only_in_their_current_pass() {
    let mut objects = vec![
        json!({"id":"mask-layer","type":"composite","compositeMode":"entity"}),
        json!({"id":"symbol","type":"composite","compositeMode":"entity","parentId":"mask-layer"}),
        json!({"id":"part","type":"mask","parentId":"symbol","aaMaskGroup":"mask-layer"}),
        json!({"id":"content","type":"composite","compositeMode":"entity"}),
        json!({"id":"other","type":"composite","compositeMode":"entity"}),
    ];
    for (part_parent, target_parent, valid) in [
        ("symbol", "", true),
        ("symbol", "other", false),
        ("other", "", false),
        ("mask-layer", "", true),
    ] {
        objects[2]["parentId"] = json!(part_parent);
        objects[3]["parentId"] = json!(target_parent);
        let map = objects.iter().map(|o| (st(o, "id"), o)).collect();
        assert_eq!(
            valid_mask_target(&objects, &map, &objects[2], &objects[3]),
            valid
        );
        assert!(!valid_mask_target(&objects, &map, &objects[2], &objects[0]));
    }
}
#[test]
fn masks_follow_current_hierarchy() {
    let scene = json!({"setup":{"objects":[
        {"id":"g","type":"composite","compositeMode":"entity"},
        {"id":"m","type":"mask","targetIds":["t"]},
        {"id":"t","type":"text"}]},"script":[
        {"type":"action","duration":500,"actions":[]},
        {"type":"action","duration":500,"actions":[{"type":"set_scene_structure","params":{"operations":[{"kind":"reparent","objectIds":["t"],"parentId":"g"}]}}]},
        {"type":"action","duration":500,"actions":[{"type":"set_scene_structure","params":{"operations":[{"kind":"reparent","objectIds":["m"],"parentId":"g"}]}}]}
    ]});
    for (time, valid) in [(100., true), (600., false), (1100., true), (600., false)] {
        let frame =
            crate::timeline::evaluate(std::path::Path::new("."), &V::Null, &scene, time, false);
        let objects = &frame.objects;
        let map: HashMap<_, _> = objects.iter().map(|o| (st(o, "id"), o)).collect();
        assert_eq!(map["m"]["targetIds"], json!(["t"]));
        assert_eq!(valid_mask_target(objects, &map, map["m"], map["t"]), valid);
    }
}
fn footprint(item: &Item) -> [f32; 2] {
    let e = item[7];
    match item[5][0] as i32 {
        5 | 6 => [
            if e[3] == 1. { 0. } else { e[0].abs() },
            if e[3] == 0. { 0. } else { e[1].abs() },
        ],
        8 | 9 => [item[5][2], item[5][3]],
        10 => {
            let [_, _, w, h] = item[5];
            // Shader launch speed <= one impulse, lift <= 0.35 impulse.
            let unit = w.min(h);
            let drift = unit * e[1] * e[2];
            // A vertex lies at most 2/3 of the cell diagonal from its centroid.
            let radius = (w / e[0]).hypot(h / e[3]) * (2. / 3.);
            let pad = |side: f32, count: f32, travel: f32| {
                ((travel + radius) / side - 1. / (3. * count)).max(0.)
            };
            [
                pad(w, e[0], drift),
                pad(
                    h,
                    e[3],
                    drift + (0.35 * drift).max(0.65 * unit * e[2].powi(2)),
                ),
            ]
        }
        _ => [0., 0.],
    }
}
// Crop in the group's coordinate space. Raster.screen stays in camera space for masks and lights.
fn group_bounds(base: Aff, items: &[Item], draws: &[usize]) -> Option<(Aff, f32, f32)> {
    if draws.is_empty() || (base.0 * base.4 - base.1 * base.3).abs() < 1e-14 {
        return None;
    }
    let inv = base.inv();
    let mut lo = [f32::INFINITY; 2];
    let mut hi = [f32::NEG_INFINITY; 2];
    for &idx in draws {
        let item = &items[idx];
        let [a, b, ..] = *item;
        let m = inv.mul(Aff(a[0], a[1], a[2], b[0], b[1], b[2]));
        let [x, y] = footprint(item);
        for dx in [-0.5 - x, 0.5 + x] {
            for dy in [-0.5 - y, 0.5 + y] {
                let p = m.xy(dx, dy);
                for axis in 0..2 {
                    lo[axis] = lo[axis].min(p[axis]);
                    hi[axis] = hi[axis].max(p[axis]);
                }
            }
        }
    }
    let [w, h] = [0, 1].map(|i| {
        let size = hi[i] - lo[i] + 4.;
        if (size - size.round()).abs() < 0.001 {
            size.round()
        } else {
            size.ceil()
        }
    });
    if !w.is_finite() || !h.is_finite() {
        return None;
    }
    Some((
        base.mul(Aff(w, 0., lo[0] - 2. + w / 2., 0., h, lo[1] - 2. + h / 2.)),
        w,
        h,
    ))
}
impl Renderer {
    pub(super) fn draw_layers(&mut self, root: &Path, p: &V, f: &Frame, capture: bool) {
        self.scratch_used.fill(false);
        if !capture {
            self.inspected = None;
        }
        let mut next_history = HashMap::new();
        if root != self.root {
            self.videos = Default::default();
            self.mask_cache = Default::default();
        }
        self.videos.begin_draw();
        if root != self.root || self.cache.len() > 192 {
            self.cache.clear();
            self.vector_bytes = 0;
            self.hit_maps.clear();
            self.fills = Default::default();
            self.root = root.to_path_buf();
        }
        if self
            .cache
            .keys()
            .filter(|k| k.starts_with("vector:"))
            .count()
            > 12
            || self.vector_bytes > 128 * 1024 * 1024
        {
            self.vector_bytes = 0;
            self.cache.retain(|k, _| !k.starts_with("vector:"));
            self.hit_maps.retain(|k, _| !k.starts_with("vector:"));
        }
        self.warning.clear();
        self.hits.clear();
        if !self.cache.contains_key("") {
            self.bind("", RgbaImage::from_pixel(1, 1, Rgba([255; 4])))
        }
        let cam = Aff::camera(&f.camera);
        let mut items: Vec<Item> = vec![];
        let mut batches: HashMap<&str, Vec<usize>> = HashMap::new();
        let mut textures = vec![];
        let mut passes = vec![];
        // Slots 0..2 alternate linear outputs, the next MAX-1 slots hold live graph branches.
        let mut retained = crate::effects::links::MAX + 1;
        let map: HashMap<_, _> = f.objects.iter().map(|o| (st(o, "id"), o)).collect();
        // Emit filtered entities after their descendants, preserving sibling paint order.
        let mut list = vec![];
        let mut open = vec![];
        for o in &f.objects {
            while open
                .last()
                .is_some_and(|g: &&V| !within(&f.objects, o, st(g, "id")))
            {
                list.push(open.pop().unwrap());
            }
            if isolated(o) {
                open.push(o)
            } else {
                list.push(o)
            }
        }
        list.extend(open.into_iter().rev());

        let mut subtitle;
        if self.deferred_subtitle.is_none()
            && !f.subtitle.is_empty()
            && f.subtitle_style["enabled"] != false
        {
            let (style, dw, dh, y) = crate::timeline::subtitles::layout(
                &f.subtitle_style,
                &f.subtitle,
                self.target.width(),
                self.target.height(),
            );
            subtitle = style;
            subtitle["x"] = json!(n(&f.camera, "x", 3360.) + n(&subtitle, "_center", 0.) / cam.0);
            subtitle["y"] = json!(n(&f.camera, "y", 1400.) + y / cam.4);
            subtitle["scaleX"] = json!(1. / (cam.0 * dw));
            subtitle["scaleY"] = json!(1. / (cam.4 * dh));
            list.push(&subtitle);
        }
        let world = |o: &V| {
            let mut parent = Aff(1., 0., 0., 0., 1., 0.);
            let mut alpha = 1.;
            let mut inside = false;
            let mut key = st(o, "parentId");
            for _ in 0..f.objects.len() {
                if key.is_empty() {
                    break;
                }
                let Some(a) = map.get(key) else { break };
                if a["visible"] == false || a["spawned"] == false {
                    alpha = 0.;
                    break;
                }
                inside |= isolated(a);
                if !inside {
                    alpha *= n(a, "alpha", 1.);
                }
                parent = Aff::local(a).mul(parent);
                key = st(a, "parentId");
            }
            let base = cam.mul(parent);
            let transform = base.mul(Aff::local(o)).mul(Aff(
                n(o, "width", 100.),
                0.,
                0.,
                0.,
                n(o, "height", 100.),
                0.,
            ));
            (transform, base, alpha)
        };
        // Uniform layout mirrors Illumination in scene.wgsl. Slot zero also carries the active count.
        let mut lights = [[0f32; 4]; 25];
        lights[0] = [1., 1., 1., 0.];
        let mut count = 0;
        for lamp in list
            .iter()
            .filter(|v| v["type"] == "light" && v["visible"] != false && v["spawned"] != false)
        {
            let (matrix, _, alpha) = world(lamp);
            if alpha <= 0. {
                continue;
            }
            let color = rgb(st(lamp, "lightColor"));
            let intensity = n(lamp, "lightIntensity", 1.) * alpha * n(lamp, "alpha", 1.);
            if lamp["lightType"] == "ambient" {
                for (channel, c) in lights[0][..3].iter_mut().zip(color) {
                    *channel = c * intensity
                }
                continue;
            }
            if count >= 8 {
                continue;
            }
            let phase = f.time * (0.003 + 0.05 * n(lamp, "flickerSpeed", 0.5));
            let power = intensity
                * (1. + n(lamp, "flicker", 0.) * (phase.sin() * 0.6 + (phase * 2.3).cos() * 0.4));
            lights[1 + count] = [
                matrix.2,
                matrix.5,
                n(lamp, "lightRadius", 500.).max(1.),
                power,
            ];
            lights[9 + count] = color;
            if lamp["directionMode"] == "cone" || lamp["lightType"] == "spot" {
                let a = n(lamp, "directionAngle", 0.) + (matrix.3 / cam.4).atan2(matrix.0 / cam.0);
                let limit = (n(lamp, "coneAngle", 100.).clamp(10., 360.) * 0.5)
                    .to_radians()
                    .cos();
                lights[17 + count] = [
                    a.cos(),
                    a.sin(),
                    limit,
                    (n(lamp, "softness", 0.15) * (1. - limit)).max(0.0001),
                ];
            }
            count += 1;
        }
        lights[0][3] = count as f32;
        let lighting = self
            .device
            .create_buffer_init(&g::util::BufferInitDescriptor {
                label: Some("scene lights"),
                contents: bytemuck::cast_slice(&lights),
                usage: g::BufferUsages::UNIFORM,
            });
        let mut masks = vec![[[0f32; 4]; 2]];
        let mut clip_pixels = Vec::new();
        let mut block_count = 0usize;
        let mut shared_offsets: HashMap<u64, (usize, Option<transform::AlphaMap>)> = HashMap::new();
        let mut clip_offsets = HashMap::new();
        let mut hit_masks = HashMap::new();
        // Resolve links once per evaluated frame. A later reparent can make a link valid again.
        let active_masks: Vec<_> = f
            .objects
            .iter()
            .filter(|a| {
                (a["type"] == "mask" || a["blendMode"] == "psdGroupMask")
                    && a["visible"] != false
                    && a["spawned"] != false
            })
            .filter_map(|a| {
                if a["blendMode"] == "psdGroupMask" {
                    let parent = st(a, "parentId");
                    let folder = *map.get(parent)?;
                    return (folder["type"] == "composite")
                        .then(|| (a, vec![(container(folder, &map), parent)]));
                }
                let targets: Vec<_> = arr(a, "targetIds")
                    .iter()
                    .filter_map(|id| {
                        let id = id.as_str()?;
                        let target = *map.get(id)?;
                        valid_mask_target(&f.objects, &map, a, target)
                            .then(|| (container(target, &map), id))
                    })
                    .collect();
                (!targets.is_empty()).then_some((a, targets))
            })
            .collect();
        // Only links to masks or their ancestors can contribute to a nested clip.
        let inner_links: Vec<_> = active_masks
            .iter()
            .filter(|(a, targets)| {
                a["type"] == "mask"
                    && targets.iter().any(|(_, id)| {
                        map.get(id)
                            .is_some_and(|t| matches!(st(t, "type"), "mask" | "composite"))
                    })
            })
            .cloned()
            .collect();
        let nested: HashMap<_, _> = active_masks
            .iter()
            .filter(|(a, _)| !inner_links.is_empty() && a["type"] == "mask")
            .map(|(a, _)| {
                (
                    st(a, "id"),
                    vector::Nested::build(a, &f.objects, &inner_links, &world),
                )
            })
            .filter(|(_, tree)| tree.active())
            .collect();
        let plain = vector::Nested::default();
        // Reserve coverage for each active mask within the 24M texel frame budget.
        let count = active_masks
            .iter()
            .filter(|(a, _)| {
                a["aaVector"].is_object()
                    || a["content"].is_string()
                    || nested.contains_key(st(a, "id"))
                    || !st(a, "refId").is_empty()
            })
            .count()
            .max(1);
        let mask_edge = (23_000_000. / count as f32).sqrt().clamp(64., 2048.) as u32;
        for o in list {
            let kind = st(o, "type");
            if o["visible"] == false
                || o["spawned"] == false
                || o["blendMode"] == "psdGroupMask"
                || (kind == "composite" && !isolated(o))
                || matches!(kind, "audio" | "camera" | "mask" | "light")
            {
                continue;
            }
            let (mut m, parent, alpha) = world(o);
            if alpha == 0. {
                continue;
            }
            let owner = container(o, &map);
            let mut width = n(o, "width", 100.).abs().max(1.);
            let mut height = n(o, "height", 100.).abs().max(1.);
            let mut composite = None;
            if isolated(o) {
                let draws = batches.remove(st(o, "id")).unwrap_or_default();
                let Some((bounds, w, h)) = group_bounds(parent.mul(Aff::local(o)), &items, &draws)
                else {
                    continue;
                };
                m = bounds;
                width = w;
                height = h;
                let crop = Aff(1., 0., 0.5, 0., 1., 0.5).mul(m.inv());
                for &index in &draws {
                    items[index][8] = [crop.0, crop.1, crop.2, 0.];
                    items[index][9] = [crop.3, crop.4, crop.5, 0.];
                }
                let scale = (4096. / w.max(h)).min(1.);
                let tex = self.surface(
                    retained,
                    (w * scale).round().max(1.) as u32,
                    (h * scale).round().max(1.) as u32,
                );
                retained += 1;
                passes.push(LayerPass {
                    plugin: None,
                    target: tex.create_view(&Default::default()),
                    draws,
                    filter: false,
                });
                composite = Some(self.texture_group(&tex));
            }
            let mut tint = [1.; 4];
            if kind == "expression" {
                let a = asset(p, o);
                let scale = n(a, "defaultScale", 1.);
                let sx = if a["flipHorizontal"] == true {
                    -scale
                } else {
                    scale
                };
                m = m.mul(Aff(
                    sx,
                    0.,
                    sx * (0.5 - n(&a["anchor"], "x", 0.5)),
                    0.,
                    scale,
                    scale * (0.5 - n(&a["anchor"], "y", 0.5)),
                ));
            }
            let mut fx = [0.; 4];
            let mut extent = [0.; 2];
            let mut mask = [0.; 4];
            let mut mask_y = [0.; 4];
            let video = if composite.is_none() && kind != "screen_effect" {
                match video::source(p, o, f) {
                    video::Source::Static => None,
                    video::Source::Hidden => continue,
                    video::Source::Video(url, time, repeat, crop) => {
                        match self.video_frame(
                            url,
                            time,
                            repeat,
                            o["videoClip"]["reverse"] == true,
                            crop,
                        ) {
                            Ok(frame) => Some(frame),
                            Err(e) => {
                                self.warning = format!("{e:#}");
                                continue;
                            }
                        }
                    }
                }
            } else {
                None
            };
            let key = if composite.is_some() {
                mask[1] = 1.;
                String::new()
            } else if kind == "screen_effect" {
                let params = &o["params"];
                m = Aff(1., 0., 0.5, 0., 1., 0.5);
                let glow = matches!(st(params, "lightMode"), "additive" | "soft");
                tint = if glow {
                    rgb(st(params, "lightColor"))
                } else {
                    rgb(st(params, "baseColor"))
                };
                fx = [
                    if glow {
                        12.
                    } else if params["holeShape"] == "rectangle" {
                        3.
                    } else {
                        2.
                    },
                    if glow {
                        match st(params, "lightFalloff") {
                            "linear" => 0.,
                            "quadratic" => 1.,
                            _ => 2.,
                        }
                    } else {
                        n(params, "feather", 0.).max(0.)
                    },
                    0.5 + n(params, "holeCenterX", 0.) * cam.0,
                    0.5 + n(params, "holeCenterY", 0.) * cam.4,
                ];
                let u = n(params, "openRatio", 0.);
                extent = [
                    n(params, "holeWidth", 400.)
                        * cam.0
                        * if params["holeShape"] == "horizontal_ellipse" {
                            1.
                        } else {
                            u
                        },
                    n(params, "holeHeight", 300.)
                        * cam.4
                        * if params["holeShape"] == "vertical_ellipse" {
                            1.
                        } else {
                            u
                        },
                ];
                String::new()
            } else if video.is_some() {
                String::new()
            } else {
                self.sprite(p, o, f, m)
            };
            if composite.is_none() && video.is_none() && key.is_empty() && kind != "screen_effect" {
                tint = rgb(st(o, "color"));
                if o["shape"] == "ellipse" {
                    mask[0] = 1.;
                    fx[0] = 1.
                }
            }
            if o["_ghost"].is_string() {
                tint = rgb(st(o, "_ghost"));
            }
            tint[3] = n(o, "alpha", 1.) * alpha;
            if video.is_some() && !f.setup && o["videoClip"].is_object() {
                let clip = crate::timeline::VideoClip::read(o, material(p, o));
                let elapsed = f.time - clip.start_ms;
                let fade_in = n(o, "aaVideoFadeIn", 0.);
                let fade_out = n(o, "aaVideoFadeOut", 0.);
                if fade_in > 0. {
                    tint[3] *= (elapsed / fade_in).clamp(0., 1.);
                }
                if fade_out > 0. && clip.end_mode == "hide" {
                    tint[3] *= ((clip.duration_ms() - elapsed) / fade_out).clamp(0., 1.);
                }
            }
            let start = masks.len();
            let mut groups = std::collections::BTreeMap::<_, Vec<&V>>::new();
            for (a, targets) in &active_masks {
                if !targets
                    .iter()
                    .any(|(scope, id)| *scope == owner && within(&f.objects, o, id))
                {
                    continue;
                }
                let layer = mask_layer(&f.objects, a);
                groups
                    .entry((layer.is_some(), layer.unwrap_or_else(|| st(a, "id"))))
                    .or_default()
                    .push(a);
            }
            let mut hit_clips = Vec::new();
            for group in groups.values() {
                let mut parts = Vec::new();
                let mut failed = false;
                let header = masks.len();
                masks.push([[0.; 4]; 2]);
                for &a in group {
                    let (transform, _, opacity) = world(a);
                    if opacity == 0. || (a["aaMaskGroup"].is_string() && n(a, "alpha", 1.) <= 0.) {
                        continue;
                    }
                    let inv = transform.inv();
                    let tree = nested.get(st(a, "id")).unwrap_or(&plain);
                    let detailed =
                        a["aaVector"].is_object() || a["content"].is_string() || tree.active();
                    let kind = if detailed
                        || a["blendMode"] == "psdGroupMask"
                        || (a["aaMaskGroup"].is_string() && !st(a, "refId").is_empty())
                    {
                        let id = st(a, "id");
                        let offset = if let Some(&offset) = clip_offsets.get(id) {
                            offset
                        } else {
                            let size = if detailed {
                                vector::projected(
                                    transform,
                                    [self.target.width(), self.target.height()],
                                    mask_edge,
                                )
                            } else {
                                [if a["blendMode"] == "psdGroupMask" {
                                    mask_edge
                                } else {
                                    mask_edge.min(1024)
                                }; 2]
                            };
                            // Expression imports store their bitmap on defaultFrame,
                            // unlike props and backgrounds with a top-level URL.
                            let expression;
                            let p = if a["blendMode"] == "psdGroupMask" && a["type"] == "expression"
                            {
                                expression = json!({"expressions":{(st(a,"refId")):asset(p,a)["defaultFrame"]}});
                                &expression
                            } else {
                                p
                            };
                            let key = tree.cache_key(p, a, size);
                            let (offset, hit) = if let Some(pair) = shared_offsets.get(&key) {
                                pair.clone()
                            } else {
                                let Some(data) = self.mask_cache.get(
                                    key,
                                    a,
                                    size,
                                    root,
                                    p,
                                    &mut self.fills,
                                    tree,
                                ) else {
                                    failed = true;
                                    self.warning = "遮罩纹理缺失或嵌套裁切超出预算".into();
                                    continue;
                                };
                                if block_count + data.blocks.len() > 1_000_000 {
                                    failed = true;
                                    self.warning = "矢量遮罩超出单帧缓存上限".into();
                                    continue;
                                }
                                let pair = (block_count, data.hit.clone());
                                block_count += data.blocks.len();
                                clip_pixels.push(data.blocks.clone());
                                shared_offsets.insert(key, pair.clone());
                                pair
                            };
                            hit_masks.insert(id, hit);
                            clip_offsets.insert(id, offset);
                            offset
                        };
                        3. + offset as f32
                    } else if a["shape"] == "ellipse" {
                        2.
                    } else {
                        1.
                    };
                    parts.push((
                        inv,
                        kind == 2.,
                        hit_masks.get(st(a, "id")).cloned().flatten(),
                    ));
                    masks.push([[inv.0, inv.1, inv.2, kind], [inv.3, inv.4, inv.5, 0.]]);
                }
                if failed || !parts.is_empty() || group[0]["aaMaskGroup"].is_string() {
                    hit_clips.push(parts);
                }
                let count = masks.len() - header - 1;
                if !failed && count == 0 && !group[0]["aaMaskGroup"].is_string() {
                    masks.pop();
                } else {
                    masks[header][0][0] = count as f32;
                }
            }
            mask[3] = start as f32;
            mask_y[3] = masks.len() as f32;
            let mut item = [
                [m.0, m.1, m.2, extent[0]],
                [m.3, m.4, m.5, extent[1]],
                tint,
                mask,
                mask_y,
                fx,
                if composite.is_some()
                    || o["receiveLighting"] == false
                    || kind == "screen_effect"
                    || o["id"] == "_subtitle"
                {
                    [0.; 4]
                } else {
                    [1., 1. / cam.0, 1. / cam.4, 0.]
                },
                [0.; 4],
                [1., 0., 0., 0.],
                [0., 1., 0., 0.],
            ];
            let mut hit_background = None;
            if o["textBackgroundEnabled"] == true {
                let mut bg = item;
                bg[2] = rgb(st(o, "textBackgroundColor"));
                bg[2][3] = n(o, "textBackgroundAlpha", 1.) * tint[3];
                let padx = n(o, "textBackgroundPaddingX", 0.);
                let pady = n(o, "textBackgroundPaddingY", 0.);
                let bw = n(o, "width", 100.).max(1.);
                let bh = n(o, "height", 100.).max(1.);
                for row in &mut bg[..2] {
                    row[0] *= 1. + 2. * padx / bw;
                    row[1] *= 1. + 2. * pady / bh;
                }
                bg[5] = [
                    11.,
                    n(o, "textBackgroundRadius", 0.),
                    bw + 2. * padx,
                    bh + 2. * pady,
                ];
                if bg[2][3] > 0. {
                    let [a, b, ..] = bg;
                    hit_background = Some(transform::HitBackground {
                        inverse: Aff(a[0], a[1], a[2], b[0], b[1], b[2]).inv(),
                        size: [bg[5][2], bg[5][3]],
                        radius: bg[5][1],
                        ellipse: bg[3][0] > 0.5,
                    });
                }
                batches.entry(owner).or_default().push(items.len());
                items.push(bg);
                textures.push(self.cache[""].clone());
            }
            if kind == "screen_effect" && fx[0] == 12. {
                item[6][3] = if o["params"]["lightMode"] == "additive" {
                    2.
                } else {
                    3.
                };
            } else {
                let mode = st(o, "blendMode");
                item[6][3] = blend_code(if mode.is_empty() {
                    st(material(p, o), "blendMode")
                } else {
                    mode
                });
            }
            // Premultiplied intermediate layers. Apply masks, lighting and blend once at composition.
            let mut input = composite.unwrap_or_else(|| {
                video
                    .as_ref()
                    .map_or_else(|| self.cache[&key].clone(), |frame| frame.group.clone())
            });
            let mut stack = arr(o, "_passes").iter().collect::<Vec<_>>();
            let mut ancestor = st(o, "parentId");
            for _ in 0..f.objects.len() {
                if ancestor.is_empty() {
                    break;
                }
                let Some(parent) = map.get(ancestor) else {
                    break;
                };
                if isolated(parent) {
                    break;
                }
                stack.extend(arr(parent, "_passes"));
                ancestor = st(parent, "parentId");
            }
            // At the first frame shatter is the identity. Avoid tessellating
            // and resampling the intact image.
            stack.retain(|pass| pass["_fx"] != "shatter" || n(pass, "_progress", 0.) > 0.);
            // Key the original source before grading, blur or plugins. Reuse the
            // plugin input pass; without a stack this folds into the final draw.
            let xfl = o
                .get("_xflColor")
                .or_else(|| o.get("aaXflColor"))
                .and_then(V::as_array)
                .filter(|v| v.len() == 6);
            if xfl.is_some() {
                stack.insert(0, &V::Null);
            }
            let grade = grading::params(o);
            if grade.is_some() {
                stack.insert(0, &V::Null);
            }
            // Pixel packages take a premultiplied intermediate, never a raw asset.
            if stack
                .first()
                .is_some_and(|e| e["_fx"] == crate::effects::PLUGIN)
            {
                stack.insert(0, &V::Null);
            }
            // Folded geometry must finish compositing before the object's
            // opacity, mask and blend mode are applied, even as the last pass.
            if stack.last().is_some_and(|last| {
                isolated(o)
                    || last["_fx"] == "shatter"
                    || last["_fx"] == crate::effects::PLUGIN
                    || (matches!(st(last, "_fx"), "wave" | "ribbon")
                        && last["_effectParams"]["direction"] == "both")
            }) {
                stack.push(&V::Null);
            }
            let stack = stack
                .into_iter()
                .flat_map(|effect| {
                    let q = &effect["_effectParams"];
                    let mut count = 1;
                    let mut plan = None;
                    if effect["_fx"] == crate::effects::PLUGIN
                        && let Ok(fx) = self.filters.registry.resolve(q)
                    {
                        if fx.profile == "graph" {
                            match fx.graph.plan(&q["nodes"]) {
                                Ok(g) => {
                                    count = g.nodes.len();
                                    plan = Some(std::sync::Arc::new(g));
                                }
                                Err(err) => {
                                    self.warning = err.to_string();
                                }
                            }
                        } else {
                            count = fx.passes;
                        }
                    }
                    (0..count).map(move |pass| (effect, pass, plan.clone()))
                })
                .collect::<Vec<_>>();
            let mut previous = None;
            let mut linear_slot = 0;
            let mut sources = Vec::new();
            for (index, &(effect, pass, ref plan)) in stack.iter().enumerate() {
                let plan = plan.as_deref();
                if index == 0
                    && let Some((fx, adjustments)) = grade
                {
                    item[5] = fx;
                    item[7] = adjustments;
                } else if index == usize::from(grade.is_some())
                    && let Some(rgb) = xfl
                {
                    let value =
                        |i: usize| rgb[i].as_f64().unwrap_or(if i < 3 { 1. } else { 0. }) as f32;
                    item[5] = [14., value(0), value(1), value(2)];
                    item[7] = [value(3), value(4), value(5), 0.];
                } else {
                    filter_params(&mut item, effect, width, height);
                }
                if index + 1 == stack.len() {
                    break;
                }
                let mut stage = item;
                let logical = [width, height];
                let [mut pad_x, mut pad_y] = footprint(&item);
                let mut branch = None;
                if effect["_fx"] == crate::effects::PLUGIN
                    && let Ok(fx) = self.filters.registry.resolve(&effect["_effectParams"])
                {
                    if pass == 0 || fx.profile != "graph" {
                        sources.clear();
                    }
                    sources.push(previous.clone().expect("plugin requires previous pass"));
                    branch = plan.and_then(|g| g.slots.get(pass).copied());
                    let pad = fx.geometry(effect, width, height, pass).padding;
                    pad_x = pad[0] / width;
                    pad_y = pad[1] / height;
                }
                // Symmetric whole-pixel margins keep the original texel centers aligned.
                if matches!(item[5][0] as i32, 5 | 6 | 10) {
                    pad_x = (pad_x * width).ceil() / width;
                    pad_y = (pad_y * height).ceil() / height;
                }
                let expand_x = 1. + 2. * pad_x;
                let expand_y = 1. + 2. * pad_y;
                stage[0] = [1. / expand_x, 0., 0.5, 0.];
                stage[1] = [0., 1. / expand_y, 0.5, 0.];
                stage[2][3] = 1.;
                // Folded meshes and flying shards can overlap. Composite them
                // with source-over, just as when drawing directly to the scene.
                let mesh = matches!(stage[5][0] as i32, 5 | 6 | 10);
                stage[3][2] = if mesh { 0. } else { 1. };
                stage[3][3] = 0.;
                stage[4] = [0.; 4];
                stage[6] = [0.; 4];
                width *= expand_x;
                height *= expand_y;
                for row in &mut item[..2] {
                    row[0] *= expand_x;
                    row[1] *= expand_y;
                }
                item[2] = [1., 1., 1., tint[3]];
                item[3][0] = 0.;
                item[3][1] = 1.;
                let limit = self.device.limits().max_texture_dimension_2d.min(4096) as f32;
                let scale = (limit / width.max(height)).min(1.);
                // Two alternating intermediate targets, plus the input retained by each final draw.
                let slot = if index + 2 == stack.len() {
                    retained += 1;
                    retained - 1
                } else if let Some(slot) = branch {
                    2 + slot
                } else {
                    linear_slot ^= 1;
                    linear_slot
                };
                let dim = |v: f32| (v * scale).round().clamp(1., limit) as u32;
                let [w, h] = if let Some(graph) = plan {
                    let cfg = &graph.settings[pass];
                    cfg.size
                        .unwrap_or_else(|| [dim(width * cfg.scale), dim(height * cfg.scale)])
                        .map(|x| x.min(limit as u32))
                } else {
                    [dim(width), dim(height)]
                };
                let feedback = plan.is_some_and(|g| g.feedback);
                let key = if feedback {
                    format!(
                        "{}:{}:{}",
                        o["id"], effect["_slot"], effect["_effectParams"]["digest"]
                    )
                } else {
                    String::new()
                };
                // Keep an inspected intermediate alive even when the scratch slot is
                // recycled later in this graph. Never change its pass index or history.
                let inspect = self.inspect
                    && !capture
                    && plan.is_some()
                    && effect["_effectParams"]["_inspectPass"].as_u64() == Some(pass as u64);
                let output = if feedback && branch.is_none() {
                    let out = texture(&self.device, w, h);
                    next_history.insert(key.clone(), out.clone());
                    out
                } else if inspect {
                    texture(&self.device, w, h)
                } else {
                    self.surface(slot, w, h)
                };
                if inspect {
                    self.inspected = Some(output.clone());
                }
                let plugin = if effect["_fx"] == crate::effects::PLUGIN {
                    match self.filters.prepare(
                        (&self.device, &self.queue),
                        effect,
                        plugins::Stage {
                            sources: &sources,
                            plan,
                            key: &key,
                            size: [w, h],
                        },
                        logical,
                        pass,
                    ) {
                        Ok(pass) => Some(pass),
                        Err(err) => {
                            self.warning = err.to_string();
                            None
                        }
                    }
                } else {
                    None
                };
                let draws = if plugin.is_some() {
                    vec![]
                } else {
                    textures.push(input);
                    items.push(stage);
                    vec![items.len() - 1]
                };
                passes.push(LayerPass {
                    plugin,
                    target: output.create_view(&Default::default()),
                    draws,
                    filter: !mesh,
                });
                previous = Some(output.clone());
                input = self.texture_group(&output);
            }
            batches.entry(owner).or_default().push(items.len());
            items.push(item);
            textures.push(input);
            // Entities are emitted after their descendants. Their clips are in stage space.
            if kind == "composite" && (!hit_clips.is_empty() || tint[3] <= 0.) {
                for hit in &mut self.hits {
                    if map
                        .get(hit.id.as_str())
                        .is_some_and(|child| within(&f.objects, child, st(o, "id")))
                    {
                        hit.clips.extend(hit_clips.iter().cloned());
                        if tint[3] <= 0. {
                            hit.clips.push(Vec::new());
                        }
                    }
                }
            }
            if kind != "composite"
                && tint[3] > 0.
                && !o["_ghost"].is_string()
                && o["id"] != "_subtitle"
                && kind != "screen_effect"
            {
                self.hits.push(Hit {
                    id: st(o, "id").into(),
                    transform: m,
                    parent,
                    ellipse: mask[0] > 0.5,
                    background: hit_background,
                    alpha: video
                        .map_or_else(|| self.hit_maps.get(&key).cloned(), |frame| frame.alpha),
                    clips: hit_clips,
                })
            }
        }
        // A slot number is not evidence it was used: reserved branch slots can hold
        // large textures from the previous scene even when only an entity pass remains.
        self.scratch.truncate(retained);
        self.scratch_used.truncate(retained);
        for (texture, used) in self.scratch.iter_mut().zip(&self.scratch_used) {
            if !used {
                *texture = None;
            }
        }
        masks[0][0][0] = masks.len() as f32;
        // Keep references alive through LRU eviction, then copy each unique mask
        // directly into the final GPU upload, without an intermediate atlas.
        masks.reserve(block_count);
        for blocks in clip_pixels {
            masks.extend_from_slice(blocks.as_slice());
        }
        let mask_data = self
            .device
            .create_buffer_init(&g::util::BufferInitDescriptor {
                label: Some("clip masks"),
                contents: bytemuck::cast_slice(&masks),
                usage: g::BufferUsages::STORAGE,
            });
        let bindings = self.device.create_bind_group(&g::BindGroupDescriptor {
            label: None,
            layout: &self.pipeline.get_bind_group_layout(1),
            entries: &[
                g::BindGroupEntry {
                    binding: 0,
                    resource: lighting.as_entire_binding(),
                },
                g::BindGroupEntry {
                    binding: 1,
                    resource: mask_data.as_entire_binding(),
                },
            ],
        });

        let data = self
            .device
            .create_buffer_init(&g::util::BufferInitDescriptor {
                label: None,
                contents: if items.is_empty() {
                    &[0; size_of::<Item>()]
                } else {
                    bytemuck::cast_slice(&items)
                },
                usage: g::BufferUsages::VERTEX,
            });
        let mut enc = self.device.create_command_encoder(&Default::default());
        passes.push(LayerPass {
            plugin: None,
            target: self.target.create_view(&Default::default()),
            draws: batches.remove("").unwrap_or_default(),
            filter: false,
        });
        fn begin<'a>(
            enc: &'a mut g::CommandEncoder,
            view: &g::TextureView,
            load: g::LoadOp<g::Color>,
        ) -> g::RenderPass<'a> {
            enc.begin_render_pass(&g::RenderPassDescriptor {
                color_attachments: &[Some(g::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: g::Operations {
                        load,
                        store: g::StoreOp::Store,
                    },
                })],
                ..Default::default()
            })
        }
        for (j, batch) in passes.iter().enumerate() {
            let clear = if !capture && !self.transparent_output && j + 1 == passes.len() {
                g::Color {
                    r: 0.115,
                    g: 0.13,
                    b: 0.17,
                    a: 1.,
                }
            } else {
                g::Color::TRANSPARENT
            };
            let mut snapshot = None;
            let mut pass = begin(&mut enc, &batch.target, g::LoadOp::Clear(clear));
            if let Some(pixel) = &batch.plugin {
                pass.set_pipeline(&pixel.pipeline);
                pass.set_bind_group(0, &pixel.group, &[]);
                pass.draw(0..pixel.vertices, 0..1);
                continue;
            }
            pass.set_bind_group(1, &bindings, &[]);
            pass.set_vertex_buffer(0, data.slice(..));
            for &i in &batch.draws {
                let mode = items[i][6][3];
                // The fast multiply factors assume an opaque backdrop. Inside an
                // isolated group we must preserve source RGB over transparent pixels.
                if !batch.filter && (mode >= 4. || (mode == 1. && clear.a == 0.)) {
                    drop(pass);
                    let destination = batch.target.texture();
                    let (copy, group) = snapshot.get_or_insert_with(|| {
                        let tex = texture(&self.device, destination.width(), destination.height());
                        let group = self.texture_group(&tex);
                        (tex, group)
                    });
                    enc.copy_texture_to_texture(
                        destination.as_image_copy(),
                        copy.as_image_copy(),
                        destination.size(),
                    );
                    pass = begin(&mut enc, &batch.target, g::LoadOp::Load);
                    pass.set_vertex_buffer(0, data.slice(..));
                    pass.set_pipeline(&self.backdrop_blend);
                    pass.set_bind_group(0, &textures[i], &[]);
                    pass.set_bind_group(1, &bindings, &[]);
                    pass.set_bind_group(2, &*group, &[]);
                    pass.draw(0..vertices(&items[i]), i as u32..i as u32 + 1);
                    continue;
                }
                pass.set_pipeline(if batch.filter {
                    &self.filter
                } else if items[i][6][3] == 3. {
                    &self.screen
                } else if items[i][6][3] == 2. {
                    &self.additive
                } else if items[i][6][3] > 0. {
                    &self.multiply
                } else {
                    &self.pipeline
                });
                pass.set_bind_group(0, &textures[i], &[]);
                pass.draw(0..vertices(&items[i]), i as u32..i as u32 + 1);
            }
        }
        self.queue.submit([enc.finish()]);
        if !capture {
            self.filters.history = next_history;
        }
    }
}
