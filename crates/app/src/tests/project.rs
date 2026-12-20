use super::*;
#[test]
fn independent_concurrent_commits() {
    let f = TestFile::new();
    let p = load(&f.0).unwrap();
    std::thread::scope(|scope| {
        for s in scenes(&p) {
            let path = &f.0;
            scope.spawn(move || commit(path, &[rename(s, "done")]).unwrap());
        }
    });
    assert!(scenes(&load(&f.0).unwrap()).all(|s| s["title"] == "done"));
}
#[test]
fn stale_batch_cannot_partially_commit() {
    let f = TestFile::new();
    let p = load(&f.0).unwrap();
    let changes = scenes(&p).map(|s| rename(s, "batch")).collect::<Vec<_>>();
    commit(&f.0, &[rename(&changes[1].0, "other")]).unwrap();
    let before = fs::read(&f.0).unwrap();
    assert!(commit(&f.0, &changes).is_err());
    assert_eq!(fs::read(&f.0).unwrap(), before);
}
#[test]
fn legacy_round_trip() {
    let f = TestFile::new();
    let mut p = load(&f.0).unwrap();
    let mut s = blank("legacy", "旧场景");
    s["script"] = json!([{"id":"n","type":"narration","text":"原文","actions":[],"ttsConfig":{"duration":751,"audioPath":"abc_cache/tts/声音.mp3"}}]);
    p["screenplays"] = json!({"episode_demo_001":{"scenes":[s],"extension":"保留"}});
    p["assets"]["props"] = json!([{"id":"1","url":"assets/道具.png","type":"static"}]);
    p["unknown"] = json!([1, 2, 3]);
    fs::write(&f.0, p.to_string()).unwrap();
    let src = load(&f.0).unwrap();
    commit(&f.0, &[rename(scene(&src, "legacy").unwrap(), "改名")]).unwrap();
    let out = load(&f.0).unwrap();
    assert_eq!(
        out["screenplays"]["episode_demo_001"]["scenes"][0]["title"],
        "改名"
    );
    assert_eq!(out["screenplays"]["episode_demo_001"]["extension"], "保留");
    assert_eq!(scene(&out, "legacy").unwrap()["script"], s["script"]);
    assert_eq!(out["unknown"], p["unknown"]);
    assert_eq!(out["assets"], p["assets"]);
}
#[test]
fn scope_and_revision() {
    let s = blank("a", "demo");
    let mut a =
        json!({"scene":"b","revision":version(&s),"commands":[{"op":"title","text":"test"}]});
    assert!(mcp::edit(&s, &a).is_err());
    a["scene"] = json!("a");
    let changed = mcp::edit(&s, &a).unwrap();
    assert!(mcp::edit(&changed, &a).is_err());
    assert!(
        mcp::tools(false)
            .iter()
            .all(|t| t["name"] != "delegate_scenes")
    );
    assert_eq!(mcp::tools(true).len(), 1);
}
#[test]
fn duplicate_dispatch_rejected_before_network() {
    let f = TestFile::new();
    let j = agent::Job {
        scene: "scene_1".into(),
        task: "title".into(),
    };
    let e = agent::batch(&f.0, vec![j.clone(), j]).unwrap_err();
    assert!(e.to_string().contains("重复"));
}
#[test]
fn upstream_fixture() {
    let f = TestFile::new();
    fs::write(&f.0,r#"{"meta":{"name":"工程","fps":25,"version":"2.0.0"},"episodes":[{"id":"ep","scenes":[]}]}"#).unwrap();
    let p = load(&f.0).unwrap();
    assert_eq!(p["meta"]["fps"], 25);
}
#[test]
fn rejects_future_version_and_preserves_existing() {
    let f = TestFile::new();
    fs::write(&f.0, r#"{"meta":{"version":"3.0"}}"#).unwrap();
    assert!(create(&f.0).is_err());
    assert!(load(&f.0).is_err());
}
#[test]
fn local_history_keeps_remote_scene() -> anyhow::Result<()> {
    let f = TestFile::new();
    let mut d = crate::document::Document::open(&f.0)?;
    let other = rename(&d.p["episodes"][0]["scenes"][1], "remote");
    d.scene_mut()["title"] = json!("local");
    commit(&f.0, &[other])?;
    d.save()?;
    for redo in [false, true] {
        d.history(redo)?;
        assert_eq!(d.p["episodes"][0]["scenes"][1]["title"], "remote");
        assert_eq!(d.scene()["title"] == "local", redo);
    }
    let other = rename(d.scene(), "changed");
    d.scene_mut()["title"] = json!("unsaved");
    commit(&f.0, &[other])?;
    assert!(d.save().is_err());
    assert_eq!(d.scene()["title"], "unsaved");
    assert_eq!(load(&f.0)?["episodes"][0]["scenes"][0]["title"], "changed");
    Ok(())
}
#[test]
fn character_roundtrip_and_binding() -> anyhow::Result<()> {
    use crate::{document::Document, library, motion};
    let f = TestFile::new();
    let mut d = Document::open(&f.0)?;
    let setup = &mut d.scene_mut()["setup"];
    setup["renderChain"] = json!(["a"]);
    setup["objects"] = json!([
        {"id":"a","type":"composite","name":"人","childIds":["face"],"renderChain":["face"],"animations":{"wave":{"tracks":[{"trackType":"transform","targetObjectId":"face"}]}}},
        {"id":"face","parentId":"a","type":"expression","refId":"smile","alias":"脸","unknown":{"keep":1}}
    ]);
    let tmpl = library::character_template(d.scene(), "a")?;
    let preset = motion::preset(d.objs(), "a", &d.objs()[0]["animations"]["wave"])?;
    d.instantiate(&tmpl);
    d.save()?;
    let d = Document::open(&f.0)?;
    assert_eq!(
        d.scene()["setup"]["renderChain"].as_array().unwrap().len(),
        2
    );
    let root = &d.objs()[2];
    let child = &d.objs()[3];
    assert_eq!(child["parentId"], root["id"]);
    assert_ne!(child["id"], "face");
    assert_eq!(
        root["animations"]["wave"]["tracks"][0]["targetObjectId"],
        child["id"]
    );
    assert_eq!(child["unknown"]["keep"], 1);
    let id = root["id"].as_str().unwrap();
    assert_eq!(
        motion::bind(d.objs(), id, &preset)?["tracks"][0]["targetObjectId"],
        child["id"]
    );
    let mut objects = d.objs().to_vec();
    objects.push(child.clone());
    assert!(motion::bind(&objects, id, &preset).is_err());
    Ok(())
}
#[test]
fn native_copy_references_timing_file() -> anyhow::Result<()> {
    let f = TestFile::new();
    let mut d = crate::document::Document::open(&f.0)?;
    let wav = f.0.with_extension("wav");
    let side = f.0.with_extension("timing.json");
    let dir = f.0.with_extension("copy");
    fs::create_dir(&dir)?;
    fs::write(&wav, b"audio")?;
    fs::write(&side, b"{}")?;
    d.scene_mut()["script"] = json!([{"id":"a","type":"narration","text":"test","actions":[],"ttsConfig":{"audioPath":wav.file_name().unwrap().to_str()}}]);
    let copy = dir.join("copy.aaproj");
    d.save_copy(&copy)?;
    let refs = crate::package::refs(&d.p, Some(d.root()), &Default::default())?;
    for src in [wav, side] {
        assert!(
            refs.iter()
                .any(|name| d.root().join(name).canonicalize().ok() == src.canonicalize().ok())
        );
        fs::remove_file(src)?;
    }
    fs::remove_file(copy)?;
    fs::remove_dir(dir)?;
    Ok(())
}
#[test]
fn portable_archive_roundtrip() -> anyhow::Result<()> {
    use crate::document::Document;
    let tmp = tempfile::tempdir()?;
    let src = tmp.path().join("source");
    fs::create_dir(&src)?;
    let old = src.join("原件.anime");
    create(&old)?;
    let mut project = load(&old)?;
    project["assets"]["props"] =
        json!([{"id":"a","url":"图像/脸.png","frames":[{"url":"图像/脸.png"}]}]);
    project["episodes"][0]["scenes"][0]["script"] = json!([{"id":"b","type":"narration","text":"嗨","ttsConfig":{"audioPath":"声.wav"},"actions":[]}]);
    project["unknown"] = json!({"版本":42});
    fs::write(&old, serde_json::to_vec(&project)?)?;
    fs::create_dir(src.join("图像"))?;
    fs::write(src.join("图像/脸.png"), b"asset")?;
    fs::write(src.join("声.wav"), b"wav")?;
    fs::write(src.join("声.timing.json"), b"{}")?;
    fs::write(src.join("unrelated.txt"), b"ignore")?;
    let packed = src.join("工程.aaproj");
    Document::open(&old)?.save_copy(&packed)?;
    assert_eq!(load(&old)?, project);
    let share = tmp.path().join("share.aapack");
    crate::project::share::Plan::new(&packed, None)?.write(&share)?;
    fs::rename(&src, tmp.path().join("moved"))?;
    let packed = crate::project::share::unpack(&share, &tmp.path().join("out"), None)?;
    let mut d = Document::open(&packed)?;
    assert_eq!(d.p, project);
    assert_eq!(fs::read(d.root().join("图像/脸.png"))?, b"asset");
    assert!(d.root().join("声.timing.json").exists());
    assert!(!d.root().join("unrelated.txt").exists());
    let extra = crate::media::write_asset(&d.asset_path(), b"new", "png")?;
    d.p["assets"]["props"][0]["url"] = json!(extra);
    d.save()?;
    d.history(false)?;
    assert_eq!(d.p, project);
    d.history(true)?;
    commit(&packed, &[rename(d.scene(), "agent")])?;
    let mut reopened = Document::open(&packed)?;
    assert_eq!(reopened.scene()["title"], "agent");
    assert_eq!(fs::read(reopened.root().join(extra))?, b"new");
    let export = tmp.path().join("out.aaproj");
    reopened.save_copy(&export)?;
    assert_eq!(load(&export)?["unknown"], project["unknown"]);
    assert!(packed.parent().unwrap().join("声.timing.json").exists());
    Ok(())
}
#[test]
fn archive_failure_preserves_original() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("test.aaproj");
    create(&path)?;
    let before = fs::read(&path)?;
    assert!(create(&path).is_err());
    for name in [
        "missing.wav",
        "../outside.wav",
        "C:/test.mp3",
        "assets/../name",
        "assets/CON",
    ] {
        let mut d = crate::document::Document::open(&path)?;
        d.p["assets"]["sounds"] = json!([{"id":"a","url":name}]);
        assert!(d.save().is_err());
        assert_eq!(fs::read(&path)?, before);
    }
    Ok(())
}
#[test]
fn imported_edits_create_native_sibling() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("旧版.anime");
    create(&path)?;
    let before = fs::read(&path)?;
    let mut d = crate::document::Document::open_desktop(&path)?;
    d.scene_mut()["title"] = json!("新标题");
    d.save()?;
    assert_eq!(d.path.extension().unwrap(), "aaproj");
    assert_eq!(fs::read(&path)?, before);
    d.history(false)?;
    assert_ne!(d.scene()["title"], "新标题");
    Ok(())
}
#[test]
fn native_copy_rejects_legacy_extension_and_keeps_external_media() -> anyhow::Result<()> {
    use crate::document::Document;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("stage.aaproj");
    fs::write(&path, include_bytes!("../../../../examples/stage.aaproj"))?;
    fs::write(
        dir.path().join("chimes.wav"),
        include_bytes!("../../../../examples/chimes.wav"),
    )?;
    let mut original = Document::open_desktop(&path)?;
    let old = dir.path().join("legacy.anime");
    let prior = original.path.clone();
    assert!(original.save_copy(&old).is_err());
    assert!(!old.exists());
    assert_eq!(original.path, prior);
    let native = dir.path().join("copy.aaproj");
    original.save_copy(&native)?;
    let mut restored = Document::open_desktop(&native)?;
    assert_eq!(restored.p, original.p);
    assert!(original.warnings.is_empty());
    restored.scene_mut()["title"] = json!("另一个标题");
    restored.save()?;
    let check = Document::open_desktop(&restored.path)?;
    assert_eq!(check.scene()["title"], "另一个标题");
    assert!(
        crate::media::analyze(&check.root().join("chimes.wav"), "chimes.wav")?["audioDurationMs"]
            == 5600
    );
    Ok(())
}
