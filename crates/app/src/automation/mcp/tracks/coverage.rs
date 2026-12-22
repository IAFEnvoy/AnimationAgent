use super::*;

fn fixture() -> V {
    let mut a = blank("a", "场景 A");
    a["setup"]["objects"] = json!([{"id":"local","type":"prop","refId":"prop",
        "animations":{"walk":{"name":"Local","tracks":[]}},"initialAnimations":[{"name":"walk"}]}]);
    a["script"] = json!([{"id":"line","type":"dialogue","actorId":"hero","text":"Hello","actions":[],"ttsConfig":{"duration":520}}]);
    let mut b = blank("b", "场景 B");
    b["setup"]["objects"] = json!([{"id":"external","type":"prop","refId":"prop"}]);
    let track = json!({"trackType":"transform","targetObjectId":"_self","duration":1000,"keyframes":[{"time":0,"x":0,"extension":true},{"time":1,"x":10}]});
    json!({
        "episodes":[{"id":"e1","scenes":[a]},{"id":"e2","scenes":[b]}],
        "assets":{"props":[{"id":"prop","animations":{"walk":{"id":"animation-id","name":"Shared","tracks":[track],"extension":"preserve"}}}],"backgrounds":[{"id":"prop"}]},
        "actors":[{"id":"hero","name":"Hero","voice":{"secret":"not returned"},"models":[{"id":"m1","name":"Summer","characterId":"c1"},{"id":"m2","name":"Winter","characterId":"c2"}]}],
        "compositeCharacters":[
            {"id":"c1","name":"summer","rootCompositeId":"root","objects":[{"id":"root","type":"composite","animations":{"walk":{"tracks":[{"trackType":"visibility","targetObjectId":"arm","keyframes":[{"time":0,"alpha":1}]}]}}},{"id":"arm","parentId":"root","type":"prop","refId":"prop"}]},
            {"id":"c2","name":"winter","rootCompositeId":"root","objects":[{"id":"root","type":"prop","refId":"prop"}]}
        ],
        "customPresetAnimations":[{"id":"preset","name":"Move","expectedTargets":[{"key":"a","recommendedName":"_self"},{"key":"b","recommendedName":"Arm"}],
            "targetTracks":[{"targetKey":"a","tracks":[{"trackType":"visibility","keyframes":[{"time":0,"alpha":1}]}],"extension":5},{"targetKey":"b","tracks":[]}]}]
    })
}

fn read(p: &V, name: &str, args: V) -> Result<V> {
    project_read(p, name, &args)?.context("not a project read")
}

fn write(p: &mut V, name: &str, args: &V) -> Result<V> {
    project_write(p, name, args)?.context("not a project write")
}

#[test]
fn project_dispatch_catalog_is_separate_and_scene_inspection_keeps_definition_origins() -> Result<()>
{
    let p = fixture();
    let before = p.clone();
    let tool_names = project_specs().map(|spec| spec["name"].as_str().unwrap().to_owned());
    assert_eq!(
        tool_names,
        [
            "inspect_animation",
            "apply_shared_track_edits",
            "inspect_character_model",
            "apply_character_model",
            "inspect_video_clips",
            "preview_video_clip",
            "apply_video_clip"
        ]
    );
    assert!(!is_project_write("inspect_animation"));
    assert!(is_project_write("apply_shared_track_edits"));
    assert!(is_project_write("apply_character_model"));
    assert!(!is_project_write("apply_track_edits"));
    assert!(project_read(&p, "delegate_scenes", &json!({}))?.is_none());
    let result = read(
        &p,
        "inspect_animation",
        json!({"target":{"scope":"scene","scene":"a","object":"local","animation":"walk"}}),
    )?;
    assert_eq!(result["definitions"]["walk"]["name"], "Local");
    assert_eq!(result["asset_definitions"]["walk"]["name"], "Shared");
    assert_eq!(
        result["asset_target"],
        json!({"scope":"asset","kind":"prop","asset":"prop"})
    );
    assert_eq!(
        result["scene_revision"],
        version(&p["episodes"][0]["scenes"][0])
    );
    assert_eq!(result["revision"], project_revision(&p));
    for target in [
        json!({"scope":"scene","scene":"a","object":"external"}),
        json!({"scope":"scene","scene":"a","object":"local","animation":"animation-id"}),
        json!({"scope":"asset","kind":"prop","asset":"prop","scene":"b"}),
        json!({"scope":"character_template","template":"c2","object":"arm"}),
    ] {
        assert!(read(&p, "inspect_animation", json!({"target":target})).is_err());
    }
    assert_eq!(p, before);
    Ok(())
}

