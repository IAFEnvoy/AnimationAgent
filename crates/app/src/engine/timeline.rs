//! Pure, seekable evaluation. Time values in the file and here are milliseconds.
use serde_json::{Value as V, json};
use std::collections::HashMap;
pub fn n(v: &V, k: &str, d: f32) -> f32 {
    v[k].as_f64()
        .map(|v| v as f32)
        .filter(|v| v.is_finite())
        .unwrap_or(d)
}
pub fn st<'a>(v: &'a V, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
pub fn arr<'a>(v: &'a V, k: &str) -> &'a [V] {
    v[k].as_array().map(Vec::as_slice).unwrap_or_default()
}
pub fn duration(b: &V) -> f32 {
    if b["type"] == "action" {
        n(b, "duration", 1000.)
    } else {
        b["ttsConfig"]["duration"]
            .as_f64()
            .filter(|v| *v > 0.)
            .map_or_else(|| estimate_speech(b), |v| v as f32)
    }
    .max(1.)
}
#[path = "action_rules.rs"]
mod action_rules;
pub(crate) use action_rules::*;
#[path = "video_clip.rs"]
mod video_clip;
pub use video_clip::VideoClip;

pub fn length(s: &V) -> f32 {
    let mut end = arr(s, "script").iter().map(duration).sum::<f32>().max(1.);
    // A video may outlast the last line of dialogue, or be the entire scene.
    for o in arr(&s["setup"], "objects") {
        if o["videoClip"].is_object() {
            let clip = VideoClip::read(o, &V::Null);
            end = end.max(clip.start_ms + clip.duration_ms());
        }
    }
    end
}
pub fn slots(b: &V) -> Vec<(f32, String)> {
    let d = duration(b);
    if b["type"] == "action" {
        return vec![(0., String::new()), (d, String::new())];
    }
    // Preserve numbered action slots in projects authored before the new splitter.
    if arr(b, "actions").is_empty() || b["aaSlotVersion"] == 2 {
        return subtitles::automatic_slots(b);
    }
    let text = st(b, "text");
    let pad = 100f32.min(d / 3.);
    let mut v = vec![(0., String::new())];
    let mut parts = Vec::new();
    let mut last = 0;
    let mut split = false;
    for (i, c) in text.char_indices() {
        let separator = "，,。.！!？?…;；:：\n#".contains(c);
        if !separator && split {
            parts.push(text[last..i].trim());
            last = i;
        }
        split = separator;
    }
    parts.push(text[last..].trim());
    let count = parts
        .iter()
        .map(|p| p.encode_utf16().count())
        .sum::<usize>()
        .max(1);
    let mut elapsed = 0;
    for part in parts.into_iter().filter(|s| !s.is_empty()) {
        v.push((
            pad + (d - 2. * pad) * elapsed as f32 / count as f32,
            part.replace('#', ""),
        ));
        elapsed += part.encode_utf16().count();
    }
    v.extend([(d - pad, String::new()), (d, String::new())]);
    v
}

