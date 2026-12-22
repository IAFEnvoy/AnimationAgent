use super::*;
use crate::{
    document::Document,
    project::{
        merge::{self, Conflict},
        share::Plan,
    },
};
use anyhow::Result;

struct Pair {
    _dir: tempfile::TempDir,
    base: PathBuf,
    pack: PathBuf,
    local: Document,
    peer: Document,
}
fn pair() -> Result<Pair> {
    let dir = tempfile::tempdir()?;
    let base = dir.path().join("base.aaproj");
    create(&base)?;
    let fork = |name: &str| -> Result<Document> {
        let root = dir.path().join(name);
        fs::create_dir(&root)?;
        let path = root.join("fork.aaproj");
        fs::copy(&base, &path)?;
        Document::open(&path)
    };
    Ok(Pair {
        local: fork("local")?,
        peer: fork("peer")?,
        pack: dir.path().join("delta.aapack"),
        base,
        _dir: dir,
    })
}
impl Pair {
    fn send(&mut self) -> Result<()> {
        self.local.save()?;
        self.peer.save()?;
        Plan::new(&self.peer.path, Some(&self.base))?.write(&self.pack)?;
        Ok(())
    }
}
fn no_conflict(c: Conflict) -> Result<bool> {
    panic!("unexpected conflict {}", c.kind)
}
#[test]
fn scene_delta_is_three_way_idempotent_and_undoable() -> Result<()> {
    let mut t = pair()?;
    t.local.scene_mut()["title"] = json!("我的开头");
    t.peer.select(0, 1);
    t.peer.scene_mut()["title"] = json!("同事的结尾");
    t.peer.add_scene(false);
    t.send()?;
    assert!(merge::embedded(&t.pack)?);
    let before = t.local.p.clone();
    let r = apply(&mut t.local, &t.pack, None, no_conflict)?;
    assert!(r.changed);
    assert_eq!(r.conflicts, 0);
    let after = t.local.p.clone();
    let scenes = &after["episodes"][0]["scenes"];
    assert_eq!(scenes[0]["title"], "我的开头");
    assert_eq!(scenes[1]["title"], "同事的结尾");
    assert_eq!(scenes.as_array().unwrap().len(), 3);
    assert_eq!(load(&t.local.path)?, after);
    assert!(!apply(&mut t.local, &t.pack, None, no_conflict)?.changed);
    t.local.history(false)?;
    assert_eq!(t.local.p, before);
    t.local.history(true)?;
    assert_eq!(t.local.p, after);
    Ok(())
}
#[test]
fn conflicts_can_be_cancelled_and_resolved_per_scene() -> Result<()> {
    let mut t = pair()?;
    for doc in [&mut t.local, &mut t.peer] {
        let name = doc
            .root()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_string();
        for s in doc.p["episodes"][0]["scenes"].as_array_mut().unwrap() {
            s["title"] = json!(name);
        }
    }
    t.send()?;
    let original = fs::read(&t.local.path)?;
    assert!(apply(&mut t.local, &t.pack, None, |_| anyhow::bail!("cancel")).is_err());
    assert_eq!(fs::read(&t.local.path)?, original);
    let report = apply(&mut t.local, &t.pack, None, |c| {
        Ok(c.kind.contains("scene_2"))
    })?;
    assert_eq!(report.conflicts, 2);
    assert_eq!(t.local.scene()["title"], "local");
    assert_eq!(t.local.p["episodes"][0]["scenes"][1]["title"], "peer");
    Ok(())
}
#[test]
fn delete_against_edit_requires_choice() -> Result<()> {
    let mut t = pair()?;
    t.local.scene_mut()["title"] = json!("新标题");
    t.peer.p["episodes"][0]["scenes"] = json!([]);
    t.send()?;
    let report = apply(&mut t.local, &t.pack, None, |c| {
        assert_eq!(c.incoming, "已删除");
        Ok(false)
    })?;
    assert_eq!(report.conflicts, 1);
    assert_eq!(t.local.scene()["title"], "新标题");
    assert_eq!(
        t.local.p["episodes"][0]["scenes"].as_array().unwrap().len(),
        1
    );
    Ok(())
}
#[test]
fn same_name_audio_and_sidecar_do_not_overwrite_local_media() -> Result<()> {
    let mut t = pair()?;
    for (i, doc) in [&mut t.local, &mut t.peer].into_iter().enumerate() {
        fs::write(doc.root().join("line.wav"), [i as u8])?;
        fs::write(doc.root().join("line.timing.json"), [i as u8])?;
        doc.select(0, i);
        doc.scene_mut()["script"] = json!([{"ttsConfig":{"audioPath":"line.wav"}}]);
    }
    t.send()?;
    let r = apply(&mut t.local, &t.pack, None, no_conflict)?;
    assert_eq!(r.copied, 2);
    let merged = Document::open(&t.local.path)?;
    assert!(merged.warnings.is_empty());
    let url = merged.p["episodes"][0]["scenes"][1]["script"][0]["ttsConfig"]["audioPath"]
        .as_str()
        .unwrap();
    let file = merged.root().join(url);
    assert_eq!(fs::read(&file)?, [1]);
    assert_eq!(fs::read(file.with_extension("timing.json"))?, [1]);
    assert_eq!(fs::read(merged.root().join("line.wav"))?, [0]);
    assert!(!apply(&mut t.local, &t.pack, None, no_conflict)?.changed);
    Ok(())
}
#[test]
fn stale_merge_does_not_replace_concurrent_commit() -> Result<()> {
    let mut t = pair()?;
    t.local.scene_mut()["title"] = json!("local");
    t.peer.scene_mut()["title"] = json!("peer");
    t.send()?;
    let mut third = Document::open(&t.local.path)?;
    third.scene_mut()["title"] = json!("third");
    assert!(
        apply(&mut t.local, &t.pack, None, |_| {
            third.save()?;
            Ok(true)
        })
        .is_err()
    );
    assert_eq!(load(&t.local.path)?, third.p);
    Ok(())
}

