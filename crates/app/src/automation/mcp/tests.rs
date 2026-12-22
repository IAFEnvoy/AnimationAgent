use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

fn example() -> V {
    let mut scene = blank("scene-a", "Track fixture");
    scene["setup"]["camera"] = json!({"x":0,"y":0,"width":400,"height":200,"zoom":1});
    scene["setup"]["objects"] = json!([
        {"id":"actor","type":"prop","x":0,"width":30,"height":20,
            "initialAnimations":[{"name":"Walk","loop":false}],
            "animations":{"walk":{"name":"Walk","fillMode":"forwards","tracks":[
                {"trackType":"transform","duration":1000,"keyframes":[{"time":0,"x":0,"extra":"keep"},{"time":1,"x":100}]},
                {"trackType":"visibility","duration":1000,"keyframes":[{"time":0,"alpha":1}]}
            ]}}},
        {"id":"hidden","type":"group","visible":false},
        {"id":"child","type":"prop","parentId":"hidden"}
    ]);
    scene["script"] = json!([{"id":"action","type":"action","duration":1000,"actions":[]}]);
    scene
}

fn edit_args(scene: &V, edits: V) -> V {
    json!({"scene":scene["id"],"revision":version(scene),"object":"actor","animation":"walk","edits":edits})
}

fn read(s: &V, name: &str, args: &V) -> Result<V> {
    match scoped(s, name, args)? {
        Outcome::Read(r) => Ok(r),
        Outcome::Write(_) => bail!("expected read outcome"),
    }
}

fn decode_png(frame: &V) -> Result<image::RgbaImage> {
    assert_eq!(frame["mimeType"], "image/png");
    assert_eq!(frame["encoding"], "base64");
    let bytes = STANDARD.decode(frame["data"].as_str().context("missing PNG")?)?;
    let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)?.into_rgba8();
    assert_eq!(frame["width"], img.width());
    assert_eq!(frame["height"], img.height());
    Ok(img)
}