#[path = "subtitles.rs"]
pub mod subtitles;
pub fn action_times(b: &V, a: &V) -> (f32, f32) {
    let v = slots(b);
    let start = (n(a, "slotIndex", 0.) as usize).min(v.len() - 2);
    let end = start
        .saturating_add(n(a, "slotSpan", 1.).max(1.) as usize)
        .min(v.len() - 1);
    if let Some(index) = a["aaCharacter"].as_u64()
        && let Some(mark) = arr(&b["ttsConfig"], "aaCharacters").get(index as usize)
    {
        let at = n(mark, "startMs", 0.).clamp(0., duration(b));
        return (at, (at + v[end].0 - v[start].0).min(duration(b)));
    }
    (v[start].0, v[end].0)
}
fn ease(k: &str, t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    let f = |x: f32| {
        if k.ends_with("Sine") {
            1. - (x * std::f32::consts::FRAC_PI_2).cos()
        } else if k.ends_with("Cubic") {
            x * x * x
        } else if k.ends_with("Elastic") && x > 0. && x < 1. {
            -2f32.powf(10. * x - 10.) * ((10. * x - 10.75) * 2.0943952).sin()
        } else if k.ends_with("Bounce") {
            let y = 1. - x;
            let (r, d) = if y < 1. / 2.75 {
                (y, 0.)
            } else if y < 2. / 2.75 {
                (y - 1.5 / 2.75, 0.75)
            } else if y < 2.5 / 2.75 {
                (y - 2.25 / 2.75, 0.9375)
            } else {
                (y - 2.625 / 2.75, 0.984375)
            };
            1. - 7.5625 * r * r - d
        } else {
            x * x
        }
    };
    if k == "easeInOutSine" {
        (1. - (t * std::f32::consts::PI).cos()) / 2.
    } else if k == "easeInOutElastic" {
        if t == 0. || t == 1. {
            return t;
        }
        let wave = ((20. * t - 11.125) * std::f32::consts::TAU / 4.5).sin() * 0.5;
        if t < 0.5 {
            -2f32.powf(20. * t - 10.) * wave
        } else {
            2f32.powf(10. - 20. * t) * wave + 1.
        }
    } else if k == "step" {
        0.
    } else if k.starts_with("easeInOut") {
        if t < 0.5 {
            f(t * 2.) / 2.
        } else {
            1. - f(2. - 2. * t) / 2.
        }
    } else if k.starts_with("easeIn") {
        f(t)
    } else if k.starts_with("easeOut") {
        1. - f(1. - t)
    } else {
        t
    }
}
fn parse_color(s: &str) -> Option<u32> {
    if s.len() == 7 {
        u32::from_str_radix(s.strip_prefix('#')?, 16).ok()
    } else {
        None
    }
}
fn patch(o: &mut V, p: &V, u: f32) {
    if let Some(map) = p.as_object() {
        for (k, v) in map {
            if matches!(k.as_str(), "id" | "type") {
                continue;
            }
            if let (Some(x), Some(y)) = (o[k].as_f64(), v.as_f64()) {
                o[k] = json!(x + (y - x) * u as f64)
            } else if let (Some(start), Some(end)) = (
                o[k].as_str().and_then(parse_color),
                v.as_str().and_then(parse_color),
            ) {
                let bytes = [16, 8, 0].map(|shift| {
                    let a = ((start >> shift) & 255u32) as f32;
                    let b = ((end >> shift) & 255u32) as f32;
                    (a + (b - a) * u).round() as u8
                });
                o[k] = json!(format!("#{:02x}{:02x}{:02x}", bytes[0], bytes[1], bytes[2]));
            } else if o[k].is_object() && v.is_object() {
                patch(&mut o[k], v, u)
            } else {
                o[k] = v.clone()
            }
        }
    }
}
pub fn asset<'a>(p: &'a V, o: &V) -> &'a V {
    let key = st(o, "refId");
    if o["type"] == "expression" {
        return &p["expressions"][key];
    }
    let kind = match st(o, "type") {
        "background" => "backgrounds",
        "audio" => "sounds",
        _ => "props",
    };
    arr(&p["assets"], kind)
        .iter()
        .find(|a| a["id"] == key)
        .unwrap_or(&p["backgrounds"][key])
}
// Local symbol time is a pure function of scene time, including backward seeks.
fn symbol_time(def: &V, mut ms: f32) -> f32 {
    for c in arr(def, "aaClock") {
        let step = n(c, "frame", 1.).max(0.001);
        let count = n(c, "count", 1.).max(1.);
        let start = n(c, "first", 0.).clamp(0., count - 1.);
        let t = (ms - n(c, "start", 0.)).max(0.) / step + start;
        let t = if (t - t.round()).abs() < 0.00001 {
            t.round()
        } else {
            t
        };
        ms = step
            * match st(c, "mode") {
                "single frame" | "singleFrame" => start,
                "play once" | "playOnce" => t.min(count - 1.),
                _ => t.rem_euclid(count),
            };
    }
    ms
}
fn animate(
    setup: bool,
    scene_objects: &[V],
    p: &V,
    objects: &mut [V],
    t: f32,
    speech: Option<f32>,
    registry: &crate::effects::Registry,
) {
    let mut tracks = vec![];
    // Frame-local: equal clocks can share a sample, but a pinned lip pose or
    // different start time must never affect another symbol or a later seek.
    let mut clocks = HashMap::new();
    let mut shared = HashMap::<&V, &V>::new();
    for (i, o) in objects.iter().enumerate() {
        if arr(o, "initialAnimations").is_empty() {
            continue;
        }
        let a = asset(p, o);
        for (animation_index, anim) in arr(o, "initialAnimations").iter().enumerate() {
            let name = st(anim, "name");
            let def = [&o["animations"], &a["animations"]]
                .into_iter()
                .find_map(|m| {
                    m.as_object()?
                        .values()
                        .find(|d| d["name"] == name || d["id"] == name)
                        .or_else(|| m.get(name))
                });
            let Some(def) = def else { continue };
            if setup && !def["aaClock"].is_array() {
                continue;
            }
            for (track_index, track) in arr(def, "tracks").iter().enumerate() {
                if track["aaMuted"] == true {
                    continue;
                }
                let mut elapsed = t - n(anim, "start", 0.);
                if anim["timingMode"].as_str().unwrap_or(st(def, "timingMode")) == "tts_speech" {
                    let Some(active) = speech else { continue };
                    elapsed = elapsed.min(active);
                }
                if elapsed < 0. {
                    continue;
                }
                if def["aaClock"].is_array() {
                    elapsed = *clocks
                        .entry((&def["aaClock"], elapsed.to_bits()))
                        .or_insert_with(|| symbol_time(def, elapsed));
                }
                let target = match st(track, "targetObjectId") {
                    "" | "_self" => i,
                    id => {
                        let Some(j) = objects.iter().position(|q| q["id"] == id) else {
                            continue;
                        };
                        j
                    }
                };
                let sequence = track["trackType"] == "frame_sequence";
                let mut d = n(
                    track,
                    "duration",
                    n(
                        &track["effectParams"],
                        "duration",
                        n(def, "duration", 1000.),
                    ),
                )
                .max(1.);
                if track["trackType"] == "effect" {
                    let e = &track["effectParams"];
                    let kind = e["type"].as_str().unwrap_or(st(track, "effectType"));
                    let spec = crate::effects::builtin(kind);
                    let default = spec.and_then(|b| b.duration).unwrap_or(1000) as f32;
                    if e["duration"].is_number() {
                        let value = n(e, "duration", default);
                        d = value;
                    } else {
                        d = n(track, "duration", n(def, "duration", default));
                    }
                    d = d.max(1.);
                    if spec.is_some_and(|b| b.duration.is_none())
                        || (kind == crate::effects::PLUGIN && !e["duration"].is_number())
                    {
                        d = f32::INFINITY;
                    }
                }
                let mut repeat = anim["loop"].as_bool().unwrap_or(def["loop"] == true);
                if sequence {
                    let mut owner = objects[target].clone();
                    if !st(track, "assetId").is_empty() {
                        owner["refId"] = track["assetId"].clone();
                    }
                    let mat = crate::render::material(p, &owner);
                    let count = arr(mat, "frames").len();
                    if count > 0 {
                        d = 1000. * count as f32 / n(track, "fps", n(mat, "fps", 25.)).max(1.);
                    }
                    repeat = anim["loop"]
                        .as_bool()
                        .or_else(|| track["loop"].as_bool())
                        .unwrap_or(mat["loop"] != false);
                }
                if !repeat && elapsed > d && def["fillMode"] != "forwards" && !sequence {
                    continue;
                }
                let u = if repeat {
                    (elapsed / d).fract()
                } else {
                    (elapsed / d).min(1.)
                };
                let ms = if track["trackType"] == "effect"
                    && d.is_finite()
                    && matches!(
                        track["effectParams"]["type"]
                            .as_str()
                            .unwrap_or(st(track, "effectType")),
                        "jelly" | "petrify" | "shatter" | "squash" | crate::effects::PLUGIN
                    ) {
                    u * d
                } else {
                    elapsed
                };
                // Borrow the original immutable track when still identical. The
                // mutable playback objects can be edited independently below.
                let original = scene_objects
                    .get(i)
                    .and_then(|source| arr(&source["animations"]["xfl"], "tracks").get(track_index))
                    .filter(|v| *v == track);
                let mut sample = match original {
                    Some(v) => std::borrow::Cow::Borrowed(*shared.entry(v).or_insert(v)),
                    None => std::borrow::Cow::Owned(track.clone()),
                };
                if sequence && anim["loop"].is_boolean() {
                    sample.to_mut()["loop"] = json!(repeat);
                }
                tracks.push((target, sample, u, ms, (i, animation_index, track_index)));
            }
        }
    }
    let mut fades = Vec::new();
    for (i, tr, u, ms, slot) in tracks {
        let o = &mut objects[i];
        match st(&tr, "trackType") {
            "frame_sequence" => {
                o["_frameTime"] = json!(ms);
                if tr["fps"].is_number() {
                    o["_fps"] = tr["fps"].clone();
                }
                if tr["loop"].is_boolean() {
                    o["_loop"] = tr["loop"].clone();
                }
                if !st(&tr, "assetId").is_empty() {
                    o["refId"] = tr["assetId"].clone()
                }
            }
            "effect" => {
                let e = &tr["effectParams"];
                let effect = e["type"].as_str().unwrap_or(st(&tr, "effectType"));
                let package = if effect == crate::effects::PLUGIN {
                    registry.resolve(e).ok()
                } else {
                    crate::effects::legacy(effect)
                };
                if let Some(fx) = package
                    && fx.kind == "transform"
                    && !(effect == "shatter" && e["aaFragments"] == true)
                {
                    let opacity = fx.apply_transform(o, e, ms, u);
                    if opacity != 1. {
                        fades.push((i, opacity));
                    }
                    continue;
                }
                let angle = match effect {
                    "wave" | "ribbon" => {
                        let ribbon = effect == "ribbon";
                        ms * 0.006283185
                            * n(e, "speed", if ribbon { 0.5 } else { 1. })
                            * n(e, "frequency", if ribbon { 0.5 } else { 2. })
                    }
                    _ => ms * 0.001 * std::f32::consts::TAU,
                };
                let mut params = e.clone();
                if let Some(fx) = package
                    && fx.profile == "graph"
                {
                    if params["nodes"].is_null() {
                        params["nodes"] = fx.graph.defaults.clone();
                    }
                    crate::effects::links::visit(&mut params["nodes"], |row| {
                        if row.get("bindings").is_some() {
                            crate::effects::links::bind(row, scene_objects);
                        }
                    });
                }
                crate::document::push(
                    o,
                    "_passes",
                    json!({"_slot":slot,"_fx":effect,"_phase":angle,"_seconds":ms*0.001,"_effectParams":params,"_progress":u}),
                );
            }
            _ => {
                sample_track(o, &tr, u);
            }
        }
    }
    // Workbench composes shatter after visibility and transform tracks.
    for (i, factor) in fades {
        let o = &mut objects[i];
        o["alpha"] = json!(n(o, "alpha", 1.) * factor);
    }
}
pub(crate) fn sample_track(o: &mut V, tr: &V, u: f32) {
    let keys = arr(tr, "keyframes");
    if keys.is_empty() {
        return;
    }
    if tr["pivot"].is_object() {
        o["_pivot"] = tr["pivot"].clone();
    }
    let eps = if tr["aaXfl"] == true { 0.0000005 } else { 0. };
    let j = keys.partition_point(|v| n(v, "time", 0.) <= u + eps);
    let end = j == keys.len() && keys.len() > 1;
    let left = &keys[j.saturating_sub(1)];
    let right = &keys[j.min(keys.len() - 1)];
    let out = if end { &V::Null } else { &left["out"] };
    let span = n(right, "time", 0.) - n(left, "time", 0.);
    let fraction = if span > 0. {
        ((u - n(left, "time", 0.)) / span).clamp(0., 1.)
    } else {
        0.
    };
    let fraction = if left["aaHold"] == true { 0. } else { fraction };
    let mut f = ease(st(tr, "easing"), fraction);
    let curve = arr(left, "aaCurve");
    if curve.len() == 4 {
        let bezier = |axis: usize, t: f32| {
            let v = 1. - t;
            let a = curve[1][axis].as_f64().unwrap_or(0.) as f32;
            let b = curve[2][axis].as_f64().unwrap_or(1.) as f32;
            3. * v * v * t * a + 3. * v * t * t * b + t * t * t
        };
        if f > 0. && f < 1. {
            let (mut l, mut r) = (0., 1.);
            for _ in 0..18 {
                let t = (l + r) * 0.5;
                if bezier(0, t) < f { l = t } else { r = t }
            }
            f = bezier(1, (l + r) * 0.5);
        }
    } else {
        f += n(left, "aaEase", 0.).clamp(-100., 100.) * 0.01 * f * (1. - f);
    }
    if tr["aaXfl"] == true {
        let interpolate = |field: &str, i: usize| {
            let a = left[field][i].as_f64().unwrap_or(0.) as f32;
            let b = right[field][i].as_f64().map_or(a, |x| x as f32);
            a + (b - a) * f
        };
        if left["aaXflPivot"].is_array() {
            o["_pivot"] = json!({"x":interpolate("aaXflPivot",0),"y":interpolate("aaXflPivot",1)});
        }
        if left["aaXflGrade"].is_array() {
            o["aaColorGrade"] = json!({"enabled":true,"brightness":interpolate("aaXflGrade",0),"contrast":interpolate("aaXflGrade",1),"saturation":interpolate("aaXflGrade",2)});
        }
        if left["aaXflColor"].is_array() {
            let values = [0, 1, 2, 3, 4, 5].map(|i| interpolate("aaXflColor", i));
            o["_xflColor"] = json!(values);
        }
    }
    if left["aaPose"].is_number() {
        o["_vectorFrom"] = left["aaPose"].clone();
        o["_vectorTo"] = right["aaPose"].clone();
        o["_vectorMix"] = json!(f);
    }
    for k in [
        "x", "y", "rotation", "scaleX", "scaleY", "alpha", "aaShearX",
    ] {
        if k == "aaShearX" && !left[k].is_number() && !right[k].is_number() && !out[k].is_number() {
            continue;
        }
        if tr["trackType"] == "visibility" && k != "alpha" {
            continue;
        }
        let mul = matches!(k, "alpha" | "scaleX" | "scaleY");
        let d = if mul { 1. } else { 0. };
        let from = n(out, k, n(left, k, d));
        let v = from + (n(right, k, d) - from) * f;
        let base = n(o, k, d);
        o[k] = json!(if mul { base * v } else { base + v });
    }
    if left["aaGuide"].is_object() && span > 0. {
        guide_offset(o, left, f.clamp(0., 1.));
    }
    let flip = if fraction >= 0.5 {
        right["flipX"] == true
    } else {
        out["flipX"].as_bool().unwrap_or(left["flipX"] == true)
    };
    if flip && tr["trackType"] != "visibility" {
        let old = o["flipX"] == true;
        if !o["_baseFlip"].is_boolean() {
            o["_baseFlip"] = json!(old);
        }
        o["flipX"] = json!(!old);
    }
}
// Keep edited endpoint poses authoritative. Add the guide's deviation from its chord.
fn guide_offset(o: &mut V, key: &V, t: f32) {
    let pts = arr(&key["aaGuide"], "points");
    if pts.len() < 2 || pts.len() > 2049 {
        return;
    }
    let mut samples = vec![];
    let xy = |a: &V| [n(a, "x", 0.), n(a, "y", 0.)];
    samples.push(xy(&pts[0]));
    for pair in pts.windows(2) {
        let a = xy(&pair[0]);
        let b = xy(&pair[1]);
        let c = [n(&pair[1], "cx", b[0]), n(&pair[1], "cy", b[1])];
        for step in 1..=24 {
            let u = step as f32 / 24.;
            samples.push(
                [0, 1]
                    .map(|i| a[i] * (1. - u) * (1. - u) + 2. * c[i] * u * (1. - u) + b[i] * u * u),
            );
        }
    }
    if key["aaReverse"] == true {
        samples.reverse()
    }
    let length = |p: &[[f32; 2]]| (p[1][0] - p[0][0]).hypot(p[1][1] - p[0][1]);
    let mut remaining = t * samples.windows(2).map(length).sum::<f32>();
    let start = samples[0];
    let end = *samples.last().unwrap();
    for p in samples.windows(2) {
        let len = length(p);
        if len < 1e-7 {
            continue;
        }
        if remaining <= len {
            for (i, k) in ["x", "y"].iter().copied().enumerate() {
                let delta = p[0][i] + (p[1][i] - p[0][i]) * remaining / len
                    - start[i]
                    - (end[i] - start[i]) * t;
                o[k] = json!(n(o, k, 0.) + delta);
            }
            if key["aaOrient"] == true {
                let tangent = (p[1][1] - p[0][1]).atan2(p[1][0] - p[0][0]);
                let chord = (end[1] - start[1]).atan2(end[0] - start[0]);
                o["rotation"] = json!(n(o, "rotation", 0.) + tangent - chord);
            }
            break;
        }
        remaining -= len;
    }
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Frame {
    pub setup: bool,
    pub objects: Vec<V>,
    pub camera: V,
    pub subtitle: String,
    #[serde(default)]
    pub subtitle_style: V,
    pub time: f32,
}
pub(crate) fn world_transform(objects: &[V], mut index: usize) -> crate::render::Aff {
    use crate::render::Aff;
    let mut world = Aff::local(&objects[index]);
    for _ in 0..objects.len() {
        let parent = st(&objects[index], "parentId");
        if parent.is_empty() {
            break;
        }
        let Some(i) = objects.iter().position(|o| o["id"] == parent) else {
            break;
        };
        world = Aff::local(&objects[i]).mul(world);
        index = i;
    }
    world
}

fn structure_parent_space(
    objects: &[V],
    lookup: &HashMap<String, usize>,
    parent: &V,
    child_id: &str,
) -> Option<crate::render::Aff> {
    use crate::render::Aff;
    let Some(id) = parent.as_str().filter(|id| !id.is_empty()) else {
        return Some(Aff(1., 0., 0., 0., 1., 0.));
    };
    let &index = lookup.get(id)?;
    if objects[index]["type"] != "composite" || within(objects, &objects[index], child_id) {
        return None;
    }
    let m = world_transform(objects, index);
    ((m.0 * m.4 - m.1 * m.3).abs() >= 1e-12).then(|| m.inv())
}

fn structure_reparent(
    objects: &mut [V],
    lookup: &HashMap<String, usize>,
    index: usize,
    parent: &V,
) -> bool {
    let Some(space) = structure_parent_space(objects, lookup, parent, st(&objects[index], "id"))
    else {
        return false;
    };
    if st(&objects[index], "parentId") != parent.as_str().unwrap_or_default() {
        space
            .mul(world_transform(objects, index))
            .apply_to(&mut objects[index]);
    }
    objects[index]["parentId"] = parent.clone();
    true
}

struct TemporaryGroup {
    index: usize,
    created: bool,
    parent_before: V,
    parent_during: V,
    spawned_before: V,
    members: Vec<(usize, V)>,
}

impl TemporaryGroup {
    fn restore(self, objects: &mut [V], lookup: &mut HashMap<String, usize>) {
        let id = st(&objects[self.index], "id").to_owned();
        for (index, parent) in self.members {
            if objects[index]["parentId"] == id {
                structure_reparent(objects, lookup, index, &parent);
            }
        }
        if !self.created && objects[self.index]["spawned"] == false {
            return;
        }
        if self.spawned_before == false {
            // Later actions may have placed new children in the temporary group.
            let parent = objects[self.index]["parentId"].clone();
            for index in 0..objects.len() {
                if objects[index]["parentId"] == id
                    && !structure_reparent(objects, lookup, index, &parent)
                {
                    structure_reparent(objects, lookup, index, &V::Null);
                }
            }
        }
        if objects[self.index]["parentId"] == self.parent_during {
            structure_reparent(objects, lookup, self.index, &self.parent_before);
        }
        objects[self.index]["spawned"] = self.spawned_before;
        if self.created {
            lookup.remove(&id);
        }
    }
}

pub fn speech_timing(root: &std::path::Path, b: &V) -> Option<std::rc::Rc<V>> {
    let url = st(&b["ttsConfig"], "audioPath");
    if url.is_empty() {
        return None;
    }
    let path = std::path::Path::new(url).with_extension("timing.json");
    let side = crate::render::resolve(root, path.to_str().unwrap_or("")).ok();
    let cached = side.is_some();
    let Some(file) = side.or_else(|| crate::render::resolve(root, url).ok()) else {
        return None;
    };
    type Cache = Option<(std::path::PathBuf, std::time::SystemTime, std::rc::Rc<V>)>;
    thread_local! {static CACHE: std::cell::RefCell<Cache>=const{std::cell::RefCell::new(None)};}
    CACHE.with_borrow_mut(|cache| {
        let Ok(time) = std::fs::metadata(&file).and_then(|m| m.modified()) else {
            return None;
        };
        if cache
            .as_ref()
            .is_none_or(|(p, t, _)| p != &file || *t != time)
        {
            let data = if cached {
                std::fs::read(&file)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            } else {
                crate::media::analyze(&file, url).ok()
            }
            .unwrap_or(V::Null);
            *cache = Some((file, time, std::rc::Rc::new(data)));
        }
        Some(cache.as_ref()?.2.clone())
    })
}
fn speech_clock(data: &V, local: f32) -> Option<f32> {
    let Some(parts) = data["animationSpeechSegments"]
        .as_array()
        .or_else(|| data["speechSegments"].as_array())
    else {
        return Some(local);
    };
    parts.iter().find_map(|seg| {
        let start = n(seg, "startMs", 0.);
        (local >= start && local < n(seg, "endMs", 0.)).then_some(local - start)
    })
}
pub fn evaluate(root: &std::path::Path, p: &V, s: &V, t: f32, setup: bool) -> Frame {
    evaluate_with(root, p, s, t, setup, &crate::effects::snapshot())
}
pub fn evaluate_with(
    root: &std::path::Path,
    p: &V,
    s: &V,
    t: f32,
    setup: bool,
    registry: &crate::effects::Registry,
) -> Frame {
    evaluate_inner(root, p, s, t, setup, registry, false)
}
fn evaluate_inner(
    root: &std::path::Path,
    p: &V,
    s: &V,
    t: f32,
    setup: bool,
    registry: &crate::effects::Registry,
    sampling: bool,
) -> Frame {
    let mut follow = None;
    let mut performance = None;
    let mut mouth = ("", "rest", None);
    let mut speech = None;
    let mut objects = arr(&s["setup"], "objects").to_vec();
    let mut camera = s["setup"]["camera"].clone();
    let mut subtitle = String::new();
    let mut subtitle_style = s["aaSubtitles"].clone();

    let mut elapsed = 0.;
    let mut lookup: HashMap<_, _> = objects
        .iter()
        .enumerate()
        .map(|(i, o)| (st(o, "id").to_string(), i))
        .collect();
    if !setup {
        for b in arr(s, "script") {
            let local = t - elapsed;
            if local < 0. {
                break;
            }
            let dur = duration(b);
            if local < dur {
                let timing = speech_timing(root, b);
                let data = timing.as_deref().unwrap_or(&V::Null);
                speech = if b["type"] == "action" {
                    None
                } else {
                    speech_clock(data, local)
                };
                let speaker = st(b, "instanceId").to_string();
                if b["type"] == "dialogue" {
                    let keys = arr(&b["ttsConfig"], "aaLipKeys");
                    let pos = keys.partition_point(|k| k[0].as_f64().unwrap_or(0.) <= local as f64);
                    let pose = if keys.is_empty() {
                        if speech.is_some() { "open" } else { "rest" }
                    } else {
                        pos.checked_sub(1)
                            .and_then(|i| keys[i][1].as_str())
                            .unwrap_or("rest")
                    };
                    mouth = (st(b, "instanceId"), pose, speech);
                    let cfg = &b["ttsConfig"];
                    let layer = &cfg["aaPerformance"];
                    if !speaker.is_empty()
                        && layer["target"] == speaker
                        && cfg["audioPath"].is_string()
                        && layer["audioPath"] == cfg["audioPath"]
                        && let Some(&idx) = lookup.get(&speaker)
                        && st(layer, "modelId") == st(&objects[idx]["extraInfo"], "modelId")
                    {
                        performance = Some((idx, layer, local));
                    }
                }
                subtitle_style = subtitles::resolve(p, s, b, 3);
                if subtitle_style["enabled"] != false {
                    let (text, progress) = subtitles::sample(b, data, local);
                    subtitle = text;
                    subtitle_style["_progress"] = json!(progress);
                    if let Some(i) = subtitles::highlight(b, &subtitle, local) {
                        subtitle_style["_highlight"] = json!(i);
                    }
                }
                if !speaker.is_empty() {
                    let affected = objects
                        .iter()
                        .enumerate()
                        .filter(|(_, o)| o["type"] == "expression" && within(&objects, o, &speaker))
                        .map(|(i, _)| i)
                        .collect::<Vec<_>>();
                    for i in affected {
                        objects[i]["_speaking"] = json!(speech.is_some());
                        objects[i]["_frameTime"] = json!(speech.unwrap_or_default());
                        if b["expression"].as_str().is_some_and(|s| !s.is_empty()) {
                            objects[i]["refId"] = b["expression"].clone();
                        }
                    }
                }
            }
            let actions = arr(b, "actions");
            let mut temporary_groups: Vec<TemporaryGroup> = Vec::new();
            for idx in execution_order(actions) {
                let a = &actions[idx];
                let (start, end) = action_times(b, a);
                if local < start {
                    continue;
                }
                let u = if a["category"] == "duration" {
                    ease(st(a, "easing"), (local - start) / (end - start).max(0.001))
                } else {
                    1.
                };
                let k = st(a, "type");
                let q = &a["params"];
                match k {
                    "camera_move" | "camera_cut" => {
                        follow = None;
                        patch(&mut camera, q, u)
                    }
                    "camera_shake" if local < end => {
                        let mag =
                            n(q, "intensity", 6.) * if q["decay"] == true { 1. - u } else { 1. };
                        let a = (local - start) * n(q, "frequency", 10.) * 0.006283185;
                        camera["x"] = json!(n(&camera, "x", 0.) + mag * a.sin());
                        camera["y"] = json!(n(&camera, "y", 0.) + mag * (a * 1.37).cos())
                    }
                    "camera_follow" => {
                        if !sampling
                            && let Some(i) = follow_index(p, &objects, st(q, "followTarget"))
                            && lookup.contains_key(st(&objects[i], "id"))
                        {
                            // Stay inside the last slot, before a possible jump in the next block.
                            // The object-only sample skips follows to avoid recursive evaluation.
                            let world = if local >= end {
                                follow = None;
                                let held = evaluate_inner(
                                    root,
                                    p,
                                    s,
                                    (elapsed + end).next_down().max(0.),
                                    false,
                                    registry,
                                    true,
                                );
                                world_transform(&held.objects, i)
                            } else {
                                world_transform(&objects, i)
                            };
                            let weight = if q["smoothEntry"] == true {
                                let progress = ((local.min(end) - start)
                                    / n(q, "smoothEntryDuration", 300.).max(1.))
                                .clamp(0., 1.);
                                1. - (1. - progress).powi(3)
                            } else {
                                1.
                            };
                            if local < end {
                                follow = Some((i, world.2, world.5, weight));
                            }
                            for (key, dest, default) in [
                                ("x", world.2 + n(q, "offsetX", 0.), 3360.),
                                ("y", world.5 + n(q, "offsetY", 0.), 1400.),
                                ("zoom", n(q, "zoom", 1.), 1.),
                            ] {
                                if key == "zoom" && !q[key].is_number() {
                                    continue;
                                }
                                let from = n(&camera, key, default);
                                camera[key] = json!(from + (dest - from) * weight);
                            }
                        }
                    }
                    "set_scene_structure" => {
                        for op in arr(q, "operations") {
                            let group = st(op, "groupId");
                            let mut temporary = None;
                            let (members, parent) = match st(op, "kind") {
                                "group" => {
                                    let parent = st(op, "parentId");
                                    if group.is_empty()
                                        || structure_parent_space(
                                            &objects,
                                            &lookup,
                                            &op["parentId"],
                                            group,
                                        )
                                        .is_none()
                                    {
                                        continue;
                                    }
                                    if let Some(&idx) = lookup.get(parent) {
                                        if arr(op, "memberIds").iter().any(|id| {
                                            within(
                                                &objects,
                                                &objects[idx],
                                                id.as_str().unwrap_or(""),
                                            )
                                        }) {
                                            continue;
                                        }
                                    }
                                    let created = !lookup.contains_key(group);
                                    let j = if let Some(&j) = lookup.get(group) {
                                        if objects[j]["type"] != "composite" {
                                            continue;
                                        }
                                        j
                                    } else {
                                        if !arr(op, "memberIds").iter().any(|id| {
                                            lookup.contains_key(id.as_str().unwrap_or(""))
                                        }) {
                                            continue;
                                        }
                                        let node = json!({"id":group,"type":"composite","name":group,"compositeMode":"union","x":0,"y":0,"spawned":false});
                                        // Reuse retired slots so frame sampling keeps stable indices.
                                        let j = if let Some(j) =
                                            objects.iter().position(|o| o["id"] == group)
                                        {
                                            objects[j] = node;
                                            j
                                        } else {
                                            let j = objects.len();
                                            objects.push(node);
                                            j
                                        };
                                        lookup.insert(group.to_owned(), j);
                                        j
                                    };
                                    if local >= dur && op["autoRestoreOnBlockEnd"] != false {
                                        temporary = Some(TemporaryGroup {
                                            index: j,
                                            created,
                                            parent_before: objects[j]["parentId"].clone(),
                                            parent_during: op["parentId"].clone(),
                                            spawned_before: objects[j]["spawned"].clone(),
                                            members: Vec::new(),
                                        });
                                    } else if op["autoRestoreOnBlockEnd"] == false {
                                        temporary_groups.retain(|group| group.index != j);
                                    }
                                    // A live group carries its existing children in world space.
                                    if objects[j]["spawned"] != false {
                                        structure_reparent(
                                            &mut objects,
                                            &lookup,
                                            j,
                                            &op["parentId"],
                                        );
                                    } else {
                                        objects[j]["parentId"] = op["parentId"].clone();
                                    }
                                    objects[j]["spawned"] = json!(true);
                                    (arr(op, "memberIds").to_vec(), json!(group))
                                }
                                "ungroup" => {
                                    let Some(&j) = lookup.get(group) else {
                                        continue;
                                    };
                                    if group.is_empty() || objects[j]["type"] != "composite" {
                                        continue;
                                    }
                                    let parent = op
                                        .get("restoreParentId")
                                        .unwrap_or(&objects[j]["parentId"])
                                        .clone();
                                    let members = objects
                                        .iter()
                                        .filter(|o| {
                                            o["parentId"] == group
                                                && (arr(op, "memberIds").is_empty()
                                                    || arr(op, "memberIds").contains(&o["id"]))
                                        })
                                        .map(|o| o["id"].clone())
                                        .collect();
                                    (members, parent)
                                }
                                "reparent" => {
                                    (arr(op, "objectIds").to_vec(), op["parentId"].clone())
                                }
                                _ => continue,
                            };
                            if let Some(id) = parent.as_str().filter(|id| !id.is_empty())
                                && !lookup.contains_key(id)
                            {
                                continue;
                            }
                            for id in members {
                                if let Some(&j) = lookup.get(id.as_str().unwrap_or("")) {
                                    let before = objects[j]["parentId"].clone();
                                    if structure_reparent(&mut objects, &lookup, j, &parent)
                                        && before != parent
                                        && let Some(group) = &mut temporary
                                    {
                                        group.members.push((j, before));
                                    }
                                }
                            }
                            if op["kind"] == "ungroup"
                                && !objects.iter().any(|o| o["parentId"] == group)
                            {
                                objects[lookup[group]]["spawned"] = json!(false);
                            }
                            temporary_groups.extend(temporary);
                        }
                        for change in arr(q, "objects") {
                            if let Some(i) = lookup.get(st(change, "id")) {
                                patch(&mut objects[*i], change, 1.)
                            }
                        }
                    }
                    _ => {
                        let Some(&i) = lookup.get(st(a, "target")) else {
                            continue;
                        };
                        let o = &mut objects[i];
                        match k {
                            "set_lifecycle" => {
                                o["spawned"] = json!(
                                    q["spawned"] == true
                                        && (local < dur || q["autoDespawnOnBlockEnd"] == false)
                                )
                            }
                            "set_material" => o["currentMaterialId"] = q["materialId"].clone(),
                            "set_screen_effect" | "tween_screen_effect" => {
                                tween_style(&mut o["params"], q, u)
                            }
                            "tween_light" | "tween_text" => tween_style(o, q, u),
                            "set_text_reveal" => {
                                if q["action"] == "stop" {
                                    o["_reveal"] = json!(1e9)
                                } else {
                                    o["_reveal"] = json!(local - start);
                                }
                                patch(o, q, 1.)
                            }
                            "set_anim" => {
                                let mut list = arr(o, "initialAnimations").to_vec();
                                for item in arr(q, "animations") {
                                    list.retain(|v| v["name"] != item["animName"]);
                                    if item["action"] != "stop"
                                        && (local < dur || item["autoStopOnBlockEnd"] != true)
                                    {
                                        list.push(json!({"name":item["animName"],"start":elapsed+start,"loop":item["loop"],"timingMode":item["timingMode"]}))
                                    }
                                }
                                o["initialAnimations"] = json!(list);
                            }
                            _ => patch(o, q, u),
                        }
                    }
                }
            }
            // Later actions in the block must see all groups before the temporary links unwind.
            for group in temporary_groups.into_iter().rev() {
                group.restore(&mut objects, &mut lookup);
            }
            elapsed += dur;
        }
    }
    let mouths = if setup {
        vec![]
    } else {
        mouth_bindings(p, &objects, &lookup, mouth)
    };
    for binding in &mouths {
        if let Some(index) = binding.frame
            && objects[binding.layer]["aaSymbol"].is_string()
        {
            pin_symbol(&mut objects, &lookup, binding.layer, index);
        }
    }
    if !setup
        || objects
            .iter()
            .any(|o| o["animations"]["xfl"]["aaClock"].is_array())
    {
        animate(
            setup,
            arr(&s["setup"], "objects"),
            p,
            &mut objects,
            if setup { 0. } else { t },
            speech,
            registry,
        );
    }
    if let Some((idx, layer, ms)) = performance {
        apply_performance(&mut objects[idx], layer, ms);
    }
    for binding in mouths {
        binding.apply(&mut objects[binding.layer]);
    }
    if let Some((i, x, y, weight)) = follow {
        let world = world_transform(&objects, i);
        camera["x"] = json!(n(&camera, "x", 0.) + (world.2 - x) * weight);
        camera["y"] = json!(n(&camera, "y", 0.) + (world.5 - y) * weight);
    }
    for i in 0..objects.len() {
        if objects[i]["type"] != "screen_effect" {
            continue;
        }
        let q = &objects[i]["params"];
        if let Some(&j) = lookup.get(st(q, "targetId"))
            && i != j
        {
            let world = world_transform(&objects, j);
            let (x, y) = (
                world.2 + n(q, "offsetX", 0.) - n(&camera, "x", 3360.),
                world.5 + n(q, "offsetY", 0.) - n(&camera, "y", 1400.),
            );
            objects[i]["params"]["holeCenterX"] = json!(x);
            objects[i]["params"]["holeCenterY"] = json!(y);
        }
    }
    if !sampling {
        order_layers(&mut objects, &s["setup"]);
    }
    if s["aaVideoInsert"] == true && s["aaShowSubtitles"] == false {
        subtitle.clear();
    }
    let reserve = if s["aaVideoInsert"] == true && s["aaShowProgress"] == false {
        0.
    } else {
        super::video_overlay::reserve(p)
    };
    if reserve > 0. && !subtitle.is_empty() {
        subtitle_style["_bottomReserve"] = json!(reserve);
    }
    Frame {
        setup,
        objects,
        camera,
        subtitle,
        subtitle_style,
        time: t,
    }
}

// A scene override wins over a stage preset. Match template IDs, never display names.
fn mouth_bindings(
    p: &V,
    objects: &[V],
    lookup: &HashMap<String, usize>,
    (speaker, pose, speech): (&str, &str, Option<f32>),
) -> Vec<MouthBinding> {
    let mut result = Vec::new();
    let mut bindings = HashMap::new();
    for root in objects
        .iter()
        .filter(|o| o["extraInfo"]["kind"] == "actor_cast")
    {
        let info = &root["extraInfo"];
        let Some(actor) = arr(p, "actors").iter().find(|a| a["id"] == info["actorId"]) else {
            continue;
        };
        let Some(model) = arr(actor, "models")
            .iter()
            .find(|m| m["id"] == info["modelId"])
        else {
            continue;
        };
        if let Some(layers) = model["aaMouths"].as_object() {
            for (layer, config) in layers {
                bindings.insert((st(root, "id").to_owned(), layer.as_str()), config);
            }
        }
    }
    for i in 0..objects.len() {
        let o = &objects[i];
        let layer = st(o, "aaTemplateLayer");
        if !o["aaMouth"].is_object() && (layer.is_empty() || bindings.is_empty()) {
            continue;
        }
        let mut config = o.get("aaMouth");
        let mut ancestor = o;
        let mut active = false;
        for _ in 0..=objects.len() {
            let id = st(ancestor, "id");
            active |= !speaker.is_empty() && speaker == id;
            if config.is_none() && ancestor["extraInfo"]["kind"] == "actor_cast" {
                config = bindings.get(&(id.to_owned(), layer)).copied();
            }
            let Some(&j) = lookup.get(st(ancestor, "parentId")) else {
                break;
            };
            ancestor = &objects[j];
        }
        let Some(cfg) = config else { continue };
        let shape = if active { pose } else { "rest" };
        let mode = st(cfg, "mode").to_owned();
        let frame = match mode.as_str() {
            "simple" | "smart" => {
                let key = if mode == "simple" {
                    if matches!(shape, "rest" | "closed") {
                        "rest"
                    } else {
                        "open"
                    }
                } else {
                    shape
                };
                Some(cfg[key].as_u64().unwrap_or(1).saturating_sub(1))
            }
            _ => None,
        };
        let visible = st(cfg, "pose") == shape;
        result.push(MouthBinding {
            layer: i,
            frame,
            visible,
            mode,
            time: if active { speech } else { None },
        });
    }
    result
}
struct MouthBinding {
    layer: usize,
    frame: Option<u64>,
    mode: String,
    visible: bool,
    time: Option<f32>,
}
impl MouthBinding {
    fn apply(&self, o: &mut V) {
        if let Some(index) = self.frame {
            o["_lipFrame"] = json!(index);
        }
        match self.mode.as_str() {
            "layer" => o["visible"] = json!(self.visible),
            "loop" => {
                o["_speaking"] = json!(self.time.is_some());
                o["_frameTime"] = json!(self.time.unwrap_or(0.));
                o["_loop"] = json!(true);
            }
            "off" => {
                o["_speaking"] = json!(false);
                o["_frameTime"] = json!(0.);
            }
            _ => {}
        }
    }
}
// Imported timelines are flattened. Pin only the mouth's clock, not its parent transforms.
fn pin_symbol(objects: &mut [V], lookup: &HashMap<String, usize>, root: usize, frame: u64) {
    for i in 0..objects.len() {
        let depth = arr(&objects[i]["animations"]["xfl"], "aaClock").len();
        if depth == 0 {
            continue;
        }
        let mut level = depth;
        let mut node = i;
        for _ in 0..objects.len() {
            let Some(&parent) = lookup.get(st(&objects[node], "parentId")) else {
                break;
            };
            node = parent;
            if !objects[node]["aaSymbol"].is_string() {
                continue;
            }
            if level == 0 {
                break;
            }
            level -= 1;
            if node == root {
                let clock = &mut objects[i]["animations"]["xfl"]["aaClock"][level];
                if clock.is_object() {
                    clock["mode"] = json!("single frame");
                    clock["first"] = json!(frame);
                }
                break;
            }
        }
    }
}

// Entity children stay together at their parent's z index. Union members participate
// in the next enclosing entity's sort, including tie breaks by renderChain.
pub fn within(objects: &[V], o: &V, root: &str) -> bool {
    if root.is_empty() {
        return false;
    }
    let mut cur = o;
    for _ in 0..=objects.len() {
        if cur["id"] == root {
            return true;
        }
        let key = st(cur, "parentId");
        if key.is_empty() {
            return false;
        }
        let Some(next) = objects.iter().find(|v| v["id"] == key) else {
            return false;
        };
        cur = next;
    }
    false
}
fn order_layers(objects: &mut [V], setup: &V) {
    let positions: HashMap<_, _> = objects
        .iter()
        .enumerate()
        .map(|(i, o)| (st(o, "id"), i))
        .collect();
    let mut paths = HashMap::new();
    for (i, object) in objects.iter().enumerate() {
        let mut node = i;
        let mut path = vec![];
        for _ in 0..objects.len() {
            let o = &objects[node];
            let mut parent = positions.get(st(o, "parentId")).copied();
            for _ in 0..objects.len() {
                let Some(j) = parent else { break };
                if objects[j]["compositeMode"] != "union" {
                    break;
                }
                parent = positions.get(st(&objects[j], "parentId")).copied();
            }
            let chain = parent.map(|j| &objects[j]).unwrap_or(setup);
            let rank = arr(chain, "renderChain")
                .iter()
                .position(|id| id == &o["id"])
                .unwrap_or(usize::MAX);
            path.push((n(o, "zIndex", 0.), rank, node));
            if let Some(j) = parent {
                node = j
            } else {
                break;
            }
        }
        path.reverse();
        paths.insert(st(object, "id").to_owned(), path);
    }
    objects.sort_by(|l, r| {
        paths[st(l, "id")]
            .partial_cmp(&paths[st(r, "id")])
            .unwrap_or(std::cmp::Ordering::Equal)
    });
}

// Generated dialogue motion is a transient offset after authored tracks.
fn apply_performance(o: &mut V, layer: &V, ms: f32) {
    let keys = arr(layer, "keys");
    let time = |k: &V| k[0].as_f64().unwrap_or(-1.) as f32;
    let i = keys.partition_point(|k| time(k) <= ms);
    if i == 0 || i == keys.len() {
        return;
    }
    let (a, b) = (&keys[i - 1], &keys[i]);
    let dt = time(b) - time(a);
    if dt <= 0. {
        return;
    }
    let u = (ms - time(a)) / dt;
    let mut vals = [0f32; 6];
    for (j, x) in vals.iter_mut().enumerate() {
        let (Some(l), Some(r)) = (a[j + 1].as_f64(), b[j + 1].as_f64()) else {
            return;
        };
        *x = (l + (r - l) * u as f64) as f32;
        if !x.is_finite() {
            return;
        }
    }
    let [dx, dy, sx, sy, angle, alpha] = vals;
    for (k, delta) in [("x", dx), ("y", dy), ("rotation", angle.to_radians())] {
        o[k] = json!(n(o, k, 0.) + delta);
    }
    for (k, factor) in [
        ("scaleX", sx),
        ("scaleY", sy),
        ("alpha", alpha.clamp(0., 1.)),
    ] {
        o[k] = json!(n(o, k, 1.) * factor);
    }
}