#[test]
fn shared_asset_edits_are_atomic_preserve_extensions_and_never_rewrite_scenes() -> Result<()> {
    let mut p = fixture();
    let before = p.clone();
    let target = json!({"scope":"asset","kind":"prop","asset":"prop","animation":"walk"});
    let revision = read(&p, "inspect_animation", json!({"target":target}))?["revision"].clone();
    let mut args = json!({"target":target,"revision":revision,"edits":[
        {"op":"patch_key","index":0,"key":0,"values":{"x":22}},
        {"op":"insert_key","index":0,"time":0.5,"values":{"alpha":0.5}}
    ]});
    args["edits"][1]["time"] = json!(1);
    assert!(write(&mut p, "apply_shared_track_edits", &args).is_err());
    assert_eq!(p, before);
    args["edits"][1]["time"] = json!(0.5);
    let result = write(&mut p, "apply_shared_track_edits", &args)?;
    assert_eq!(result["definition"]["extension"], "preserve");
    assert_eq!(
        result["definition"]["tracks"][0]["keyframes"][0],
        json!({"time":0,"x":22,"extension":true})
    );
    assert_eq!(result["revision"], project_revision(&p));
    assert_ne!(result["revision"], args["revision"]);
    assert_eq!(p["episodes"], before["episodes"]);
    assert_eq!(p["assets"]["backgrounds"], before["assets"]["backgrounds"]);
    let committed = p.clone();
    assert!(write(&mut p, "apply_shared_track_edits", &args).is_err());
    assert_eq!(p, committed);
    Ok(())
}

#[test]
fn shared_edits_reject_unsafe_tracks_cross_scope_and_xfl() {
    for (patch, edits) in [
        (
            json!({"targetObjectId":"external"}),
            json!([{"op":"mute","index":0,"muted":true}]),
        ),
        (json!({"aaXfl":true}), json!([{"op":"duplicate","index":0}])),
        (
            json!({"trackType":"effect"}),
            json!([{"op":"remove","index":0}]),
        ),
        (
            json!({}),
            json!([{"op":"patch_key","index":0,"key":0,"values":{"targetObjectId":"external"}}]),
        ),
    ] {
        let mut p = fixture();
        for (field, value) in patch.as_object().unwrap() {
            p["assets"]["props"][0]["animations"]["walk"]["tracks"][0][field] = value.clone();
        }
        let before = p.clone();
        for target in [
            json!({"scope":"asset","kind":"prop","asset":"prop","animation":"walk"}),
            json!({"scope":"scene","scene":"a","object":"local","animation":"walk"}),
        ] {
            let args = json!({"target":target,"revision":project_revision(&p),"edits":edits});
            assert!(write(&mut p, "apply_shared_track_edits", &args).is_err());
            assert_eq!(p, before);
        }
    }
}

#[test]
fn preset_and_template_edits_have_distinct_storage_and_target_rules() -> Result<()> {
    let mut p = fixture();
    let before = p.clone();
    let args = json!({"target":{"scope":"preset","preset":"preset","target_key":"a"},"revision":project_revision(&p),"edits":[{"op":"insert","index":0,"kind":"transform","duration_ms":200}]});
    let info = write(&mut p, "apply_shared_track_edits", &args)?;
    assert!(info["tracks"][0].get("targetObjectId").is_none());
    assert_eq!(
        p["customPresetAnimations"][0]["targetTracks"][0]["extension"],
        5
    );
    assert_eq!(
        p["customPresetAnimations"][0]["targetTracks"][1],
        before["customPresetAnimations"][0]["targetTracks"][1]
    );
    let args = json!({"target":{"scope":"character_template","template":"c1","object":"root","animation":"walk"},"revision":info["revision"],"edits":[{"op":"patch_key","index":0,"key":0,"values":{"alpha":0.5}}]});
    let info = write(&mut p, "apply_shared_track_edits", &args)?;
    assert_eq!(info["definition"]["tracks"][0]["targetObjectId"], "arm");
    assert_eq!(
        info["definition"]["tracks"][0]["keyframes"][0]["alpha"],
        0.5
    );
    assert_eq!(p["episodes"], before["episodes"]);
    assert_eq!(
        p["compositeCharacters"][1],
        before["compositeCharacters"][1]
    );
    Ok(())
}

fn model_args(p: &V, op: &str, model: Option<&str>) -> Result<V> {
    let info = read(
        p,
        "inspect_character_model",
        json!({"scene":"a","actor":"hero"}),
    )?;
    assert!(!info.to_string().contains("not returned"));
    let mut args = json!({"scene":"a","actor":"hero","revision":info["revision"],"scene_revision":info["scene_revision"],"op":op});
    if let Some(model) = model {
        args["model"] = json!(model);
    }
    Ok(args)
}

