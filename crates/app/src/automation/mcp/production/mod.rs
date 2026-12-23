//! Revision-bound production reports. The in-process Agent only sees one scene.
use super::*;
use crate::timeline::{arr, duration, length, st};
use std::collections::HashSet;
mod batch;
#[cfg(test)]
mod tests;
pub(super) use batch::{project_batch, scene_batch};

pub(super) fn specs() -> Vec<V> {
    let string = json!({"type":"string","minLength":1});
    let mut specs = vec![tool(
        "diagnose_project",
        "Read-only project preflight. Pages through scenes in episode order, checking references, local files and timing. Use next_offset and project_revision for subsequent pages. Not a render.",
        json!({"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":16},"project_revision":string}),
        &[],
    )];
    for (name, help) in [
        (
            "diagnose_timeline",
            "Read timing, block intervals, actions, missing speech and keyframe ordering. Times in scene ms; no render or audio decode.",
        ),
        (
            "list_production_tasks",
            "Generate a read-only prioritized checklist from scene validation and timeline findings. Status is not persisted. Project files checked only on editor endpoint.",
        ),
    ] {
        specs.push(tool(
            name,
            help,
            json!({"scene":string,"revision":string}),
            &["scene", "revision"],
        ));
    }
    specs.extend(batch::specs());
    specs
}

fn timeline(s: &V) -> Result<V> {
    let mut blocks = vec![];
    let mut issues = vec![];
    let mut count = 0usize;
    let mut report = |code: &str, location: String, message: &str| {
        count += 1;
        if issues.len() < 64 {
            issues.push(
                json!({"code":code,"location":location,"message":message,"severity":"warning"}),
            );
        }
    };
    let mut at = 0.;
    let mut actions = 0usize;
    let script = arr(s, "script");
    if script.is_empty() {
        report("empty_script", "/script".into(), "核对空剧本场景的播放时长");
    }
    for (i, b) in script.iter().enumerate() {
        let ms = duration(b);
        let end = at + ms;
        ensure!(end.is_finite(), "时间轴时长无效");
        let path = format!("/script/{i}");
        if b["type"] == "action" && !b["duration"].as_f64().is_some_and(|v| v > 0.) {
            report(
                "invalid_duration",
                format!("{path}/duration"),
                "设置正数动作时长",
            );
        }
        if matches!(st(b, "type"), "dialogue" | "narration") && !st(b, "text").trim().is_empty() {
            if st(&b["ttsConfig"], "audioPath").trim().is_empty() {
                report(
                    "missing_voice",
                    format!("{path}/ttsConfig"),
                    "补配音或确认保留静音",
                );
            }
            if st(b, "text").chars().filter(|c| !c.is_whitespace()).count() as f32 > ms * 0.012 {
                report("fast_speech", format!("{path}/text"), "检查语速和台词时长");
            }
        }
        let events = arr(b, "actions");
        actions += events.len();
        if !events.is_empty() {
            let slots = crate::timeline::slots(b).len().saturating_sub(1) as u64;
            for (j, a) in events.iter().enumerate() {
                let start = a["slotIndex"].as_u64().unwrap_or_default();
                let span = a["slotSpan"].as_u64().unwrap_or(1);
                if span == 0 || start.saturating_add(span) > slots {
                    report(
                        "action_outside_slots",
                        format!("{path}/actions/{j}"),
                        "调整超出剧本段的动作槽位",
                    );
                }
            }
        }
        if i < 128 {
            blocks.push(json!({"id":b["id"],"index":i,"type":b["type"],"start_ms":at,"end_ms":end,"actions":events.len()}));
        }
        at = end;
    }
    let mut tracks = 0;
    for (i, o) in arr(&s["setup"], "objects").iter().enumerate() {
        for (key, anim) in o["animations"].as_object().into_iter().flatten() {
            for (j, t) in arr(anim, "tracks").iter().enumerate() {
                tracks += 1;
                let mut previous = -1.;
                for (k, f) in arr(t, "keyframes").iter().enumerate() {
                    let time = f["time"].as_f64().unwrap_or(-1.);
                    if !(0. ..=1.).contains(&time) || time < previous {
                        let key = key.replace('~', "~0").replace('/', "~1");
                        report(
                            "key_time_order",
                            format!("/setup/objects/{i}/animations/{key}/tracks/{j}/keyframes/{k}"),
                            "按 0–1 归一化时间排列关键帧",
                        );
                    }
                    previous = time;
                }
            }
        }
    }
    let end = length(s);
    ensure!(end.is_finite(), "时间轴时长无效");
    Ok(
        json!({"scene":s["id"],"revision":version(s),"duration_ms":end,"script_ms":at,"blocks":blocks,
        "block_count":script.len(),"actions":actions,"tracks":tracks,"warnings":count,"issues":issues,
        "truncated":count>64 || script.len()>128,"rendered":false}),
    )
}

