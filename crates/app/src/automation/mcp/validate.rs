//! Read-only validation of a scene. No rendering, decoding, media changes or writes.
use super::*;
use crate::{
    project::asset_links::{self, FileState},
    render::Aff,
    timeline::{self, arr, n, st},
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn spec() -> V {
    tool(
        "validate_scene",
        "Check a scene for missing/unreadable media, broken references, setup camera bounds and out-of-range timeline values. Returns structured issues with JSON pointers. Off-camera layout is a warning, not an error. Optionally bind to the revision returned by read_scene. Scene-only calls cannot check the project library or local files (project_checks=false). Does not render, decode, or change the scene.",
        json!({"scene":{"type":"string","minLength":1},"revision":{"type":"string","minLength":1}}),
        &["scene"],
    )
}

/// `context` is the owning project snapshot and its media root. Pass `None` for
/// agents restricted to a single scene: these calls do not even stat local files.
pub(super) fn scene(s: &V, args: &V, context: Option<(&V, &Path)>) -> Result<V> {
    ensure!(args["scene"] == id(s)?, "场景越权");
    if args.get("revision").is_some() {
        super::check_revision(s, args)?;
    }
    let root = context
        .map(|(_, root)| {
            let root = if root.as_os_str().is_empty() {
                Path::new(".")
            } else {
                root
            };
            root.canonicalize().context("无法读取工程素材根目录")
        })
        .transpose()?;
    let mut report = Report::default();
    if let Some((p, _)) = context {
        report.root = root.as_deref();
        report.project = Some(p);
    }
    report.check(s);
    Ok(json!({
        "scene": s["id"], "revision": version(s), "ok": report.errors == 0,
        "project_checks": context.is_some(), "errors": report.errors,
        "warnings": report.warnings, "truncated": report.errors + report.warnings > report.issues.len(),
        "issues": report.issues,
    }))
}

#[derive(Serialize)]
struct Issue {
    severity: &'static str,
    code: &'static str,
    location: String,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    reference: Option<String>,
}

#[derive(Default)]
struct Report<'a> {
    project: Option<&'a V>,
    root: Option<&'a Path>,
    issues: Vec<Issue>,
    errors: usize,
    warnings: usize,
    media: BTreeMap<String, Option<&'static str>>,
    assets: BTreeSet<String>,
}

impl<'a> Report<'a> {
    fn issue(
        &mut self,
        code: &'static str,
        at: &str,
        text: impl Into<String>,
        reference: Option<&str>,
    ) {
        let severity = if code == "out_of_frame" {
            self.warnings += 1;
            "warning"
        } else {
            self.errors += 1;
            "error"
        };
        if self.issues.len() < 256 {
            self.issues.push(Issue {
                severity,
                code,
                location: at.into(),
                message: text.into(),
                reference: reference.map(str::to_owned),
            });
        }
    }

    fn files(&mut self, v: &V, at: &str) {
        let Some(root) = self.root else { return };
        asset_links::visit(v, at, &mut |location, raw| {
            let code =
                *self.media.entry(raw.into()).or_insert_with(|| {
                    match asset_links::file_state(root, raw) {
                        FileState::Present(_) => None,
                        FileState::Missing => Some("missing_asset"),
                        FileState::Unavailable => Some("unavailable_asset"),
                    }
                });
            if let Some(code) = code {
                self.issue(code, location, "素材文件缺失、无效或不可读", Some(raw));
            }
        });
    }