#[test]
fn casting_reuses_the_actor_and_switches_only_its_visible_model() -> Result<()> {
    let mut p = fixture();
    let before = p.clone();
    let place = model_args(&p, "cast", Some("m1"))?;
    let first = write(&mut p, "apply_character_model", &place)?;
    let stable = &first["cast"]["object"];
    assert!(stable.is_string());
    assert_eq!(first["cast"]["model"], "m1");
    let scene = &p["episodes"][0]["scenes"][0];
    let layers = scene["setup"]["objects"].as_array().unwrap();
    let body = layers
        .iter()
        .find(|o| o["extraInfo"]["modelId"] == "m1" && o["parentId"] == *stable)
        .unwrap();
    let arm = layers.iter().find(|o| o["parentId"] == body["id"]).unwrap();
    assert_eq!(
        body["animations"]["walk"]["tracks"][0]["targetObjectId"],
        arm["id"]
    );
    assert_eq!(scene["script"][0]["instanceId"], *stable);
    assert_eq!(
        scene["script"][0]["ttsConfig"],
        before["episodes"][0]["scenes"][0]["script"][0]["ttsConfig"]
    );
    assert!(write(&mut p, "apply_character_model", &place).is_err());

    let switch = model_args(&p, "cast", Some("m2"))?;
    let second = write(&mut p, "apply_character_model", &switch)?;
    assert_eq!(second["cast"]["object"], *stable);
    assert_eq!(second["cast"]["model"], "m2");
    let hide = model_args(&p, "hide", None)?;
    let hidden = write(&mut p, "apply_character_model", &hide)?;
    assert_eq!(hidden["cast"]["object"], *stable);
    assert_eq!(hidden["cast"]["visible"], false);
    let reshow = model_args(&p, "cast", Some("m1"))?;
    let reshowed = write(&mut p, "apply_character_model", &reshow)?;
    assert_eq!(reshowed["cast"]["object"], *stable);
    assert_eq!(reshowed["cast"]["visible"], true);
    assert_eq!(reshowed["cast"]["model"], "m1");
    let layers = p["episodes"][0]["scenes"][0]["setup"]["objects"]
        .as_array()
        .unwrap();
    assert_eq!(layers.len(), 5);
    assert!(layers.iter().any(|o| o["parentId"] == *stable
        && o["extraInfo"]["modelId"] == "m2"
        && o["visible"] == false));
    assert_eq!(p["episodes"][1], before["episodes"][1]);
    assert_eq!(p["actors"], before["actors"]);
    assert_eq!(p["compositeCharacters"], before["compositeCharacters"]);
    Ok(())
}

#[test]
fn model_write_checks_both_revisions_scope_and_template_boundaries() -> Result<()> {
    let mut p = fixture();
    let args = model_args(&p, "cast", Some("m1"))?;
    let before = p.clone();
    for (key, value) in [
        ("scene", "b"),
        ("model", "c2"),
        ("actor", "other"),
        ("scene_revision", "old"),
        ("revision", "old"),
        ("op", "hide"),
    ] {
        let mut invalid = args.clone();
        invalid[key] = json!(value);
        assert!(
            write(&mut p, "apply_character_model", &invalid).is_err(),
            "{key}"
        );
        assert_eq!(p, before);
    }
    p["compositeCharacters"][0]["objects"][0]["animations"]["walk"]["tracks"][0]["targetObjectId"] =
        json!("external");
    let inspected = read(&p, "inspect_character_model", json!({"template":"c1"}))?;
    assert_eq!(inspected["valid"], false);
    let invalid_template = p.clone();
    assert!(write(&mut p, "apply_character_model", &args).is_err());
    let updated = model_args(&p, "cast", Some("m1"))?;
    assert!(write(&mut p, "apply_character_model", &updated).is_err());
    assert_eq!(p, invalid_template);
    Ok(())
}

#[test]
fn revision_is_stable_after_syncing_mirrored_scenes() -> Result<()> {
    let mut p = fixture();
    p["screenplays"] = json!({"e1":{"scenes":[]}});
    let args = model_args(&p, "cast", Some("m1"))?;
    let result = write(&mut p, "apply_character_model", &args)?;
    sync_legacy(&mut p)?;
    assert_eq!(result["revision"], project_revision(&p));
    assert_eq!(p["screenplays"]["e1"]["scenes"], p["episodes"][0]["scenes"]);
    Ok(())
}

