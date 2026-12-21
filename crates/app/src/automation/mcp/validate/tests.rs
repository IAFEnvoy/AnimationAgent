use super::*;

fn sample() -> V {
    json!({"id":"s","title":"场景","type":"scene_container","setup":{
        "camera":{"x":0,"y":0,"width":100,"height":100,"zoom":1},"objects":[
            {"id":"parent","type":"composite","x":40},
            {"id":"a","type":"prop","x":12,"parentId":"parent","refId":"a","width":8,"height":8},
            {"id":"sound","type":"audio","refId":"sound"},
            {"id":"title","type":"text","width":10,"height":10}
        ],"renderChain":["parent","a","sound","title"]
    },"script":[{"id":"line","type":"dialogue","instanceId":"a","expression":"e","ttsConfig":{"audioPath":"voice.wav"},"actions":[]}]})
}

#[test]
fn media_resolves_only_for_this_scene_and_detects_frame_and_audio() -> Result<()> {
    let root = tempfile::tempdir()?;
    std::fs::write(root.path().join("present.png"), b"media not decoded")?;
    let s = sample();
    let p = json!({"assets":{
        "props":[{"id":"a","url":"present.png","frames":[{"url":"lost.png"}]},{"id":"unrelated","url":"unrelated.png"}],
        "sounds":[{"id":"sound","url":"present.png"}],"musics":[{"id":"music","url":"score.wav"}]
    },"expressions":{"e":{"defaultFrame":{"url":"face.png"}}},"episodes":[{"id":"ep","scenes":[s,{"id":"other"}],"bgmTracks":[
        {"assetId":"music","start":{"sceneId":"s","blockId":"line"},"end":{"sceneId":"s"}},
        {"assetId":"unused","start":{"sceneId":"other"},"end":{"sceneId":"other"}}
    ]}]});
    let saved = p.clone();
    let out = scene(&s, &json!({"scene":"s"}), Some((&p, root.path())))?;
    assert_eq!(out["project_checks"], true);
    assert_eq!(out["ok"], false);
    assert_eq!(out["errors"], 4);
    assert_eq!(out["warnings"], 1);
    let missing: BTreeSet<_> = arr(&out, "issues")
        .iter()
        .filter(|i| i["code"] == "missing_asset")
        .map(|i| st(i, "reference"))
        .collect();
    assert_eq!(
        missing,
        BTreeSet::from(["lost.png", "voice.wav", "face.png", "score.wav"])
    );
    assert_eq!(p, saved);
    Ok(())
}

#[test]
fn scoped_validation_checks_bounds_references_and_never_reads_files() -> Result<()> {
    let mut s = sample();
    s["setup"]["objects"][0]["parentId"] = json!("a");
    s["setup"]["objects"][3]["parentId"] = json!("absent");
    s["setup"]["objects"][3]["animations"]["move/~"]["tracks"] =
        json!([{"trackType":"transform","targetObjectId":"_self","keyframes":[{"time":1.25}]}]);
    s["script"][0] = json!({"id":"a","type":"action","duration":250,"actions":[{"id":"x","type":"set_transform","target":"absent","slotIndex":4}]});
    let args = json!({"scene":"s","revision":version(&s)});
    let out = scene(&s, &args, None)?;
    assert_eq!(out["project_checks"], false);
    let issues = arr(&out, "issues");
    assert_eq!(
        issues
            .iter()
            .filter(|i| i["code"] == "reference_cycle")
            .count(),
        1
    );
    assert!(
        issues.iter().any(
            |i| i["location"] == "/script/0/actions/0/slotIndex" && i["code"] == "out_of_range"
        )
    );
    assert!(
        issues
            .iter()
            .any(|i| i["location"]
                == "/setup/objects/3/animations/move~1~0/tracks/0/keyframes/0/time")
    );
    assert!(
        issues
            .iter()
            .any(|i| i["location"] == "/script/0/actions/0/target"
                && i["code"] == "broken_reference")
    );
    assert!(
        !issues
            .iter()
            .any(|i| i["location"] == "/setup/objects/2/refId" || i["code"] == "missing_asset")
    );
    assert!(scene(&s, &json!({"scene":"other"}), None).is_err());
    assert!(scene(&s, &json!({"scene":"s","revision":"stale"}), None).is_err());
    assert_eq!(spec()["name"], "validate_scene");
    Ok(())
}

#[test]
fn off_camera_is_warning_and_inherited_visibility_is_respected() -> Result<()> {
    let mut s = sample();
    let args = json!({"scene":"s"});
    let out = scene(&s, &args, None)?;
    assert_eq!(out["ok"], true);
    assert_eq!(out["warnings"], 1);
    s["setup"]["objects"][0]["visible"] = json!(false);
    let out = scene(&s, &args, None)?;
    assert_eq!(out["ok"], true);
    assert_eq!(out["warnings"], 0);
    Ok(())
}

#[test]
fn bad_project_references_are_distinguished_from_missing_files() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut s = sample();
    s["setup"]["objects"][1]["extraInfo"]["actorId"] = json!("unknown-actor");
    s["script"][0]["ttsConfig"]["audioPath"] = json!("https://example.invalid/voice.wav");
    s["script"][0]["actorId"] = json!("unknown-actor");
    s["script"][0]["expression"] = V::Null;
    let p = json!({"episodes":[{"id":"ep","scenes":[s,{"id":"later"}],"bgmTracks":[
        {"assetId":"unlisted","start":{"sceneId":"later"},"end":{"sceneId":"s","blockId":"absent"}}
    ]}]});
    let out = scene(&s, &json!({"scene":"s"}), Some((&p, root.path())))?;
    let issues = arr(&out, "issues");
    for location in [
        "/setup/objects/1/refId",
        "/setup/objects/1/extraInfo/actorId",
        "/script/0/actorId",
        "/project/episodes/0/bgmTracks/0/assetId",
        "/project/episodes/0/bgmTracks/0/end/blockId",
    ] {
        assert!(
            issues
                .iter()
                .any(|i| i["code"] == "broken_reference" && i["location"] == location)
        );
    }
    assert!(
        issues
            .iter()
            .any(|i| i["code"] == "out_of_range"
                && i["location"] == "/project/episodes/0/bgmTracks/0")
    );
    assert!(
        issues.iter().any(|i| i["code"] == "unavailable_asset"
            && i["location"] == "/script/0/ttsConfig/audioPath")
    );
    assert!(!issues.iter().any(|i| i["code"] == "missing_asset"));
    Ok(())
}