pub(super) fn report(s: &V, args: &V, context: Option<(&V, &Path)>) -> Result<V> {
    check_revision(s, args)?;
    let timing = timeline(s)?;
    let validation = validate::scene(s, args, context)?;
    let mut tasks = arr(&validation, "issues")
        .iter()
        .chain(arr(&timing, "issues"))
        .collect::<Vec<_>>();
    tasks.sort_by_key(|v| v["severity"] != "error");
    let errors = validation["errors"].as_u64().unwrap_or_default();
    let warnings = validation["warnings"].as_u64().unwrap_or_default()
        + timing["warnings"].as_u64().unwrap_or_default();
    let tasks=tasks.into_iter().take(64).map(|item|json!({
        "id":version(&json!([s["id"],item])),"priority":if item["severity"]=="error"{"P0"}else{"P1"},
        "status":"open","code":item["code"],"location":item["location"],"task":item["message"]
    })).collect::<Vec<_>>();
    Ok(
        json!({"scene":s["id"],"revision":version(s),"project_checks":context.is_some(),"rendered":false,
        "duration_ms":timing["duration_ms"],"errors":errors,"warnings":warnings,"truncated":errors+warnings>tasks.len() as u64,"tasks":tasks}),
    )
}

pub(super) fn diagnose(s: &V, args: &V) -> Result<V> {
    check_revision(s, args)?;
    timeline(s)
}

pub(super) fn project(p: &V, root: &Path, args: &V) -> Result<V> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Page {
        #[serde(default)]
        offset: usize,
        limit: Option<usize>,
        project_revision: Option<String>,
    }
    let page: Page = serde_json::from_value(args.clone())?;
    if let Some(rev) = page.project_revision {
        tracks::check_project_revision(p, &rev)?;
    } else {
        ensure!(page.offset == 0, "翻页需要工程版本");
    }
    let limit = page.limit.unwrap_or(8);
    ensure!((1..=16).contains(&limit), "每页 1–16 个场景");
    let mut ids = HashSet::new();
    let mut duplicate = HashSet::new();
    for s in scenes(p) {
        let key = st(s, "id");
        if !ids.insert(key) {
            duplicate.insert(key);
        }
    }
    let mut rows = vec![];
    let mut total = 0;
    let mut errors = 0;
    let mut warnings = 0;
    for (ei, ep) in arr(p, "episodes").iter().enumerate() {
        for (si, s) in arr(ep, "scenes").iter().enumerate() {
            total += 1;
            if total <= page.offset || rows.len() >= limit {
                continue;
            }
            let key = st(s, "id");
            let mut row = if key.trim().is_empty() || duplicate.contains(key) {
                json!({"scene":key,"errors":1,"warnings":0,"tasks":[{"priority":"P0","code":"invalid_scene_id","task":"修复缺失或重复的场景 ID"}]})
            } else {
                report(
                    s,
                    &json!({"scene":key,"revision":version(s)}),
                    Some((p, root)),
                )?
            };
            row["episode"] = ep["id"].clone();
            row["location"] = json!(format!("/episodes/{ei}/scenes/{si}"));
            errors += row["errors"].as_u64().unwrap_or_default();
            warnings += row["warnings"].as_u64().unwrap_or_default();
            rows.push(row);
        }
    }
    ensure!(page.offset <= total, "分页越界");
    let next = page.offset + rows.len();
    Ok(
        json!({"project_revision":tracks::project_revision(p),"scene_count":total,"next_offset":(next<total).then_some(next),
        "page_errors":errors,"page_warnings":warnings,"scenes":rows,"rendered":false}),
    )
}