    fn asset(&mut self, kind: &str, id: &str, at: &str) {
        let Some(p) = self.project else { return };
        if id.is_empty() {
            return;
        }
        let key = asset_links::escape(id);
        let asset = if kind == "expression" {
            p["expressions"]
                .get(id)
                .map(|v| (format!("/project/expressions/{key}"), v))
        } else {
            let groups: &[&str] = match kind {
                "background" => &["backgrounds"],
                "audio" => &["sounds"],
                "bgm" => &["sounds", "musics"],
                _ => &["props"],
            };
            groups
                .iter()
                .find_map(|field| {
                    arr(&p["assets"], field)
                        .iter()
                        .enumerate()
                        .find(|(_, v)| v["id"] == id)
                        .map(|(i, v)| (format!("/project/assets/{field}/{i}"), v))
                })
                .or_else(|| {
                    (kind != "bgm")
                        .then(|| p["backgrounds"].get(id))
                        .flatten()
                        .map(|v| (format!("/project/backgrounds/{key}"), v))
                })
        };
        if let Some((path, v)) = asset.filter(|(_, v)| v.is_object()) {
            if self.assets.insert(path.clone()) {
                self.files(v, &path);
            }
        } else {
            self.issue("broken_reference", at, "引用的素材条目不存在", Some(id));
        }
    }

    fn reference(&mut self, at: &str, value: &V, exists: impl FnOnce(&str) -> bool) {
        match value {
            V::Null => (),
            V::String(id) if id.is_empty() || exists(id) => (),
            V::String(id) => self.issue("broken_reference", at, "找不到引用目标", Some(id)),
            _ => self.issue("broken_reference", at, "引用必须是 ID 字符串", None),
        }
    }

