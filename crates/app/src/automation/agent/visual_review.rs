use super::*;
use crate::timeline::{arr, st};

pub(super) const UNAVAILABLE: &str =
    "Agent 未收到候选场景的工程渲染上下文。附图仅代表原场景，写入前执行本地布局和语速抽样。";

pub(super) fn enabled(task: &str, image: Option<&str>) -> bool {
    // Require an explicit opt-in on the current task, not an inference from chat or image content.
    image.is_some_and(|png| !png.is_empty())
        && task
            .trim_start()
            .split(['\n', '。', '：', '，'])
            .next()
            .is_some_and(|clause| {
                matches!(
                    clause.trim(),
                    "/visual-review"
                        | "写入前视觉复核"
                        | "请在写入前进行视觉复核"
                        | "请先视觉复核再写入"
                )
            })
}

pub(super) fn remove_history_frames(history: &mut [V]) {
    for message in history.iter_mut().filter(|m| m["role"] == "tool") {
        let Some(content) = message["content"]
            .as_str()
            .filter(|s| s.contains("image/png"))
        else {
            continue;
        };
        let Ok(V::Object(mut result)) = serde_json::from_str::<V>(content) else {
            continue;
        };
        if result.get("kind").and_then(V::as_str) == Some("layout")
            && result
                .get("frame")
                .is_some_and(|frame| frame["mimeType"] == "image/png")
        {
            result.remove("frame");
            message["content"] = json!(V::Object(result).to_string());
        }
    }
}

#[derive(Debug, Eq, Hash, PartialEq)]
enum Issue {
    OutsideCamera(String),
    FastSpeech(String),
}

fn issues(scene: &V) -> Result<HashSet<Issue>> {
    let args = json!({"scene":scene["id"],"revision":version(scene)});
    let mcp::Outcome::Read(report) = mcp::scoped(scene, "check_animation_quality", &args)? else {
        bail!("无法读取写入前质量诊断");
    };
    ensure!(report["truncated"] == false, "写入前质量诊断超出报告上限");
    arr(&report, "issues")
        .iter()
        .map(|issue| match st(issue, "code") {
            "outside_camera" => Ok(Issue::OutsideCamera(
                issue["object"].as_str().context("缺少出画对象 ID")?.into(),
            )),
            "fast_speech" => {
                // A block may move to another index in an edit. Match by stable ID.
                let index = st(issue, "location")
                    .strip_prefix("/script/")
                    .context("语速诊断缺少段落位置")?
                    .parse::<usize>()?;
                let block = arr(scene, "script").get(index).context("段落位置越界")?;
                Ok(Issue::FastSpeech(id(block)?.into()))
            }
            _ => bail!("未知的写入前质量诊断"),
        })
        .collect()
}

// Only reduce a single proposed static prop translation. Do not alter the script, camera,
// parented objects, or any fields outside the proposal. Keep the furthest tested good position.
fn repair_translation(
    before: &V,
    after: &mut V,
    object: &str,
    baseline: &HashSet<Issue>,
) -> Result<bool> {
    let Some(index) = arr(&before["setup"], "objects")
        .iter()
        .position(|o| o["id"] == object)
    else {
        return Ok(false);
    };
    let path = format!("/setup/objects/{index}");
    let original = &before["setup"]["objects"][index];
    let Some(proposed) = after.pointer(&path) else {
        return Ok(false);
    };
    if original["type"] != "prop"
        || !st(original, "parentId").is_empty()
        || proposed["id"] != object
    {
        return Ok(false);
    }
    let mut axes = Vec::new();
    for axis in ["x", "y"] {
        if original[axis] != proposed[axis] {
            let (Some(start), Some(end)) = (original[axis].as_f64(), proposed[axis].as_f64())
            else {
                return Ok(false);
            };
            if ![start, end].iter().all(|v| (*v as f32).is_finite()) {
                return Ok(false);
            }
            axes.push((axis, start, end));
        }
    }
    if axes.is_empty() {
        return Ok(false);
    }
    let mut trial = after.clone();
    trial["title"] = before["title"].clone();
    for &(axis, _, _) in &axes {
        trial.pointer_mut(&path).unwrap()[axis] = original[axis].clone();
    }
    if trial != *before {
        return Ok(false);
    }
    trial["title"] = after["title"].clone();
    let (mut good, mut bad) = (0.0, 1.0);
    for _ in 0..8 {
        let fraction = (good + bad) / 2.0;
        for &(axis, start, end) in &axes {
            trial.pointer_mut(&path).unwrap()[axis] = json!(start + (end - start) * fraction);
        }
        if issues(&trial)?.is_subset(baseline) {
            good = fraction;
        } else {
            bad = fraction;
        }
    }
    if good == 0.0 {
        return Ok(false);
    }
    for (axis, start, end) in axes {
        trial.pointer_mut(&path).unwrap()[axis] = json!(start + (end - start) * good);
    }
    validate(&trial)?;
    ensure!(
        issues(&trial)?.is_subset(baseline),
        "自动纠错后仍有新增质量警告"
    );
    *after = trial;
    Ok(true)
}