fn apply(
    doc: &mut Document,
    pack: &std::path::Path,
    base: Option<&std::path::Path>,
    choose: impl FnMut(Conflict) -> Result<bool>,
) -> Result<merge::Report> {
    merge::apply(doc, pack, base, choose, || None)
}

#[test]
fn selected_library_entries_follow_their_audio_and_keep_local_objects() -> Result<()> {
    let mut t = pair()?;
    for (i, doc) in [&mut t.local, &mut t.peer].into_iter().enumerate() {
        doc.select(0, i);
        let path = doc.root().join("sound.wav");
        fs::write(&path, [i as u8])?;
        doc.import(&path, "audio")?;
    }
    t.send()?;
    apply(&mut t.local, &t.pack, None, no_conflict)?;
    let merged = Document::open(&t.local.path)?;
    let sounds = merged.p["assets"]["sounds"].as_array().unwrap();
    assert_eq!(sounds.len(), 2);
    for i in 0..2 {
        let object = &merged.p["episodes"][0]["scenes"][i]["setup"]["objects"][0];
        let asset = sounds.iter().find(|s| s["id"] == object["refId"]).unwrap();
        assert_eq!(
            fs::read(merged.root().join(asset["url"].as_str().unwrap()))?,
            [i as u8]
        );
    }
    Ok(())
}

#[test]
fn absent_reused_media_is_recovered_from_original_baseline() -> Result<()> {
    let mut t = pair()?;
    let mut base = Document::open(&t.base)?;
    for doc in [&mut base, &mut t.local, &mut t.peer] {
        fs::write(doc.root().join("a.wav"), b"reused")?;
        doc.scene_mut()["script"] = json!([{"ttsConfig":{"audioPath":"a.wav"}}]);
        doc.save()?;
    }
    t.peer.scene_mut()["title"] = json!("更新");
    t.send()?;
    fs::remove_file(t.local.root().join("a.wav"))?;
    let before = fs::read(&t.local.path)?;
    assert!(apply(&mut t.local, &t.pack, None, no_conflict).is_err());
    assert_eq!(before, fs::read(&t.local.path)?);
    let report = merge::apply(&mut t.local, &t.pack, None, no_conflict, || {
        Some(t.base.clone())
    })?;
    assert_eq!(report.copied, 1);
    let doc = Document::open(&t.local.path)?;
    assert!(doc.warnings.is_empty());
    assert_eq!(doc.scene()["title"], "更新");
    assert_eq!(
        fs::read(
            doc.root().join(
                doc.scene()["script"][0]["ttsConfig"]["audioPath"]
                    .as_str()
                    .unwrap()
            )
        )?,
        b"reused"
    );
    Ok(())
}

