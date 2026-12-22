use super::*;
use std::{
    io::{Read, Write},
    path::Path,
};

const LIMIT: u64 = 8 * 1024 * 1024;

fn validate(p: &V) -> Result<()> {
    ensure!(!st(p, "name").trim().is_empty(), "缺少动作名称");
    let mut keys = std::collections::HashSet::new();
    for row in arr(p, "expectedTargets") {
        let key = st(row, "key");
        ensure!(!key.is_empty() && keys.insert(key), "目标键缺失或重复");
    }
    ensure!(!arr(p, "targetTracks").is_empty(), "没有轨道组");
    for group in arr(p, "targetTracks") {
        ensure!(keys.contains(st(group, "targetKey")), "未定义的轨道目标");
        ensure!(!arr(group, "tracks").is_empty(), "空轨道组");
        for track in arr(group, "tracks") {
            match st(track, "trackType") {
                "transform" | "visibility" => {
                    let frames = arr(track, "keyframes");
                    ensure!(!frames.is_empty(), "动作缺少关键帧");
                    let mut last = 0.;
                    for frame in frames {
                        let time = frame["time"].as_f64().context("关键帧缺少时间")?;
                        ensure!(
                            (last..=1.).contains(&time),
                            "关键帧时间应在 0–1 内按顺序排列"
                        );
                        if !frame["aaCurve"].is_null() {
                            let curve = arr(frame, "aaCurve");
                            ensure!(
                                curve.len() == 4
                                    && curve.iter().all(|point| {
                                        point.as_array().is_some_and(|xy| {
                                            xy.len() == 2
                                                && xy.iter().all(|v| {
                                                    v.as_f64()
                                                        .is_some_and(|f| (f as f32).is_finite())
                                                })
                                        })
                                    }),
                                "无效的缓动曲线"
                            );
                        }
                        ensure!(
                            frame["out"].is_null() || frame["out"].is_object(),
                            "无效的独立出帧"
                        );
                        last = time;
                    }
                }
                "effect" => ensure!(track["effectParams"].is_object(), "缺少效果参数"),
                "frame_sequence" => (),
                _ => anyhow::bail!("不支持的轨道类型"),
            }
        }
    }
    Ok(())
}

pub(super) fn read(path: &Path) -> Result<V> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= LIMIT, "预设超过 8 MiB");
    let mut value: V = serde_json::from_slice(&bytes)?;
    validate(&value)?;
    value["id"] = json!(uid());
    value["origin"] = json!("user");
    Ok(value)
}

pub(super) fn write(path: &Path, value: &V) -> Result<()> {
    validate(value)?;
    let bytes = serde_json::to_vec_pretty(value)?;
    ensure!(bytes.len() as u64 <= LIMIT, "预设超过 8 MiB");
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().context("无效的预设路径")?)?;
    tmp.write_all(&bytes)?;
    tmp.flush()?;
    tmp.persist(path)?;
    Ok(())
}

pub(super) fn dialog() -> rfd::FileDialog {
    rfd::FileDialog::new().add_filter("动作预设", &["json"])
}

#[test]
fn invalid_segments_are_rejected_before_import() {
    let mut p = json!({"name":"motion","expectedTargets":[{"key":"root"}],"targetTracks":[{"targetKey":"root","tracks":[{"trackType":"transform","keyframes":[{"time":0.5},{"time":0.2}]}]}]});
    assert!(validate(&p).is_err());
    p["targetTracks"][0]["tracks"][0]["keyframes"][1] = json!({"time":1,"aaCurve":[1,2,3,4]});
    assert!(validate(&p).is_err());
    p["targetTracks"][0]["tracks"][0]["keyframes"][1] = json!({"time":1});
    assert!(validate(&p).is_ok());
}

