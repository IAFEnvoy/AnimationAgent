//! Revision-bound scene track editing and the separate editor-only project tools.
mod characters;
#[cfg(test)]
mod coverage;
mod definitions;
pub(super) mod video;
use super::*;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Edit {
    Insert {
        index: usize,
        kind: Kind,
        duration_ms: u32,
    },
    Duplicate {
        index: usize,
    },
    Remove {
        index: usize,
    },
    Move {
        index: usize,
        to: usize,
    },
    Mute {
        index: usize,
        muted: bool,
    },
    Retime {
        index: usize,
        duration_ms: u32,
    },
    InsertKey {
        index: usize,
        time: f32,
        values: V,
    },
    PatchKey {
        index: usize,
        key: usize,
        values: V,
    },
    MoveKey {
        index: usize,
        key: usize,
        time: f32,
    },
    RemoveKey {
        index: usize,
        key: usize,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Transform,
    Visibility,
}

const OPS: &[&str] = &[
    "insert",
    "duplicate",
    "remove",
    "move",
    "mute",
    "retime",
    "insert_key",
    "patch_key",
    "move_key",
    "remove_key",
];
const EDIT_HELP: &str = " Zero-based indices are evaluated after previous edits. Ops: insert(index,kind=transform or visibility,duration_ms), duplicate(index), remove(index), move(index,to), mute(index,muted), retime(index,duration_ms), insert_key(index,time,values), patch_key(index,key,values), move_key(index,key,time), remove_key(index,key). Key times are normalized [0,1]. Values: x,y,rotation (radians),scaleX,scaleY,alpha,aaShearX,flipX for transform; alpha only for visibility. Key editing and retime require non-XFL transform/visibility tracks.";

fn edit_schema() -> V {
    json!({"type":"array","minItems":1,"maxItems":128,"items":{"type":"object","required":["op"],"properties":{"op":{"type":"string","enum":OPS}}}})
}

/// Add these to the trusted editor MCP catalog only, not the one-scene Agent catalog.
pub(crate) fn project_specs() -> [V; 7] {
    [
        definitions::inspect_spec(),
        definitions::edit_spec(),
        characters::inspect_spec(),
        characters::edit_spec(),
        video::inspect_spec(),
        video::spec(true),
        video::spec(false),
    ]
}

pub(crate) fn project_read(project: &V, name: &str, args: &V) -> Result<Option<V>> {
    match name {
        "inspect_video_clips" => Ok(Some(video::inspect(project, args)?)),
        "preview_video_clip" => Ok(Some(video::run(&mut project.clone(), args, true)?)),
        "inspect_animation" => Ok(Some(definitions::inspect(project, args)?)),
        "inspect_character_model" => Ok(Some(characters::inspect(project, args)?)),
        _ => Ok(None),
    }
}

pub(crate) fn is_project_write(name: &str) -> bool {
    matches!(
        name,
        "apply_shared_track_edits"
            | "apply_character_model"
            | "apply_video_clip"
            | "apply_project_batch"
            | "import_library_item"
    )
}

/// Must run against the live project inside editor::transact, or on a detached
/// desktop candidate followed by a locked compare-and-commit. Never pass the Agent's
/// scene-only state or a stale pre-transaction snapshot. Errors leave `project` unchanged.
pub(crate) fn project_write(project: &mut V, name: &str, args: &V) -> Result<Option<V>> {
    match name {
        "apply_project_batch" => production::project_batch(project,args,true).map(Some),
        "apply_shared_track_edits" => Ok(Some(definitions::apply(project, args)?)),
        "apply_video_clip" => Ok(Some(video::run(project, args, false)?)),
        "apply_character_model" => Ok(Some(characters::apply(project, args)?)),
        _ => Ok(None),
    }
}

pub(super) fn project_revision(project: &V) -> String {
    // Legacy screenplays mirror episodes; transactions regenerate the mirror after
    // mutation. Hash the canonical view so an edit response survives that sync.
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    if let Some(fields) = project.as_object() {
        for (key, value) in fields {
            if key != "screenplays" {
                key.hash(&mut hash);
                value.hash(&mut hash);
            }
        }
    }
    format!("{:016x}", hash.finish())
}

pub(super) fn check_project_revision(project: &V, revision: &str) -> Result<()> {
    ensure!(
        revision == project_revision(project),
        "工程版本不匹配，请重新检查定义"
    );
    Ok(())
}

fn nonempty(value: &str) -> Result<&str> {
    ensure!(!value.trim().is_empty(), "需要非空标识符");
    Ok(value)
}

fn unique_index(list: &V, field: &str, key: &str) -> Result<usize> {
    nonempty(key)?;
    let mut matches = list
        .as_array()
        .context("定义集合不是数组")?
        .iter()
        .enumerate()
        .filter(|(_, value)| value[field] == key);
    let (index, _) = matches.next().context("找不到指定定义")?;
    ensure!(matches.next().is_none(), "定义标识重复");
    Ok(index)
}

pub(super) fn scene_position(project: &V, key: &str) -> Result<(usize, usize)> {
    nonempty(key)?;
    let mut matches = project["episodes"]
        .as_array()
        .context("缺少分集")?
        .iter()
        .enumerate()
        .flat_map(|(e, ep)| {
            ep["scenes"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .map(move |(s, scene)| (e, s, scene))
        })
        .filter(|(_, _, scene)| scene["id"] == key);
    let (e, s, _) = matches.next().context("找不到场景")?;
    ensure!(matches.next().is_none(), "场景 ID 重复");
    Ok((e, s))
}

fn string_schema() -> V {
    json!({"type":"string","minLength":1})
}

fn parse_edits(raw: &V) -> Result<Vec<Edit>> {
    ensure!(
        raw.as_array().is_some_and(|a| (1..=128).contains(&a.len())),
        "需要 1 至 128 个轨道操作"
    );
    Ok(serde_json::from_value(raw.clone())?)
}

enum TrackScope {
    Local,
    Shared,
    PresetGroup,
}

fn apply_edits(tracks: &mut V, edits: Vec<Edit>, scope: TrackScope) -> Result<()> {
    let tracks = tracks.as_array_mut().context("缺少动画轨道数组")?;
    for edit in edits {
        if !matches!(scope, TrackScope::Local)
            && let Some(index) = edit.existing_track()
        {
            editable(tracks.get(index).context("轨道索引越界")?)?;
        }
        edit.apply(tracks, !matches!(scope, TrackScope::PresetGroup))?;
    }
    Ok(())
}

pub(super) fn spec() -> V {
    tool(
        "apply_track_edits",
        &format!(
            "Atomic edits to one scene object's existing local animation map entry. Get the object ID, animation map key, and revision from read_scene. Returns the updated scene and revision.{EDIT_HELP}"
        ),
        json!({
            "scene":{"type":"string","minLength":1}, "revision":{"type":"string","minLength":1},
            "object":{"type":"string","minLength":1}, "animation":{"type":"string","minLength":1},
            "edits":edit_schema()
        }),
        &["scene", "revision", "object", "animation", "edits"],
    )
}

pub(super) fn apply(scene: &V, args: &V) -> Result<V> {
    super::check_revision(scene, args)?;
    let object = args["object"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("需要对象 ID")?;
    let animation = args["animation"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("需要动画键")?;
    let edits = parse_edits(&args["edits"])?;
    let mut next = scene.clone();
    let tracks = next
        .pointer_mut("/setup/objects")
        .and_then(V::as_array_mut)
        .context("缺少布景对象")?
        .iter_mut()
        .find(|o| o["id"] == object)
        .context("找不到布景对象")?
        .get_mut("animations")
        .and_then(|v| v.get_mut(animation))
        .and_then(|v| v.get_mut("tracks"))
        .context("找不到对象本地动画轨道")?;
    apply_edits(tracks, edits, TrackScope::Local)?;
    crate::editor::validate(&next)?;
    Ok(next)
}

impl Edit {
    fn existing_track(&self) -> Option<usize> {
        Some(match *self {
            Self::Insert { .. } => return None,
            Self::Duplicate { index }
            | Self::Remove { index }
            | Self::Move { index, .. }
            | Self::Mute { index, .. }
            | Self::Retime { index, .. }
            | Self::InsertKey { index, .. }
            | Self::PatchKey { index, .. }
            | Self::MoveKey { index, .. }
            | Self::RemoveKey { index, .. } => index,
        })
    }
    fn apply(self, tracks: &mut Vec<V>, self_target: bool) -> Result<()> {
        use Edit::*;
        match self {
            Insert {
                index,
                kind,
                duration_ms,
            } => {
                ensure!(index <= tracks.len(), "插入轨道位置越界");
                ensure!(tracks.len() < 1024, "轨道数达到上限");
                let kind = match kind {
                    Kind::Transform => "transform",
                    Kind::Visibility => "visibility",
                };
                let mut track = json!({"trackType":kind,"duration":duration(duration_ms)?,"keyframes":[{"time":0},{"time":1}]});
                if self_target {
                    track["targetObjectId"] = json!("_self");
                }
                tracks.insert(index, track);
            }
            Duplicate { index } => {
                ensure!(tracks.len() < 1024, "轨道数达到上限");
                let copy = tracks.get(index).context("轨道索引越界")?.clone();
                tracks.insert(index + 1, copy);
            }
            Remove { index } => {
                ensure!(index < tracks.len(), "轨道索引越界");
                tracks.remove(index);
            }
            Move { index, to } => {
                ensure!(index < tracks.len() && to < tracks.len(), "轨道索引越界");
                let track = tracks.remove(index);
                tracks.insert(to, track);
            }
            Mute { index, muted } => {
                tracks
                    .get_mut(index)
                    .and_then(V::as_object_mut)
                    .context("无效轨道")?
                    .insert("aaMuted".into(), json!(muted));
            }
            Retime { index, duration_ms } => {
                let track = tracks.get_mut(index).context("轨道索引越界")?;
                editable(track)?;
                track["duration"] = json!(duration(duration_ms)?);
            }
            InsertKey {
                index,
                time,
                values,
            } => {
                let track = tracks.get_mut(index).context("轨道索引越界")?;
                check_values(track, &values)?;
                let keys = keys(track)?;
                ensure!(keys.len() < 4096, "关键帧数达到上限");
                let mut key = json!({"time":time});
                patch(&mut key, values)?;
                insert_key(keys, key, time)?;
            }
            PatchKey { index, key, values } => {
                let track = tracks.get_mut(index).context("轨道索引越界")?;
                check_values(track, &values)?;
                patch(keys(track)?.get_mut(key).context("关键帧索引越界")?, values)?;
            }
            MoveKey { index, key, time } => {
                let keys = keys(tracks.get_mut(index).context("轨道索引越界")?)?;
                ensure!(key < keys.len(), "关键帧索引越界");
                let mut pose = keys.remove(key);
                pose["time"] = json!(time);
                insert_key(keys, pose, time)?;
            }
            RemoveKey { index, key } => {
                let keys = keys(tracks.get_mut(index).context("轨道索引越界")?)?;
                ensure!(
                    key < keys.len() && keys.len() > 1,
                    "索引越界或无法移除最后一个关键帧"
                );
                keys.remove(key);
            }
        }
        Ok(())
    }
}

fn duration(ms: u32) -> Result<u32> {
    ensure!((1..=86_400_000).contains(&ms), "轨道时长越界");
    Ok(ms)
}

fn editable(track: &V) -> Result<()> {
    ensure!(
        track["aaXfl"] != true
            && matches!(
                track["trackType"].as_str(),
                Some("transform" | "visibility")
            ),
        "仅支持非 XFL 的变换与透明度轨道"
    );
    Ok(())
}

fn keys(track: &mut V) -> Result<&mut Vec<V>> {
    editable(track)?;
    let keys = track
        .get_mut("keyframes")
        .and_then(V::as_array_mut)
        .context("缺少关键帧数组")?;
    let mut prev = -1.;
    for key in keys.iter() {
        let time = key_time(key).context("无效关键帧时间")?;
        ensure!(
            (0. ..=1.).contains(&time) && time > prev,
            "关键帧必须严格按时间排序"
        );
        prev = time;
    }
    Ok(keys)
}

fn key_time(key: &V) -> Option<f32> {
    key["time"].as_f64().map(|t| t as f32)
}

fn insert_key(keys: &mut Vec<V>, pose: V, time: f32) -> Result<()> {
    ensure!((0. ..=1.).contains(&time), "关键帧时间越界");
    let i = keys.partition_point(|key| key_time(key).unwrap() < time);
    ensure!(
        keys.get(i).and_then(key_time) != Some(time),
        "时间位置已有关键帧"
    );
    keys.insert(i, pose);
    Ok(())
}

fn check_values(track: &V, values: &V) -> Result<()> {
    editable(track)?;
    let values = values
        .as_object()
        .filter(|v| !v.is_empty())
        .context("需要关键帧字段")?;
    for (name, value) in values {
        let valid = match name.as_str() {
            "alpha" => value.as_f64().is_some_and(|n| (0. ..=1.).contains(&n)),
            "flipX" if track["trackType"] == "transform" => value.is_boolean(),
            "x" | "y" | "rotation" | "scaleX" | "scaleY" | "aaShearX"
                if track["trackType"] == "transform" =>
            {
                value.as_f64().is_some_and(|n| n.abs() <= 1e6)
            }
            _ => false,
        };
        ensure!(valid, "关键帧字段无效: {name}");
    }
    Ok(())
}

fn patch(key: &mut V, mut values: V) -> Result<()> {
    key.as_object_mut()
        .context("无效关键帧")?
        .append(values.as_object_mut().context("需要关键帧字段")?);
    Ok(())
}