#[test]
fn editor_extensions_are_excluded_from_agent_and_image_payloads_are_not_duplicated() {
    let internal = agent_tools();
    for spec in tools(false) {
        let name = spec["name"].as_str().unwrap();
        if is_render(name) || tracks::is_project_write(name) || name.starts_with("inspect_") {
            assert!(!internal.iter().any(|t| t["name"] == name));
            assert!(scoped(&example(), name, &json!({})).is_err());
        }
    }
    let result = tool_result(
        "render_scene_frame",
        Ok(json!({"frame_image":{"data":"only-once","width":10}})),
    );
    assert_eq!(result["content"][1]["type"], "image");
    assert_eq!(result["content"][1]["data"], "only-once");
    assert!(
        !result["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("only-once")
    );
    let args = json!({"scene":"scene-a"});
    assert_eq!(
        read(&example(), "validate_scene", &args).unwrap()["project_checks"],
        false
    );
}
#[test]
fn editor_catalog_keeps_other_endpoints_separate() {
    let editor = tools(false);
    let agent = tools(true);
    let source = source::tools();
    assert_eq!(agent.len(), 1);
    assert_eq!(agent[0]["name"], "delegate_scenes");
    for name in ["preview_scene", "apply_track_edits"] {
        assert!(editor.iter().any(|t| t["name"] == name));
        assert!(validate_args(&agent, name, &json!({})).is_err());
        assert!(validate_args(&source, name, &json!({})).is_err());
    }
    assert!(validate_args(&editor, "read_source", &json!({})).is_err());
    assert!(validate_args(&source, "read_source", &json!({"path":"elsewhere"})).is_err());
    assert!(validate_args(&editor, "preview_scene", &json!({"scene":"scene-a"})).is_err());
    assert!(scoped(&example(), "delegate_scenes", &json!({})).is_err());
}

#[test]
fn atomic_motion_track_and_key_edits() -> Result<()> {
    let s = example();
    let args = edit_args(
        &s,
        json!([
            {"op":"insert_key","index":0,"time":0.5,"values":{"x":65}},
            {"op":"move_key","index":0,"key":1,"time":0.25},
            {"op":"patch_key","index":0,"key":0,"values":{"x":10,"flipX":true}},
            {"op":"remove_key","index":0,"key":2},
            {"op":"retime","index":0,"duration_ms":750},
            {"op":"duplicate","index":0},
            {"op":"mute","index":1,"muted":true},
            {"op":"move","index":1,"to":2},
            {"op":"remove","index":1},
            {"op":"insert","index":1,"kind":"visibility","duration_ms":500}
        ]),
    );
    assert!(validate_args(&tools(false), "apply_track_edits", &args).is_ok());
    let Outcome::Write(after) = scoped(&s, "apply_track_edits", &args)? else {
        bail!("expected write")
    };
    let tracks = |s: &V| s["setup"]["objects"][0]["animations"]["walk"]["tracks"].clone();
    let changed = tracks(&after);
    assert_eq!(changed[0]["duration"], 750);
    assert_eq!(
        changed[0]["keyframes"],
        json!([{"time":0,"x":10,"flipX":true,"extra":"keep"},{"time":0.25,"x":65}])
    );
    assert_eq!(changed[1]["trackType"], "visibility");
    assert_eq!(changed[2]["aaMuted"], true);
    assert_eq!(after["script"], s["script"]);
    assert_eq!(after["setup"]["objects"][1], s["setup"]["objects"][1]);
    assert_ne!(version(&s), version(&after));
    assert!(scoped(&after, "apply_track_edits", &args).is_err());
    assert_ne!(tracks(&s), changed);
    Ok(())
}

#[test]
fn rejects_wrong_scope_unsafe_fields_and_invalid_batches() {
    let s = example();
    let unchanged = s.clone();
    for second in [
        json!({"op":"move_key","index":0,"key":0,"time":1}),
        json!({"op":"remove_key","index":1,"key":0}),
        json!({"op":"patch_key","index":1,"key":0,"values":{"x":42}}),
        json!({"op":"patch_key","index":0,"key":0,"values":{"file":"elsewhere"}}),
        json!({"op":"insert","index":0,"kind":"effect","duration_ms":100}),
        json!({"op":"retime","index":0,"duration_ms":0}),
        json!({"op":"remove","index":0,"scene":"other"}),
        json!({"op":"remove","index":42}),
    ] {
        let args = edit_args(&s, json!([{"op":"mute","index":0,"muted":true},second]));
        assert!(scoped(&s, "apply_track_edits", &args).is_err(), "{second}");
        assert_eq!(s, unchanged);
    }
    let good = edit_args(&s, json!([{"op":"mute","index":0,"muted":true}]));
    for field in ["scene", "object", "animation", "revision"] {
        let mut args = good.clone();
        args[field] = json!("other");
        assert!(scoped(&s, "apply_track_edits", &args).is_err());
    }
}

#[test]
fn layout_feedback_samples_animation_without_mutating_scene() -> Result<()> {
    let s = example();
    let mut args = json!({"scene":"scene-a","revision":version(&s),"mode":"setup","time_ms":0});
    let setup = read(&s, "preview_scene", &args)?;
    assert!(setup.get("frame").is_none());
    assert_eq!(setup["objects"].as_array().unwrap().len(), 1);
    assert_eq!(setup["objects"][0]["center"], json!([0.5, 0.5]));
    args["mode"] = json!("performance");
    args["time_ms"] = json!(500);
    args["include_frame"] = json!(true);
    let performance = read(&s, "preview_scene", &args)?;
    assert_eq!(performance["revision"], version(&s));
    assert_eq!(performance["objects"][0]["center"], json!([0.625, 0.5]));
    let png = decode_png(&performance["frame"])?;
    assert_eq!(png.dimensions(), (480, 240));
    assert!(png.pixels().any(|p| p.0 != [24, 30, 40, 255]));
    assert_eq!(s, example());
    args["time_ms"] = json!(1001);
    assert!(scoped(&s, "preview_scene", &args).is_err());
    args["time_ms"] = json!(0);
    args["revision"] = json!("stale");
    assert!(scoped(&s, "preview_scene", &args).is_err());
    Ok(())
}

#[test]
fn source_feedback_is_opt_in_and_checks_document_frame_and_revision() -> Result<()> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/animate-vector");
    let mut src = source::Session::open(&path)?;
    let state = src.call("read_source", &json!({"include_timeline":true}))?;
    assert!(state.get("frame_image").is_none());
    assert!(
        state["layers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["keyframes"][0]["start"] == 0)
    );
    let mut args = json!({"document":state["document"],"revision":state["revision"],"frame":state["frame"],"include_frame":true});
    let image0 = src.call("read_source", &args)?;
    let png0 = decode_png(&image0["frame_image"])?;
    assert_eq!(png0.dimensions(), (320, 180));
    let seek = json!({"document":state["document"],"revision":state["revision"],"frame":state["frame"],"seek":36});
    let next = src.call("navigate_source", &seek)?;
    assert!(src.call("read_source", &args).is_err());
    args["frame"] = next["frame"].clone();
    let png1 = decode_png(&src.call("read_source", &args)?["frame_image"])?;
    assert_ne!(png0, png1);
    for (field, value) in [("document", json!("other")), ("revision", json!(999))] {
        let mut bad = args.clone();
        bad[field] = value;
        assert!(src.call("read_source", &bad).is_err());
    }
    assert_eq!(src.call("read_source", &json!({}))?, next);
    Ok(())
}

#[test]
fn file_editor_commits_only_the_selected_scene_and_preview_is_read_only() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("fixture.aaproj");
    create(&path)?;
    let project = load(&path)?;
    let existing = scene(&project, "scene_1")?;
    let neighbor = scene(&project, "scene_2")?;
    let mut example = example();
    example["id"] = existing["id"].clone();
    commit(&path, &[(existing.clone(), example.clone())])?;
    let args = edit_args(&example, json!([{"op":"mute","index":0,"muted":true}]));
    let edited = invoke(&path, false, "apply_track_edits", &args)?;
    assert_ne!(edited["revision"], args["revision"]);
    let bytes = std::fs::read(&path)?;
    assert!(invoke(&path, false, "apply_track_edits", &args).is_err());
    let args =
        json!({"scene":"scene_1","revision":edited["revision"],"mode":"performance","time_ms":500});
    let preview = invoke(&path, false, "preview_scene", &args)?;
    assert_eq!(preview["objects"][0]["center"], json!([0.5, 0.5]));
    assert_eq!(std::fs::read(&path)?, bytes);
    let stored = load(&path)?;
    assert_eq!(scene(&stored, "scene_1")?, &edited["scene"]);
    assert_eq!(scene(&stored, "scene_2")?, neighbor);
    Ok(())
}