pub(super) fn check(before: &V, after: &mut V) -> Result<&'static str> {
    let baseline = issues(before)?;
    let candidate = issues(after)?;
    let added = candidate.difference(&baseline).collect::<Vec<_>>();
    match added.as_slice() {
        [] => Ok("本地抽样通过，未发现新增出画或语速警告"),
        [Issue::OutsideCamera(object)] if repair_translation(before, after, object, &baseline)? => {
            Ok("已收窄静态道具位移并重新通过本地抽样")
        }
        [Issue::OutsideCamera(object)] => bail!("本地抽样发现新增出画对象 {object}，无法安全纠错"),
        [Issue::FastSpeech(block)] => bail!("本地抽样发现段落 {block} 语速过快，请复核时长"),
        _ => bail!("本地抽样发现多项新增出画或语速警告，请复核"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_image_and_explicit_current_task() {
        assert!(enabled("/visual-review\n调整道具", Some("png")));
        assert!(enabled("请在写入前进行视觉复核\n调整道具", Some("png")));
        assert!(enabled("请先视觉复核再写入，调整道具", Some("png")));
        assert!(!enabled("/visual-review\n调整道具", None));
        assert!(!enabled("请勿写入前视觉复核", Some("png")));
        assert!(!enabled("调整道具\n写入前视觉复核", Some("png")));
    }

    #[test]
    fn historical_layout_png_is_removed_before_the_next_request() {
        let result =
            json!({"kind":"layout","objects":[],"frame":{"mimeType":"image/png","data":"old"}});
        let mut history =
            [json!({"role":"tool","tool_call_id":"old-preview","content":result.to_string()})];
        remove_history_frames(&mut history);
        let result: V = serde_json::from_str(history[0]["content"].as_str().unwrap()).unwrap();
        assert_eq!(history[0]["tool_call_id"], "old-preview");
        assert_eq!(result, json!({"kind":"layout","objects":[]}));
    }

    #[test]
    fn repairs_only_proposed_translation_and_blocks_other_regressions() -> Result<()> {
        let mut original = blank("s", "scene");
        original["setup"]["objects"] = json!([
            {"id":"prop","type":"prop","x":3360,"y":1400,"width":100,"height":100},
            {"id":"already-outside","type":"prop","x":9999,"y":1400}
        ]);
        assert!(issues(&original)?.contains(&Issue::OutsideCamera("already-outside".into())));
        assert!(!issues(&original)?.contains(&Issue::OutsideCamera("prop".into())));
        let mut candidate = original.clone();
        candidate["title"] = json!("new title");
        candidate["setup"]["objects"][0]["x"] = json!(6000);
        assert!(issues(&candidate)?.contains(&Issue::OutsideCamera("prop".into())));
        let mut unsafe_edit = candidate.clone();
        unsafe_edit["setup"]["objects"][0]["width"] = json!(200);
        let staged = unsafe_edit.clone();
        assert!(check(&original, &mut unsafe_edit).is_err());
        assert_eq!(unsafe_edit, staged);
        assert!(check(&original, &mut candidate)?.contains("已收窄"));
        let x = candidate["setup"]["objects"][0]["x"].as_f64().unwrap();
        assert!(x > 3360. && x < 6000.);
        let mut expected = original.clone();
        expected["title"] = json!("new title");
        expected["setup"]["objects"][0]["x"] = json!(x);
        assert_eq!(candidate, expected);
        assert_eq!(issues(&candidate)?, issues(&original)?);
        let mut speech = original.clone();
        speech["script"] = json!([{"id":"line","type":"narration","text":"语速测试","actions":[],"ttsConfig":{"duration":100}}]);
        let error = check(&original, &mut speech).unwrap_err();
        assert!(error.to_string().contains("段落 line 语速过快"));
        Ok(())
    }
}
