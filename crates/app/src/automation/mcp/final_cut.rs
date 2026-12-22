use super::*;
use crate::timeline::{VideoClip, arr};

/// Pre-export checks use the same snapshot, never open a decoder or write media.
pub(crate) fn check(s: &V, args: &V, context: Option<(&V, &Path)>) -> Result<V> {
    check_revision(s, args)?;
    let mut report = validate::scene(s, args, context)?;
    let quality = quality::check(s, args)?;
    let end = quality["duration_ms"].as_f64().context("场景时长无效")? as f32;
    let mut warnings = report["warnings"].as_u64().unwrap_or_default()
        + quality["warnings"].as_u64().unwrap_or_default();
    let mut issues = report["issues"]
        .take()
        .as_array()
        .cloned()
        .unwrap_or_default();
    for mut issue in arr(&quality, "issues").iter().cloned() {
        issue["severity"] = json!("warning");
        issues.push(issue);
    }
    let script_end = arr(s, "script")
        .iter()
        .map(crate::timeline::duration)
        .sum::<f32>();
    let mut videos = 0;
    for (i, o) in arr(&s["setup"], "objects").iter().enumerate() {
        let a = crate::render::material(context.map_or(&V::Null, |(p, _)| p), o);
        if a["type"] != "video" && !o["videoClip"].is_object() {
            continue;
        }
        videos += 1;
        let c = VideoClip::read(o, a);
        let mut warn = |code: &str, message: &str| {
            warnings += 1;
            if issues.len() < 256 {
                issues.push(json!({"severity":"warning","code":code,"location":format!("/setup/objects/{i}/videoClip"),"object":o["id"],"time_ms":c.start_ms,"message":message}));
            }
        };
        if c.start_ms >= end {
            warn("video_after_scene", "视频起点不在场景播放范围内");
        } else if c.start_ms + c.duration_ms() > end + 1. {
            warn("video_cut_short", "场景结束时视频尚未播完，请确认剪切点");
        } else if script_end > 0. && c.start_ms + c.duration_ms() > script_end + 1. {
            warn(
                "video_outlasts_script",
                "视频延长了剧本时长，请确认尾段画面和声音",
            );
        }
        if c.fade_in_ms + c.fade_out_ms > c.duration_ms() {
            warn("video_fade_overlap", "视频淡入和淡出重叠");
        }
        if c.audio_enabled && c.volume == 0. {
            warn("video_silent", "已启用原声但音量为零");
        }
        if a["type"] == "video"
            && o.get("videoClip").is_some()
            && tracks::video::patch(o, a, &o["videoClip"]).is_err()
        {
            warn(
                "video_normalized",
                "原始剪辑参数无效或超出素材范围，请核对有效剪辑",
            );
        }
    }
    report["warnings"] = json!(warnings);
    report["truncated"] = json!(
        warnings + report["errors"].as_u64().unwrap_or_default() > issues.len().min(256) as u64
    );
    issues.truncate(256);
    report["issues"] = V::Array(issues);
    report["videos"] = json!(videos);
    for key in ["duration_ms", "layout_samples"] {
        report[key] = quality[key].clone();
    }
    Ok(report)
}