#[test]
fn built_in_presets_are_inspectable_but_never_editable() -> Result<()> {
    let mut p = fixture();
    let result = read(
        &p,
        "inspect_animation",
        json!({"target":{"scope":"system_preset","preset":"preset_walk_cycle"}}),
    )?;
    assert_eq!(result["definition"]["origin"], "system");
    let before = p.clone();
    let args = json!({"target":{"scope":"system_preset","preset":"preset_walk_cycle"},"revision":result["revision"],"edits":[{"op":"mute","index":0,"muted":true}]});
    assert!(write(&mut p, "apply_shared_track_edits", &args).is_err());
    assert_eq!(p, before);
    Ok(())
}

#[test]
fn legacy_variant_wrap_preserves_actor_instance_and_edited_children() -> Result<()> {
    let mut p = fixture();
    p["actors"][0] = json!({"id":"hero","characterId":"c1"});
    p["episodes"][0]["scenes"][0]["setup"]["objects"] = json!([
        {"id":"legacy","type":"composite","x":123,"extraInfo":{"kind":"actor","actorId":"hero"},"childIds":["existing"]},
        {"id":"existing","type":"prop","parentId":"legacy","x":55}
    ]);
    p["episodes"][0]["scenes"][0]["script"][0]["instanceId"] = json!("legacy");
    p["episodes"][0]["scenes"][0]["script"][0]["actions"] =
        json!([{"id":"move","type":"move","target":"legacy","slotIndex":0}]);
    let before = p.clone();
    let args = model_args(&p, "cast", Some("c1"))?;
    let result = write(&mut p, "apply_character_model", &args)?;
    assert_eq!(result["cast"]["object"], "legacy");
    assert_eq!(result["cast"]["legacy"], false);
    let scene = &p["episodes"][0]["scenes"][0];
    assert_eq!(
        scene["script"],
        before["episodes"][0]["scenes"][0]["script"]
    );
    let layers = scene["setup"]["objects"].as_array().unwrap();
    assert_eq!(layers.len(), 3);
    let model = layers
        .iter()
        .find(|o| o["extraInfo"]["kind"] == "cast_model")
        .unwrap();
    let preserved = layers.iter().find(|o| o["id"] == "existing").unwrap();
    assert_eq!(preserved["x"], 55);
    assert_eq!(preserved["parentId"], model["id"]);
    Ok(())
}

#[test]
fn video_commands_are_revision_bound_and_preview_is_detached() -> Result<()> {
    let mut p = fixture();
    p["assets"]["props"] = json!([{"id":"prop","type":"video","durationMs":5000,"name":"Movie"}]);
    p["assets"]["backgrounds"] = json!([]);
    let before = p.clone();
    let info = read(&p, "inspect_video_clips", json!({"scene":"a"}))?;
    assert_eq!(info["objects"][0]["object"], "local");
    let mut args = json!({"scene":"a","revision":info["revision"],"scene_revision":info["scene_revision"],"op":"edit","object":"local","videoClip":{"sourceInMs":1000,"playbackRate":2,"crop":{"left":0.25}}});
    let preview = read(&p, "preview_video_clip", args.clone())?;
    assert_eq!(preview["durationMs"].as_f64(), Some(2000.));
    assert_eq!(p, before);
    assert!(is_project_write("apply_video_clip"));
    assert!(!is_project_write("preview_video_clip"));
    for invalid in [
        json!({"volume":3}),
        json!({"crop":{"left":0.6,"right":0.5}}),
        json!({"sourceOutMs":6000}),
        json!({"audioEnabled":"yes"}),
        json!({"unknown":{}}),
    ] {
        let mut bad = args.clone();
        bad["videoClip"] = invalid;
        assert!(write(&mut p, "apply_video_clip", &bad).is_err());
        assert_eq!(p, before);
    }
    let applied = write(&mut p, "apply_video_clip", &args)?;
    assert_eq!(preview["videoClip"], applied["videoClip"]);
    assert!(write(&mut p, "apply_video_clip", &args).is_err());
    args.as_object_mut().unwrap().remove("object");
    args["asset"] = json!("prop");
    args["op"] = json!("insert_scene");
    args["revision"] = applied["revision"].clone();
    args["scene_revision"] = applied["scene_revision"].clone();
    let edited = p.clone();
    read(&p, "preview_video_clip", args.clone())?;
    assert_eq!(p, edited);
    let inserted = write(&mut p, "apply_video_clip", &args)?;
    assert_eq!(p["episodes"][0]["scenes"][1]["id"], inserted["scene"]);
    assert_eq!(
        p["episodes"][0]["scenes"][0],
        edited["episodes"][0]["scenes"][0]
    );
    assert_eq!(p["episodes"][1], before["episodes"][1]);
    Ok(())
}
