use super::*;
use crate::{document::Document, timeline::VideoClip};

pub(super) fn inspect_spec() -> V {
    tool(
        "inspect_video_clips",
        "List video assets and video objects in a scene, with effective clips and both revisions.",
        json!({"scene":string_schema()}),
        &["scene"],
    )
}

pub(super) fn spec(preview: bool) -> V {
    let ms = json!({"type":"number","minimum":0});
    let edge = json!({"type":"number","minimum":0,"maximum":0.99});
    let verb = if preview {
        "Dry run without committing"
    } else {
        "Commit"
    };
    tool(
        if preview {
            "preview_video_clip"
        } else {
            "apply_video_clip"
        },
        &format!(
            "{verb}: edit an existing video object (object ID), or insert_scene after scene (asset ID, startMs=0). Use revisions from inspect_video_clips. videoClip is a partial patch; use {{}} for insertion defaults."
        ),
        json!({"scene":string_schema(),"revision":string_schema(),"scene_revision":string_schema(),
            "op":{"type":"string","enum":["edit","insert_scene"]},"object":string_schema(),"asset":string_schema(),
            "videoClip":{"type":"object","additionalProperties":false,"properties":{
                "sourceInMs":ms,"sourceOutMs":ms,"startMs":ms,"fadeInMs":ms,"fadeOutMs":ms,
                "reverse":{"type":"boolean"},
                "playbackRate":{"type":"number","minimum":0.25,"maximum":4},
                "audioEnabled":{"type":"boolean"},"volume":{"type":"number","minimum":0,"maximum":2},
                "endMode":{"type":"string","enum":["hide","hold","loop"]},
                "crop":{"type":"object","minProperties":1,"additionalProperties":false,"properties":{"left":edge,"top":edge,"right":edge,"bottom":edge}}
            }} }),
        &["scene", "revision", "scene_revision", "op", "videoClip"],
    )
}

fn assets(p: &V) -> impl Iterator<Item = &V> {
    ["props", "backgrounds"]
        .into_iter()
        .flat_map(move |k| p["assets"][k].as_array().into_iter().flatten())
}

fn encoded(c: &VideoClip) -> V {
    let mut o = json!({});
    c.write(&mut o);
    o["videoClip"].take()
}

pub(super) fn inspect(p: &V, args: &V) -> Result<V> {
    let (e, s) = scene_position(p, args["scene"].as_str().context("需要场景 ID")?)?;
    let scene = &p["episodes"][e]["scenes"][s];
    let videos: Vec<_> = assets(p)
        .filter(|a| a["type"] == "video")
        .map(|a| json!({"id":a["id"],"name":a["name"],"durationMs":a["durationMs"]}))
        .collect();
    let objects:Vec<_>=scene["setup"]["objects"].as_array().into_iter().flatten().filter_map(|o|{
        let a=crate::render::material(p,o);
        (a["type"]=="video").then(||json!({"object":o["id"],"asset":a["id"],"durationMs":a["durationMs"],"videoClip":encoded(&VideoClip::read(o,a))}))
    }).collect();
    Ok(
        json!({"scene":scene["id"],"revision":project_revision(p),"scene_revision":version(scene),"assets":videos,"objects":objects}),
    )
}

// Compare after the engine's normalization so invalid windows and crop combinations
// cannot silently turn into a different edit. Preserve unspecified crop edges.
pub(crate) fn patch(o: &V, a: &V, raw: &V) -> Result<VideoClip> {
    ensure!(a["type"] == "video", "目标不是视频");
    let mut merged = encoded(&VideoClip::read(o, a));
    for (key, value) in raw.as_object().context("需要 videoClip 对象")? {
        if key == "crop" {
            let edges = value.as_object().context("crop 必须是对象")?;
            ensure!(!edges.is_empty(), "裁剪参数为空");
            for (edge, v) in edges {
                merged["crop"][edge] = v.clone();
            }
        } else {
            merged[key] = value.clone();
        }
    }
    let clip = VideoClip::read(&json!({"videoClip":merged}), a);
    let actual = encoded(&clip);
    fn matches_input(input: &V, actual: &V) -> bool {
        match input {
            V::Object(map) => {
                actual.is_object() && map.iter().all(|(k, v)| matches_input(v, &actual[k]))
            }
            V::Number(n) => actual
                .as_f64()
                .is_some_and(|v| n.as_f64().map(|x| x as f32) == Some(v as f32)),
            _ => !input.is_null() && input == actual,
        }
    }
    ensure!(
        matches_input(&merged, &actual),
        "剪辑参数无效，请检查字段、源区间、倍速、淡入淡出及裁剪范围"
    );
    Ok(clip)
}