// Single-target shortcuts do not require the named skeleton used by locomotion.json.
pub(super) fn quick() -> &'static [V] {
    static ITEMS: std::sync::OnceLock<Vec<V>> = std::sync::OnceLock::new();
    ITEMS.get_or_init(|| {
        let motion = |id:&str,name:&str,ms:u32,repeat:bool,frames:V| json!({
            "id":format!("quick-{id}"),"name":name,"origin":"system","category":"quick",
            "loop":repeat,"duration":ms,"fillMode":"forwards",
            "expectedTargets":[{"key":"subject","recommendedName":"_self"}],
            "targetTracks":[{"targetKey":"subject","tracks":[{
                "trackType":"transform","duration":ms,"easing":"linear","keyframes":frames
            }]}]
        });
        vec![
            motion("nod","点头",560,false,json!([
                {"time":0,"aaEase":-40},{"time":0.32,"rotation":0.16,"y":13,"scaleY":0.94,"aaEase":65},
                {"time":0.72,"rotation":-0.04,"y":-3},{"time":1}
            ])),
            motion("shock","震惊",640,false,json!([
                {"time":0,"aaEase":85},{"time":0.17,"y":-66,"scaleX":1.14,"scaleY":1.24,"rotation":-0.06},
                {"time":0.42,"y":-48,"scaleX":1.1,"scaleY":1.12},{"time":0.72,"y":6,"scaleX":1.05,"scaleY":0.92},{"time":1}
            ])),
            motion("tremble","发抖",240,true,json!([
                {"time":0},{"time":0.16,"x":-5,"rotation":-0.022},{"time":0.33,"x":5,"rotation":0.018},
                {"time":0.5,"x":-4,"y":-2},{"time":0.67,"x":4,"rotation":0.02},{"time":0.84,"x":-3},{"time":1}
            ])),
            motion("pop","弹入",520,false,json!([
                {"time":0,"scaleX":0.05,"scaleY":0.05,"alpha":0,"aaEase":70},
                {"time":0.55,"scaleX":1.18,"scaleY":1.18},{"time":0.8,"scaleX":0.94,"scaleY":0.94},{"time":1}
            ])),
            motion("fly","飞出",600,false,json!([
                {"time":0},{"time":0.2,"x":-38,"aaEase":-90},
                {"time":1,"x":1800,"y":-240,"rotation":0.32,"alpha":0}
            ])),
            motion("shake-head","摇头",660,false,json!([
                {"time":0},{"time":0.2,"rotation":-0.14,"x":-12},{"time":0.5,"rotation":0.14,"x":12},
                {"time":0.8,"rotation":-0.07,"x":-6},{"time":1}
            ])),
            motion("jump","跳跃",720,false,json!([
                {"time":0},{"time":0.15,"scaleY":0.86,"y":10,"aaEase":90},
                {"time":0.53,"y":-140,"aaEase":-90},{"time":0.88,"scaleY":0.9,"y":8},{"time":1}
            ])),
            motion("float","悬浮",1800,true,json!([
                {"time":0,"aaCurve":[[0,0],[0.42,0],[0.58,1],[1,1]]},
                {"time":0.5,"y":-24,"aaCurve":[[0,0],[0.42,0],[0.58,1],[1,1]]},{"time":1}
            ])),
        ]
    })
}

#[test]
fn quick_actions_bind_without_a_skeleton_and_roundtrip() -> Result<()> {
    let objects = [json!({"id":"solo"})];
    let mut owner = objects[0].clone();
    for item in quick() {
        validate(item)?;
        let animation = bind(&objects, "solo", item)?;
        assert_eq!(animation["tracks"][0]["targetObjectId"], "_self");
        let frames = arr(&animation["tracks"][0], "keyframes");
        assert_eq!(frames.first().unwrap()["time"], 0);
        assert_eq!(frames.last().unwrap()["time"], 1);
        validate(&preset(&objects, "solo", &animation)?)?;
        presets::install(&mut owner, animation.clone(), false)?;
        assert!(presets::install(&mut owner, animation, false).is_err());
    }
    assert_eq!(arr(&owner, "initialAnimations").len(), quick().len());
    Ok(())
}