#[test]
fn older_pack_can_merge_with_explicit_ancestor() -> Result<()> {
    let mut t = pair()?;
    t.local.scene_mut()["title"] = json!("A");
    t.local.save()?;
    t.peer.select(0, 1);
    t.peer.scene_mut()["title"] = json!("B");
    t.peer.save()?;
    Plan::new(&t.peer.path, None)?.write(&t.pack)?;
    assert!(!merge::embedded(&t.pack)?);
    assert!(apply(&mut t.local, &t.pack, None, no_conflict).is_err());
    apply(&mut t.local, &t.pack, Some(&t.base), no_conflict)?;
    assert_eq!(t.local.scene()["title"], "A");
    assert_eq!(t.local.p["episodes"][0]["scenes"][1]["title"], "B");
    Ok(())
}
#[test]
fn bundled_delta_keeps_local_metadata_and_legacy_scene_mirror() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let base = root.join("base.aaproj");
    let peer = root.join("peer.aaproj");
    let path = root.join("mine.aaproj");
    fs::write(&base, include_bytes!("../../../../examples/stage.aaproj"))?;
    fs::copy(&base, &path)?;
    fs::write(
        &peer,
        include_bytes!("../../../../examples/group-effects.aaproj"),
    )?;
    fs::write(
        root.join("chimes.wav"),
        include_bytes!("../../../../examples/chimes.wav"),
    )?;
    let mut doc = Document::open(&path)?;
    doc.p["localNote"] = json!("保留本地扩展");
    doc.save()?;
    let delta = root.join("test.aapack");
    Plan::new(&peer, Some(&base))?.write(&delta)?;
    let report = apply(&mut doc, &delta, None, no_conflict)?;
    assert!(report.changed);
    assert_eq!(report.copied, 0);
    let after = Document::open(&path)?;
    assert_eq!(after.scene(), Document::open(&peer)?.scene());
    assert_eq!(after.p["localNote"], "保留本地扩展");
    assert_eq!(after.p["screenplays"]["first"]["scenes"][0], *after.scene());
    Ok(())
}

#[test]
fn plugin_scene_conflict_keeps_each_pinned_configuration() -> Result<()> {
    let mut t = pair()?;
    let registry = crate::effects::snapshot();
    let plugin = registry
        .plugins
        .values()
        .find(|p| p.id.ends_with(".invert"))
        .unwrap();
    let mut base = Document::open(&t.base)?;
    for (doc, amount) in [(&mut base, 0.5), (&mut t.local, 0.25), (&mut t.peer, 0.75)] {
        let mut params = plugin.params();
        params["values"]["amount"] = json!(amount);
        doc.scene_mut()["setup"]["objects"] = json!([{"id":"prop","type":"prop",
            "animations":{"a":{"tracks":[{"trackType":"effect","effectParams":params}]}},
            "initialAnimations":[{"name":"a"}]}]);
        doc.save()?;
    }
    t.send()?;
    let old = t.local.scene().clone();
    let untouched = fs::read(&t.local.path)?;
    assert!(apply(&mut t.local, &t.pack, None, |_| anyhow::bail!("取消")).is_err());
    assert_eq!(fs::read(&t.local.path)?, untouched);
    assert_eq!(
        apply(&mut t.local, &t.pack, None, |_| Ok(false))?.conflicts,
        1
    );
    assert_eq!(t.local.scene(), &old);
    assert_eq!(
        apply(&mut t.local, &t.pack, None, |_| Ok(true))?.conflicts,
        1
    );
    let restored = Document::open(&t.local.path)?;
    assert_eq!(restored.scene(), t.peer.scene());
    registry.check(restored.scene())?;
    t.local.history(false)?;
    assert_eq!(t.local.scene(), &old);
    Ok(())
}

#[cfg(windows)]
#[test]
#[ignore = "requires interactive Windows desktop; run tools/merge-dialog-smoke.py"]
fn native_conflict_choices() -> Result<()> {
    let mut t = pair()?;
    for (doc, title) in [(&mut t.local, "LOCAL_AA"), (&mut t.peer, "PEER_AA")] {
        for scene in doc.p["episodes"][0]["scenes"].as_array_mut().unwrap() {
            scene["title"] = json!(title);
        }
    }
    t.send()?;
    let before = fs::read(&t.local.path)?;
    let original = t.local.p.clone();
    let choose = crate::desktop::choose_conflict;
    // First pass: accept incoming, then cancel. Neither scene may be committed.
    let error = apply(&mut t.local, &t.pack, None, choose).err().unwrap();
    assert!(error.to_string().contains("取消"));
    assert_eq!(before, fs::read(&t.local.path)?);
    assert_eq!(original, t.local.p);
    let report = apply(&mut t.local, &t.pack, None, choose)?;
    assert_eq!(report.conflicts, 2);
    let scenes = &t.local.p["episodes"][0]["scenes"];
    assert_eq!(scenes[0]["title"], "LOCAL_AA");
    assert_eq!(scenes[1]["title"], "PEER_AA");
    assert_eq!(load(&t.local.path)?, t.local.p);
    t.local.history(false)?;
    assert_eq!(original, t.local.p);
    Ok(())
}