#[test]
fn animation_quality_and_dry_runs_are_revision_bound() -> Result<()> {
    let mut s = example();
    s["setup"]["objects"][0]["y"] = json!(9999);
    s["script"][0] = json!({"id":"b","type":"narration","text":"短时长语速测试","actions":[],"ttsConfig":{"duration":100}});
    let mut args = json!({"scene":s["id"],"revision":version(&s)});
    let report = read(&s, "check_animation_quality", &args)?;
    assert_eq!(report["warnings"], 2);
    args["commands"] = json!([{"op":"title","text":"新标题"}]);
    let preview = read(&s, "preview_commands", &args)?;
    assert!(preview["changes"][0].as_str().unwrap().contains("新标题"));
    assert_eq!(s["title"], "Track fixture");
    let tracks = edit_args(&s, json!([{"op":"mute","index":0,"muted":true}]));
    assert!(
        !read(&s, "preview_track_edits", &tracks)?["changes"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    args["revision"] = json!("stale");
    assert!(scoped(&s, "preview_commands", &args).is_err());
    assert!(scoped(&s, "check_animation_quality", &args).is_err());
    Ok(())
}

#[test]
fn final_cut_combines_local_validation_and_sampled_clip_warnings() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut s = example();
    let o = &mut s["setup"]["objects"][0];
    o["refId"] = json!("movie");
    o["videoClip"] =
        json!({"sourceOutMs":2000,"audioEnabled":true,"volume":0,"fadeInMs":1200,"fadeOutMs":900});
    let p = json!({"episodes":[{"id":"ep","scenes":[s]}],"assets":{"props":[{"id":"movie","type":"video","durationMs":2500,"url":"lost.mp4"}]}});
    let args = json!({"scene":s["id"],"revision":version(&s)});
    let saved = p.clone();
    let report = project_read(&p, root.path(), "check_final_cut", &args)?.unwrap();
    assert_eq!(report["project_checks"], true);
    assert_eq!(report["ok"], false);
    assert_eq!(report["layout_samples"], 9);
    assert_eq!(report["videos"], 1);
    for code in [
        "missing_asset",
        "video_outlasts_script",
        "video_fade_overlap",
        "video_silent",
    ] {
        assert!(
            report["issues"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["code"] == code),
            "{code}: {report}"
        );
    }
    let local = read(&s, "check_final_cut", &args)?;
    assert_eq!(local["project_checks"], false);
    assert!(!local.to_string().contains("lost.mp4"));
    assert!(
        project_read(
            &p,
            root.path(),
            "check_final_cut",
            &json!({"scene":s["id"],"revision":"old"})
        )
        .is_err()
    );
    assert_eq!(saved, p);
    Ok(())
}

#[test]
fn skill_examples_match_catalog_and_video_batch_is_atomic() -> Result<()> {
    let skill = include_str!("../../../../../skills/animationagent-mcp/SKILL.md");
    let examples = skill
        .split("```json")
        .skip(1)
        .map(|block| serde_json::from_str::<V>(block.split("```").next().unwrap()))
        .collect::<serde_json::Result<Vec<_>>>()?;
    let mut s = example();
    s["id"] = json!("s1");
    s["script"][0]["duration"] = json!(3000);
    s["setup"]["objects"] = json!([{"id":"intro","type":"video","durationMs":3000},{"id":"main","type":"prop","refId":"v","videoClip":{"sourceOutMs":2200}}]);
    let old = s.clone();
    let args = examples
        .iter()
        .find(|e| e.get("edits").is_some())
        .context("缺少编排示例")?;
    let mut args = args.clone();
    args["revision"] = json!(version(&s));
    let check = examples
        .iter()
        .find(|e| e["scene"] == "s1" && e.get("edits").is_none())
        .context("缺少检查示例")?;
    assert!(validate_args(&tools(false), "check_final_cut", check).is_ok());
    for name in ["preview_video_edits", "apply_video_edits"] {
        assert!(validate_args(&agent_tools(), name, &args).is_ok());
        assert!(validate_args(&tools(false), name, &args).is_err());
    }
    let preview = read(&s, "preview_video_edits", &args)?;
    assert!(!preview["changes"].as_array().unwrap().is_empty());
    let Outcome::Write(after) = scoped(&s, "apply_video_edits", &args)? else {
        bail!("expected scene edit")
    };
    let clips = &after["setup"]["objects"];
    assert_eq!(clips[0]["videoClip"]["playbackRate"].as_f64(), Some(2.));
    assert_eq!(clips[1]["videoClip"]["startMs"].as_f64(), Some(1000.));
    assert!(scoped(&after, "apply_video_edits", &args).is_err());
    for invalid in [
        json!({"object":"intro","videoClip":{"startMs":0}}),
        json!({"object":"missing","videoClip":{"volume":1}}),
        json!({"object":"main","videoClip":{"sourceOutMs":3000}}),
        json!({"object":"main","videoClip":{"volume":3}}),
    ] {
        args["edits"][1] = invalid;
        assert!(scoped(&s, "apply_video_edits", &args).is_err());
    }
    assert_eq!(s, old);
    Ok(())
}
