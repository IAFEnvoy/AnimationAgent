//! Animation definitions and reusable, name-addressed character motions.
mod draft;
pub(super) mod expression;
mod library;
mod panel;
mod presets;
mod ruler;
mod tracks;

use crate::{
    document::push,
    editor::{now, uid},
    timeline::*,
};
use anyhow::{Context, Result, ensure};
pub use panel::panel;
pub(super) use panel::{canvas_current, canvas_edit, canvas_select, draft_active, timeline};
use serde_json::{Value as V, json};
use std::collections::HashMap;

fn definition(name: &str, tracks: Vec<V>) -> V {
    json!({"type":"track","origin":"user","id":uid(),"name":name,"createdAt":now(),"updatedAt":now(),"loop":true,"fillMode":"forwards","tracks":tracks})
}

pub fn bind(objects: &[V], root: &str, preset: &V) -> Result<V> {
    presets::bind_mapped(objects, root, preset, &HashMap::new())
}

pub fn preset(objects: &[V], root: &str, anim: &V) -> Result<V> {
    let mut result = json!({"id":uid(),"origin":"user","category":"custom","name":anim["name"],"loop":anim["loop"],"fillMode":anim["fillMode"],"expectedTargets":[],"targetTracks":[]});
    if let Some(d) = anim.get("duration") {
        result["duration"] = d.clone()
    }
    let mut groups = std::collections::BTreeMap::new();
    for mut t in arr(anim, "tracks").iter().cloned() {
        let target = st(&t, "targetObjectId");
        let name = if target == "_self" || target == root || target.is_empty() {
            "_self"
        } else {
            let o = objects
                .iter()
                .find(|v| v["id"] == target && within(objects, v, root))
                .context("轨道指向角色外部")?;
            if st(o, "alias").is_empty() {
                st(o, "name")
            } else {
                st(o, "alias")
            }
        };
        t.as_object_mut()
            .context("轨道无效")?
            .remove("targetObjectId");
        groups.entry(name).or_insert_with(Vec::new).push(t);
    }
    for (i, (name, tracks)) in groups.into_iter().enumerate() {
        let key = format!("part{i}");
        push(
            &mut result,
            "expectedTargets",
            json!({"key":key,"recommendedName":name}),
        );
        push(
            &mut result,
            "targetTracks",
            json!({"targetKey":key,"tracks":tracks}),
        );
    }
    bind(objects, root, &result)?;
    Ok(result)
}
pub fn system_presets() -> &'static [V] {
    static PRESETS: std::sync::OnceLock<Vec<V>> = std::sync::OnceLock::new();
    PRESETS.get_or_init(|| {
        serde_json::from_str(include_str!("../../../data/locomotion.json"))
            .expect("built-in motions")
    })
}
pub(crate) fn move_track_pivot(t: &mut V, base: &V, x: f32, y: f32) {
    let dx = x - n(&t["pivot"], "x", n(base, "transformOriginX", 0.));
    let dy = y - n(&t["pivot"], "y", n(base, "transformOriginY", 0.));
    let sign = if base["flipX"] == true { -1. } else { 1. };
    if let Some(keys) = t.get_mut("keyframes").and_then(V::as_array_mut) {
        for k in keys {
            let src = k.clone();
            let adjust = |value: &mut V| {
                let field = |f: &str, d| n(value, f, n(&src, f, d));
                let flip = value["flipX"].as_bool().unwrap_or(src["flipX"] == true);
                let sx = sign
                    * n(base, "scaleX", 1.)
                    * field("scaleX", 1.)
                    * if flip { -1. } else { 1. };
                let sy = n(base, "scaleY", 1.) * field("scaleY", 1.);
                let (si, co) = (n(base, "rotation", 0.) + field("rotation", 0.)).sin_cos();
                let shear = n(base, "aaShearX", 0.) + field("aaShearX", 0.);
                let a = field("x", 0.) + dx * (sx * co - sign) + dy * (shear * co - sy * si);
                let b = field("y", 0.) + dx * sx * si + dy * (shear * si + sy * co - 1.);
                value["x"] = json!(a);
                value["y"] = json!(b);
            };
            if k["out"].is_object() {
                adjust(&mut k["out"]);
            }
            adjust(k);
        }
    }
    t["pivot"] = json!({"x":x,"y":y});
}
pub(crate) fn insert_pose(track: &mut V, time: f32, copy: Option<V>) -> Option<usize> {
    let pos = time.clamp(0., 1.);
    if arr(track, "keyframes")
        .iter()
        .any(|k| (n(k, "time", 0.) - pos).abs() < 0.0001)
    {
        return None;
    }
    let mut key = copy.unwrap_or_else(|| {
        let mut pose = json!({});
        sample_track(&mut pose, track, pos);
        pose.as_object_mut()
            .unwrap()
            .retain(|field, _| !field.starts_with('_'));
        pose
    });
    key["time"] = json!(pos);
    push(track, "keyframes", key);
    let keys = track["keyframes"].as_array_mut()?;
    keys.sort_by(|a, b| n(a, "time", 0.).total_cmp(&n(b, "time", 0.)));
    keys.iter().position(|k| n(k, "time", 0.) == pos)
}

#[cfg(test)]
mod tests;