pub(super) fn run(p: &mut V, args: &V, preview: bool) -> Result<V> {
    check_project_revision(p, args["revision"].as_str().context("需要工程版本")?)?;
    let (e, s) = scene_position(p, args["scene"].as_str().context("需要场景 ID")?)?;
    let scene = &p["episodes"][e]["scenes"][s];
    ensure!(args["scene_revision"] == version(scene), "场景版本不匹配");
    let before = (preview && args["op"] == "edit").then(|| scene.clone());
    let raw = &args["videoClip"];
    let (clip, index, object) = match args["op"].as_str() {
        Some("edit") => {
            ensure!(
                args.get("asset").is_none() && raw.as_object().is_some_and(|m| !m.is_empty()),
                "编辑只接受对象 ID 和非空剪辑参数"
            );
            let objects = &scene["setup"]["objects"];
            let i = unique_index(
                objects,
                "id",
                args["object"].as_str().context("需要对象 ID")?,
            )?;
            let o = &objects[i];
            let c = patch(o, crate::render::material(p, o), raw)?;
            c.write(&mut p["episodes"][e]["scenes"][s]["setup"]["objects"][i]);
            (c, s, args["object"].clone())
        }
        Some("insert_scene") => {
            ensure!(args.get("object").is_none(), "插播不接受对象 ID");
            let key = nonempty(args["asset"].as_str().context("需要素材 ID")?)?;
            let mut found = assets(p).filter(|a| a["id"] == key);
            let a = found.next().context("找不到素材")?;
            ensure!(found.next().is_none(), "素材 ID 重复");
            drop(found);
            let c = patch(&V::Null, a, raw)?;
            ensure!(c.start_ms == 0., "插播从新场景的 0 毫秒开始");
            let mut d = Document::default();
            d.p = p.clone();
            d.select(e, s);
            crate::desktop::assets::insert_video_scene(&mut d, a, &c)?;
            *p = d.p;
            (c, s + 1, json!(d.object))
        }
        _ => bail!("未知视频操作"),
    };
    let target = &p["episodes"][e]["scenes"][index];
    let mut result = json!({"preview":preview,"op":args["op"],"scene":target["id"],"object":object,"durationMs":clip.duration_ms(),"videoClip":encoded(&clip)});
    if let Some(old) = before {
        let review = quality::preview(&old, target)?;
        for key in ["changes", "truncated", "quality"] {
            result[key] = review[key].clone();
        }
    } else if preview {
        result["after_scene"] = args["scene"].clone();
        result["changes"] = json!([format!("+ /episodes/{e}/scenes/{index}")]);
        result["truncated"] = json!(false);
        result["quality"] = quality::check(
            target,
            &json!({"scene":target["id"],"revision":version(target)}),
        )?;
    } else {
        result["revision"] = json!(project_revision(p));
        result["scene_revision"] = json!(version(target));
    }
    Ok(result)
}

// Internal Agent has no access to the project library. Reuse the editor patch
// schema and normalization, but never synthesize an asset duration beyond the
// source window already visible to the Agent.
pub(crate) fn batch_spec(preview: bool) -> V {
    let clip = spec(preview)["inputSchema"]["properties"]["videoClip"].clone();
    tool(
        if preview {
            "preview_video_edits"
        } else {
            "apply_video_edits"
        },
        if preview {
            "Dry run apply_video_edits; returns diff and quality without writing."
        } else {
            "Atomically arrange 1-32 distinct existing scene video objects. Use scene revision and partial videoClip patches (ms); requires inline video durationMs or existing videoClip.sourceOutMs. Cannot extend past known source duration."
        },
        json!({"scene":string_schema(),"revision":string_schema(),"edits":{"type":"array","minItems":1,"maxItems":32,"items":{"type":"object","additionalProperties":false,"required":["object","videoClip"],"properties":{"object":string_schema(),"videoClip":clip}}}}),
        &["scene", "revision", "edits"],
    )
}

pub(crate) fn arrange(s: &V, args: &V) -> Result<V> {
    check_revision(s, args)?;
    ensure!(
        args.as_object().is_some_and(|m| m.len() == 3),
        "仅接受场景、版本与剪辑列表"
    );
    let edits = args["edits"].as_array().context("需要剪辑列表")?;
    ensure!((1..=32).contains(&edits.len()), "每次编排 1–32 个视频对象");
    let mut after = s.clone();
    let mut seen = std::collections::HashSet::new();
    for edit in edits {
        let raw = &edit["videoClip"];
        ensure!(
            edit.as_object().is_some_and(|m| m.len() == 2)
                && raw.as_object().is_some_and(|m| !m.is_empty()),
            "每项仅接受对象 ID 和非空剪辑参数"
        );
        let i = unique_index(
            &s["setup"]["objects"],
            "id",
            edit["object"].as_str().context("需要对象 ID")?,
        )?;
        ensure!(seen.insert(i), "请合并同一对象的剪辑");
        let o = &s["setup"]["objects"][i];
        let material = crate::render::material(&V::Null, o);
        let fallback;
        let asset = if material["type"] == "video"
            && material["durationMs"].as_f64().is_some_and(|v| v >= 1.)
        {
            material
        } else {
            let limit = o["videoClip"]["sourceOutMs"]
                .as_f64()
                .filter(|v| *v >= 1.)
                .context("当前场景未提供视频源区间，请用工程编辑器检查素材")?;
            fallback = json!({"type":"video","durationMs":limit});
            &fallback
        };
        patch(o, asset, raw)?.write(&mut after["setup"]["objects"][i]);
    }
    Ok(after)
}