    fn ids(&mut self, values: &'a [V], at: &str) -> BTreeMap<&'a str, usize> {
        let mut ids = BTreeMap::new();
        for (i, v) in values.iter().enumerate() {
            match id(v) {
                Ok(id) if ids.insert(id, i).is_none() => (),
                _ => self.issue(
                    "invalid_id",
                    &format!("{at}/{i}/id"),
                    "ID 缺失或重复",
                    v["id"].as_str(),
                ),
            }
        }
        ids
    }

    fn refs(&mut self, list: &V, field: &str, at: &str, objects: &BTreeMap<&str, usize>) {
        for (i, v) in arr(list, field).iter().enumerate() {
            self.reference(&format!("{at}/{field}/{i}"), v, |id| {
                objects.contains_key(id)
            });
        }
    }

    fn numeric(&mut self, v: &V, at: &str, key: &str, valid: impl FnOnce(f64) -> bool) {
        if let Some(value) = v.get(key).filter(|value| !value.is_null())
            && !value
                .as_f64()
                .is_some_and(|n| (n as f32).is_finite() && valid(n))
        {
            self.issue(
                "out_of_range",
                &format!("{at}/{key}"),
                "数值超出有效范围",
                None,
            );
        }
    }

    fn check(&mut self, s: &'a V) {
        let setup = &s["setup"];
        let camera = &setup["camera"];
        for (at, valid) in [
            ("/setup/objects", setup["objects"].is_array()),
            ("/setup/camera", camera.is_object()),
            ("/script", s["script"].is_array()),
        ] {
            if !valid {
                self.issue("invalid_structure", at, "场景结构缺失或类型不正确", None);
            }
        }
        self.files(s, "");
        let objects = arr(setup, "objects");
        let ids = self.ids(objects, "/setup/objects");
        let blocks = arr(s, "script");
        self.ids(blocks, "/script");
        self.refs(setup, "renderChain", "/setup", &ids);
        let parents: Vec<_> = objects
            .iter()
            .map(|o| ids.get(st(o, "parentId")).copied())
            .collect();
        let mut chain = vec![None; objects.len()];
        let mut world = vec![None; objects.len()];
        let mut visible = vec![false; objects.len()];
        let cam = Aff::camera(camera);
        for key in ["width", "height", "zoom", "x", "y"] {
            self.numeric(camera, "/setup/camera", key, |n| {
                matches!(key, "x" | "y") || n > 0.
            });
        }
        for (i, o) in objects.iter().enumerate() {
            let at = format!("/setup/objects/{i}");
            self.reference(&format!("{at}/parentId"), &o["parentId"], |id| {
                ids.contains_key(id)
            });
            self.refs(o, "renderChain", &at, &ids);
            self.refs(o, "targetIds", &at, &ids);
            self.reference(
                &format!("{at}/params/targetId"),
                &o["params"]["targetId"],
                |id| ids.contains_key(id),
            );
            if let Some(p) = self.project {
                self.reference(
                    &format!("{at}/extraInfo/actorId"),
                    &o["extraInfo"]["actorId"],
                    |id| arr(p, "actors").iter().any(|a| a["id"] == id),
                );
            }
            let kind = st(o, "type");
            for key in [
                "x", "y", "width", "height", "scaleX", "scaleY", "rotation", "aaShearX",
            ] {
                self.numeric(o, &at, key, |_| true);
            }
            if kind == "symbol" {
                self.reference(
                    &format!("{at}/currentMaterialId"),
                    &o["currentMaterialId"],
                    |id| arr(o, "materials").iter().any(|m| m["id"] == id),
                );
            }
            self.asset(kind, st(o, "refId"), &format!("{at}/refId"));
            if o["aaVector"].is_object() {
                for (j, frame) in arr(&o["aaVector"], "frames").iter().enumerate() {
                    for (k, style) in arr(frame, "styles").iter().enumerate() {
                        self.asset(
                            "prop",
                            st(style, "refId"),
                            &format!("{at}/aaVector/frames/{j}/styles/{k}/refId"),
                        );
                    }
                }
            }
            self.animations(o, &at, kind, objects, &ids);
            match world_matrix(i, objects, &parents, &mut chain, &mut world, &mut visible) {
                Err(Some(cycle)) => self.issue(
                    "reference_cycle",
                    &format!("/setup/objects/{cycle}/parentId"),
                    "父级引用成环",
                    Some(st(&objects[cycle], "parentId")),
                ),
                Ok(transform)
                    if visible[i]
                        && !matches!(
                            kind,
                            "audio"
                                | "camera"
                                | "light"
                                | "mask"
                                | "group"
                                | "composite"
                                | "screen_effect"
                        ) =>
                {
                    let m = cam.mul(transform);
                    let x = n(o, "width", 100.).abs().max(1.) * 0.5;
                    let y = n(o, "height", 100.).abs().max(1.) * 0.5;
                    let corners = [m.xy(-x, -y), m.xy(x, -y), m.xy(x, y), m.xy(-x, y)];
                    if corners.iter().flatten().any(|v| !v.is_finite()) {
                        self.issue("out_of_range", &at, "变换后的坐标超出数值范围", None);
                    } else if corners
                        .iter()
                        .flatten()
                        .any(|v| !(-0.001..=1.001).contains(v))
                    {
                        self.issue(
                            "out_of_frame",
                            &at,
                            "布景中有部分或全部位于摄像机画面之外",
                            Some(st(o, "id")),
                        );
                    }
                }
                _ => (),
            }
        }
        for (i, block) in blocks.iter().enumerate() {
            self.block(block, &format!("/script/{i}"), objects, &ids);
        }
        self.bgm(s);
    }

    fn animations(
        &mut self,
        object: &V,
        at: &str,
        kind: &str,
        objects: &[V],
        ids: &BTreeMap<&str, usize>,
    ) {
        let animations = &object["animations"];
        let project = self.project;
        let has = |name: &str| animation_exists(project, object, name);
        for (i, item) in arr(object, "initialAnimations").iter().enumerate() {
            self.reference(
                &format!("{at}/initialAnimations/{i}/name"),
                &item["name"],
                has,
            );
        }
        if let Some(animations) = animations.as_object() {
            for (key, animation) in animations {
                let key = asset_links::escape(key);
                for (i, track) in arr(animation, "tracks").iter().enumerate() {
                    let at = format!("{at}/animations/{key}/tracks/{i}");
                    let target = st(track, "targetObjectId");
                    self.reference(
                        &format!("{at}/targetObjectId"),
                        &track["targetObjectId"],
                        |id| id == "_self" || ids.contains_key(id),
                    );
                    self.asset(
                        ids.get(target).map_or(kind, |&i| st(&objects[i], "type")),
                        st(track, "assetId"),
                        &format!("{at}/assetId"),
                    );
                    if matches!(st(track, "trackType"), "transform" | "visibility") {
                        for (j, key) in arr(track, "keyframes").iter().enumerate() {
                            self.numeric(key, &format!("{at}/keyframes/{j}"), "time", |n| {
                                (0. ..=1.).contains(&n)
                            });
                        }
                    }
                }
            }
        }
    }

    fn block(&mut self, block: &V, at: &str, objects: &[V], ids: &BTreeMap<&str, usize>) {
        self.numeric(block, at, "duration", |n| n >= 0.);
        self.numeric(
            &block["ttsConfig"],
            &format!("{at}/ttsConfig"),
            "duration",
            |n| n >= 0.,
        );
        self.reference(&format!("{at}/instanceId"), &block["instanceId"], |id| {
            ids.contains_key(id)
        });
        if let Some(p) = self.project {
            self.reference(&format!("{at}/actorId"), &block["actorId"], |id| {
                arr(p, "actors").iter().any(|a| a["id"] == id)
            });
        }
        self.asset(
            "expression",
            st(block, "expression"),
            &format!("{at}/expression"),
        );
        let actions = arr(block, "actions");
        if actions.is_empty() {
            return;
        }
        let last = timeline::slots(block).len().saturating_sub(1);
        for (i, action) in actions.iter().enumerate() {
            let at = format!("{at}/actions/{i}");
            let kind = st(action, "type");
            let q = &action["params"];
            let start = action["slotIndex"].as_u64().unwrap_or(0);
            self.numeric(action, &at, "slotIndex", |n| {
                n.fract() == 0. && n >= 0. && n < last as f64
            });
            self.numeric(action, &at, "slotSpan", |n| {
                n.fract() == 0. && n >= 1. && n + start as f64 <= last as f64
            });
            self.numeric(action, &at, "aaCharacter", |n| {
                n.fract() == 0.
                    && n >= 0.
                    && n < arr(&block["ttsConfig"], "aaCharacters").len() as f64
            });
            if kind.starts_with("camera_") {
                for key in ["width", "height", "zoom"] {
                    self.numeric(q, &format!("{at}/params"), key, |n| n > 0.);
                }
                let project = self.project;
                self.reference(
                    &format!("{at}/params/followTarget"),
                    &q["followTarget"],
                    |id| {
                        ids.contains_key(id)
                            || objects
                                .iter()
                                .filter(|o| {
                                    o["alias"] == id
                                        || project.is_some_and(|p| {
                                            arr(p, "actors").iter().any(|a| {
                                                a["id"].is_string()
                                                    && a["id"] == o["extraInfo"]["actorId"]
                                                    && a["alias"] == id
                                            })
                                        })
                                })
                                .count()
                                == 1
                            || project.is_none()
                    },
                );
            } else if kind == "set_scene_structure" {
                for (j, op) in arr(q, "operations").iter().enumerate() {
                    let at = format!("{at}/params/operations/{j}");
                    for key in ["groupId", "parentId", "restoreParentId"] {
                        self.reference(&format!("{at}/{key}"), &op[key], |id| ids.contains_key(id));
                    }
                    for key in ["memberIds", "objectIds"] {
                        self.refs(op, key, &at, ids);
                    }
                }
                for (j, obj) in arr(q, "objects").iter().enumerate() {
                    self.reference(&format!("{at}/params/objects/{j}/id"), &obj["id"], |id| {
                        ids.contains_key(id)
                    });
                }
            } else {
                self.reference(&format!("{at}/target"), &action["target"], |id| {
                    ids.contains_key(id)
                });
                if let Some(&idx) = ids.get(st(action, "target")) {
                    let o = &objects[idx];
                    self.asset(st(o, "type"), st(q, "refId"), &format!("{at}/params/refId"));
                    let project = self.project;
                    for (j, anim) in arr(q, "animations").iter().enumerate() {
                        self.reference(
                            &format!("{at}/params/animations/{j}/animName"),
                            &anim["animName"],
                            |id| animation_exists(project, o, id),
                        );
                    }
                }
            }
            self.reference(&format!("{at}/params/targetId"), &q["targetId"], |id| {
                ids.contains_key(id)
            });
            self.refs(q, "targetIds", &format!("{at}/params"), ids);
        }
    }

    fn bgm(&mut self, s: &V) {
        let Some(p) = self.project else { return };
        let Some((ep_index, ep, scene_index)) =
            arr(p, "episodes").iter().enumerate().find_map(|(i, ep)| {
                arr(ep, "scenes")
                    .iter()
                    .position(|candidate| candidate["id"] == s["id"])
                    .map(|j| (i, ep, j))
            })
        else {
            return;
        };
        let scenes = arr(ep, "scenes");
        for (i, track) in arr(ep, "bgmTracks").iter().enumerate() {
            let boundary = |key: &str| {
                scenes
                    .iter()
                    .position(|scene| scene["id"] == track[key]["sceneId"])
            };
            let start = boundary("start");
            let end = boundary("end");
            if start == Some(scene_index)
                || end == Some(scene_index)
                || (!start.is_some_and(|first| first > scene_index)
                    && !end.is_some_and(|last| last < scene_index))
            {
                let at = format!("/project/episodes/{ep_index}/bgmTracks/{i}");
                if let Some((start, end)) = start.zip(end) {
                    let reversed = start > end
                        || (start == end && {
                            let bound = if start == scene_index {
                                s
                            } else {
                                &scenes[start]
                            };
                            let block_pos = |key: &str| {
                                arr(bound, "script")
                                    .iter()
                                    .position(|b| b["id"] == track[key]["blockId"])
                            };
                            block_pos("start")
                                .zip(block_pos("end"))
                                .is_some_and(|(a, b)| a > b)
                        });
                    if reversed {
                        self.issue("out_of_range", &at, "配乐结束位置早于开始位置", None);
                    }
                }
                self.asset("bgm", st(track, "assetId"), &format!("{at}/assetId"));
                for key in ["start", "end"] {
                    let mark = &track[key];
                    self.reference(&format!("{at}/{key}/sceneId"), &mark["sceneId"], |_| {
                        boundary(key).is_some()
                    });
                    if let Some(index) = boundary(key) {
                        let bound = if index == scene_index {
                            s
                        } else {
                            &scenes[index]
                        };
                        self.reference(&format!("{at}/{key}/blockId"), &mark["blockId"], |id| {
                            arr(bound, "script").iter().any(|b| b["id"] == id)
                        });
                    }
                }
            }
        }
    }
}

fn animation_exists(project: Option<&V>, object: &V, name: &str) -> bool {
    let has = |o: &V| {
        o["animations"].as_object().is_some_and(|map| {
            map.contains_key(name) || map.values().any(|a| a["name"] == name || a["id"] == name)
        })
    };
    has(object)
        || (match project {
            Some(p) => has(timeline::asset(p, object)),
            // A scene-scoped call cannot rule out an animation in the asset library.
            None => !st(object, "refId").is_empty(),
        })
}

// Iterative, memoized parent walk. A loop cannot recurse or hang validation, and
// a whole chain has the same inherited visibility as in setup rendering.
fn world_matrix(
    index: usize,
    objects: &[V],
    parents: &[Option<usize>],
    chain: &mut [Option<usize>],
    world: &mut [Option<Aff>],
    visible: &mut [bool],
) -> std::result::Result<Aff, Option<usize>> {
    let mut path = Vec::new();
    let mut next = index;
    let (mut transform, mut show) = loop {
        if let Some(m) = world[next] {
            break (m, visible[next]);
        }
        if chain[next].is_some() {
            return Err((chain[next] == Some(index)).then_some(next));
        }
        chain[next] = Some(index);
        path.push(next);
        let Some(parent) = parents[next] else {
            break (Aff(1., 0., 0., 0., 1., 0.), true);
        };
        next = parent;
    };
    for i in path.into_iter().rev() {
        let o = &objects[i];
        transform = transform.mul(Aff::local(o));
        show &= o["visible"] != false && o["spawned"] != false && n(o, "alpha", 1.) > 0.;
        world[i] = Some(transform);
        visible[i] = show;
    }
    Ok(world[index].expect("resolved the full path"))
}

#[cfg(test)]
mod tests;
