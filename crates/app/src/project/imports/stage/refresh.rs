//! Three-way artwork refresh and confirmed source rebinding for shared symbols.
use super::*;
const ART: &[&str] = &[
    "color",
    "aaFillAlpha",
    "shape",
    "aaVector",
    "refId",
    "content",
    "fontSize",
    "fontFamily",
    "fontWeight",
    "aaTextRuns",
    "aaXflColor",
];
fn digest(o: &V) -> String {
    let fields: Vec<_> = ART.iter().map(|k| &o[*k]).collect();
    format!("{:x}", Sha256::digest(serde_json::to_vec(&fields).unwrap()))
}
fn artwork(o: &V) -> bool {
    matches!(st(o, "type"), "prop" | "text") && ART.iter().any(|k| !o[*k].is_null())
}
pub(super) fn stamp(scene: &mut V) {
    for o in scene["setup"]["objects"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .filter(|o| artwork(o))
    {
        o["aaArtworkBase"] = json!(digest(o));
    }
}
mod diff;
use diff::plan;
impl Batch {
    pub(crate) fn bind_xfl_source(&mut self, path: &Path) {
        let Ok(mut path) = path.canonicalize() else {
            return;
        };
        if path.is_dir() {
            path = path.join("DOMDocument.xml")
        } else if path
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("xfl"))
            && path.with_file_name("DOMDocument.xml").is_file()
        {
            path.set_file_name("DOMDocument.xml");
        }
        // Normalize directory/.xfl/XML entry points to the same physical document.
        let Ok(path) = path.canonicalize() else {
            return;
        };
        let hash = format!("{:x}", Sha256::digest(path.as_os_str().as_encoded_bytes()));
        for stage in &mut self.stages {
            for o in stage.scene["setup"]["objects"]
                .as_array_mut()
                .into_iter()
                .flatten()
                .filter(|o| o["aaSymbol"].is_string())
            {
                o["aaXflSource"] = json!(hash);
            }
        }
    }
    pub(crate) fn preview_art(
        &self,
        d: &Document,
        all: bool,
    ) -> Result<(
        Vec<(String, Option<bool>)>,
        impl FnOnce(&mut Document, &[bool]) -> Result<String> + use<>,
    )> {
        let scratch = tempfile::tempdir()?;
        let mut draft = Document::default();
        draft.path = scratch.path().join("preview.aaproj");
        draft.p = json!({"meta":d.p["meta"],"assets":{"props":[]},"episodes":[{"scenes":[{}]} ]});
        self.commit_stages(&mut draft, false)?;
        let mut next = d.p.clone();
        let mut sources = arr(&draft.p["episodes"][0], "scenes")
            .iter()
            .skip(1)
            .cloned()
            .collect::<Vec<_>>();
        let mut incoming = vec![];
        let mut remap = HashMap::new();
        for a in arr(&draft.p["assets"], "props") {
            if let Some(b) = arr(&next["assets"], "props")
                .iter()
                .find(|b| b["url"] == a["url"] && b["aaSource"] == "FLA/XFL")
            {
                let original = crate::render::resolve(scratch.path(), st(a, "url"))?;
                let existing = crate::render::resolve(d.root(), st(b, "url"))?;
                ensure!(
                    fs::read(original)? == fs::read(existing)?,
                    "工程位图与源内容不一致：{}",
                    st(b, "url")
                );
                remap.insert(st(a, "id").to_owned(), b["id"].clone());
            } else {
                incoming.push(a);
            }
        }
        for s in &mut sources {
            for o in bitmap_refs(s) {
                if let Some(id) = remap.get(st(o, "refId")) {
                    o["refId"] = id.clone()
                }
            }
            stamp(s)
        }
        let mut plan = plan(&next, &sources, (!all).then_some(d.ep));
        let rows = std::mem::take(&mut plan.rows);
        let path = d.path.clone();
        let episode = d.ep;
        let incoming: Vec<V> = incoming.into_iter().cloned().collect();
        Ok((rows, move |d: &mut Document, choices: &[bool]| {
            ensure!(
                d.path == path && d.ep == episode && d.p == next,
                "工程已变化，请重新预览"
            );
            let changed = plan.apply(&mut next, &sources, choices);
            let rebound = plan.apply_rebindings(&mut next, choices);
            let summary = if rebound == 0 {
                format!("已更新 {changed} 个分件外观")
            } else {
                format!("已更新 {changed} 个分件外观，已重绑定 {rebound} 个元件来源")
            };
            if changed == 0 && rebound == 0 {
                return Ok(summary);
            }
            let before = d.p.clone();
            d.save()?;
            ensure!(d.p == before, "工程已变化，请重新预览");
            let mut used = BTreeSet::new();
            for ep in next["episodes"].as_array_mut().unwrap() {
                for s in ep["scenes"].as_array_mut().into_iter().flatten() {
                    if s["setup"]["objects"].is_array() {
                        for o in bitmap_refs(s) {
                            used.insert(st(o, "refId").to_owned());
                        }
                    }
                }
            }
            for a in &incoming {
                if used.contains(st(a, "id")) {
                    let url = st(a, "url");
                    let source = crate::render::resolve(scratch.path(), url)?;
                    let root = d.root().canonicalize()?;
                    let assets = root.join("assets");
                    fs::create_dir_all(&assets)?;
                    ensure!(
                        assets.canonicalize()?.starts_with(&root),
                        "工程素材目录越界"
                    );
                    let dest = assets.join(source.file_name().context("缺少位图文件名")?);
                    if dest.exists() {
                        ensure!(
                            dest.canonicalize()?.starts_with(&root)
                                && fs::read(&source)? == fs::read(&dest)?,
                            "已有位图内容不一致"
                        );
                    } else {
                        let mut tmp = tempfile::NamedTempFile::new_in(assets)?;
                        std::io::copy(&mut fs::File::open(source)?, &mut tmp)?;
                        tmp.persist_noclobber(dest)?;
                    }
                    push(&mut next["assets"], "props", a.clone())
                }
            }
            let old = std::mem::replace(&mut d.p, next);
            if let Err(e) = d.save() {
                d.p = old;
                return Err(e);
            }
            Ok(summary)
        }))
    }
}
#[test]
fn preserve_local_edits() {
    let mut s = json!({"setup":{"objects":[{"id":"g","aaXflSource":"file","aaSymbol":"人物"},{"id":"eyes","type":"prop","parentId":"g","name":"眼睛","x":42,"color":"red"}]}});
    stamp(&mut s);
    let mut p = json!({"episodes":[{"scenes":[s,s]}]});
    p["episodes"][0]["scenes"][1]["setup"]["objects"][1]["color"] = json!("blue");
    s["setup"]["objects"][1]["color"] = json!("black");
    stamp(&mut s);
    let sources = [s];
    let changes = plan(&p, &sources, None);
    assert_eq!(
        changes.rows.iter().map(|r| r.1).collect::<Vec<_>>(),
        [Some(true), Some(false)]
    );
    assert_eq!(changes.apply(&mut p, &sources, &[true, false]), 1);
    let a = &p["episodes"][0]["scenes"];
    assert_eq!(a[0]["setup"]["objects"][1]["x"], 42);
    assert_eq!(a[0]["setup"]["objects"][1]["color"], "black");
    assert_eq!(a[1]["setup"]["objects"][1]["color"], "blue");
    assert_eq!(changes.apply(&mut p, &sources, &[false, true]), 1);
    assert_eq!(
        p["episodes"][0]["scenes"][1]["setup"]["objects"][1]["color"],
        "black"
    );
}
#[test]
fn refresh_confirm_and_undo() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("stage.aaproj");
    crate::editor::create(&path)?;
    let mut doc = Document::open(&path)?;
    let mut source = json!({"setup":{"objects":[{"id":"root","type":"composite","aaXflSource":"file","aaSymbol":"英雄"},{"id":"part","parentId":"root","type":"prop","name":"衣服","color":"red","x":10}]},"script":[]});
    stamp(&mut source);
    doc.scene_mut()["setup"]["objects"] = source["setup"]["objects"].clone();
    doc.save()?;
    let old = doc.p.clone();
    source["setup"]["objects"][1]["color"] = json!("green");
    let mut b = Batch::default();
    b.stages.push(Stage {
        title: "test".into(),
        width: 800.,
        height: 600.,
        fps: 24.,
        frames: 1,
        scene: source,
        selected: true,
        assets: Default::default(),
        notes: Default::default(),
        sounds: vec![],
    });
    let (_, cancel) = b.preview_art(&doc, false)?;
    drop(cancel);
    assert_eq!(old, doc.p);
    let (_, stale) = b.preview_art(&doc, false)?;
    doc.scene_mut()["name"] = json!("edited after preview");
    assert!(stale(&mut doc, &[true]).is_err());
    doc.p = old.clone();
    let (_, apply) = b.preview_art(&doc, false)?;
    apply(&mut doc, &[true])?;
    assert_eq!(doc.objs()[1]["color"], "green");
    doc.history(false)?;
    assert_eq!(doc.p, old);
    Ok(())
}

#[test]
fn source_mismatch_and_rename_preview() {
    let mut original = json!({"setup":{"objects":[
        {"id":"root","aaSymbol":"old","aaXflItem":"123","aaXflSource":"A"},
        {"id":"p","parentId":"root","type":"prop","name":"part","color":"red"},
        {"id":"q","parentId":"root","type":"prop","name":"old part","color":"blue"}
    ]}});
    stamp(&mut original);
    let mut project = json!({"episodes":[{"scenes":[original]}]});
    let mut source = original.clone();
    source["setup"]["objects"][0]["aaXflSource"] = json!("B");
    source["setup"]["objects"][1]["color"] = json!("green");
    stamp(&mut source);
    let wrong = [source.clone()];
    let diff = plan(&project, &wrong, None);
    assert!(
        diff.rows
            .iter()
            .any(|(text, _)| text.contains("来源不明或不符"))
    );
    assert_eq!(
        diff.apply(&mut project, &wrong, &vec![true; diff.rows.len()]),
        0
    );
    source["setup"]["objects"][0]["aaXflSource"] = json!("A");
    source["setup"]["objects"][0]["aaSymbol"] = json!("new");
    source["setup"]["objects"][2]["name"] = json!("new part");
    let renamed = [source];
    let diff = plan(&project, &renamed, None);
    assert!(diff.rows.iter().any(|(text, _)| text.contains("old → new")));
    assert!(
        diff.rows
            .iter()
            .any(|(text, _)| text.contains("old part → new part"))
    );
    assert_eq!(
        diff.apply(&mut project, &renamed, &vec![true; diff.rows.len()]),
        1
    );
    let objects = &project["episodes"][0]["scenes"][0]["setup"]["objects"];
    assert_eq!(objects[0]["aaSymbol"], "old");
    assert_eq!(objects[2]["name"], "old part");
}

#[test]
fn moved_xfl_source_rebinds_on_confirmation_and_refreshes_from_new_path() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let old_path = dir.path().join("original");
    let moved_path = dir.path().join("moved");
    fs::create_dir_all(old_path.join("LIBRARY"))?;
    fs::write(
        old_path.join("DOMDocument.xml"),
        r#"<DOMDocument><symbols><Include href="Tile.xml"/></symbols><timelines>
        <DOMTimeline name="Stage"><layers><DOMLayer><frames><DOMFrame><elements>
        <DOMSymbolInstance name="instance" libraryItemName="Tile"/>
        </elements></DOMFrame></frames></DOMLayer></layers></DOMTimeline>
        </timelines></DOMDocument>"#,
    )?;
    let tile = r##"<DOMSymbolItem name="Tile" itemID="stable-tile"><timeline>
      <DOMTimeline><layers><DOMLayer name="paint"><frames><DOMFrame><elements>
      <DOMShape><fills><FillStyle index="1"><SolidColor color="#ff0000"/></FillStyle></fills>
      <edges><Edge fillStyle1="1" edges="!0 0|200 0|0 200|0 0"/></edges></DOMShape>
      </elements></DOMFrame></frames></DOMLayer></layers></DOMTimeline></timeline></DOMSymbolItem>"##;
    fs::write(old_path.join("LIBRARY/Tile.xml"), tile)?;
    let load = |source: &Path| -> Result<Batch> {
        let mut batch = Batch::load(vec![source.to_path_buf()], false)?;
        batch.bind_xfl_source(source);
        Ok(batch)
    };
    let project = dir.path().join("stage.aaproj");
    crate::editor::create(&project)?;
    let mut doc = Document::open(&project)?;
    load(&old_path)?.commit_stages(&mut doc, false)?;
    let symbol = doc
        .objs()
        .iter()
        .position(|o| o["aaSymbol"] == "Tile")
        .unwrap();
    let leaf = doc
        .objs()
        .iter()
        .position(|o| o["aaVector"].is_object())
        .unwrap();
    doc.scene_mut()["setup"]["objects"][leaf]["x"] = json!(42.);
    doc.save()?;
    let before = doc.p.clone();

    fs::rename(&old_path, &moved_path)?;
    let moved = load(&moved_path)?;
    let (rows, decline) = moved.preview_art(&doc, false)?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1, Some(false));
    assert!(rows[0].0.contains("重绑定来源"));
    decline(&mut doc, &[false])?;
    assert_eq!(doc.p, before);

    let (_, accept) = moved.preview_art(&doc, false)?;
    assert!(accept(&mut doc, &[true])?.contains("已重绑定 1 个"));
    let new_source = doc.objs()[symbol]["aaXflSource"].clone();
    assert_eq!(
        new_source,
        moved.stages[0].scene["setup"]["objects"][symbol]["aaXflSource"]
    );
    let mut expected = before.clone();
    let scenes = expected["episodes"][doc.ep]["scenes"]
        .as_array_mut()
        .unwrap();
    let scene = scenes
        .iter_mut()
        .find(|s| s["id"] == doc.scene()["id"])
        .unwrap();
    assert_ne!(scene["setup"]["objects"][symbol]["aaXflSource"], new_source);
    scene["setup"]["objects"][symbol]["aaXflSource"] = new_source;
    assert_eq!(doc.p, expected);
    doc.history(false)?;
    assert_eq!(doc.p, before);
    doc.history(true)?;
    assert_eq!(doc.p, expected);

    fs::write(
        moved_path.join("LIBRARY/Tile.xml"),
        tile.replace("#ff0000", "#00ff00"),
    )?;
    let updated = load(&moved_path)?;
    let (rows, apply) = updated.preview_art(&doc, false)?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1, Some(true));
    apply(&mut doc, &[true])?;
    assert_eq!(doc.objs()[leaf]["x"], 42.);
    assert_eq!(
        doc.objs()[leaf]["aaVector"]["frames"][0]["styles"][0]["color"],
        "#00ff00"
    );
    Ok(())
}

#[test]
fn rebind_rejects_ambiguous_origins_and_mismatched_artwork_or_paths() {
    let mut old = json!({"setup":{"objects":[
        {"id":"owner","aaXflSource":"old","aaXflItem":"tile-id","aaSymbol":"Tile"},
        {"id":"leaf","type":"prop","name":"paint","parentId":"owner","color":"red"}
    ]}});
    stamp(&mut old);
    let project = json!({"episodes":[{"scenes":[old]}]});
    let mut moved = old.clone();
    moved["setup"]["objects"][0]["aaXflSource"] = json!("moved");
    let mut another_origin = moved.clone();
    another_origin["setup"]["objects"][0]["aaXflSource"] = json!("another");
    let mut changed = moved.clone();
    changed["setup"]["objects"][1]["color"] = json!("blue");
    stamp(&mut changed);
    let mut different_path = moved.clone();
    different_path["setup"]["objects"][1]["name"] = json!("new paint");
    let mut no_item = moved.clone();
    no_item["setup"]["objects"][0]["aaXflItem"] = V::Null;
    let mut duplicate_path = moved.clone();
    let mut duplicate = moved["setup"]["objects"][1].clone();
    duplicate["id"] = json!("duplicate");
    duplicate_path["setup"]["objects"]
        .as_array_mut()
        .unwrap()
        .push(duplicate);

    for candidates in [
        vec![moved.clone(), another_origin],
        vec![moved.clone(), old],
        vec![changed],
        vec![different_path],
        vec![no_item],
        vec![duplicate_path],
    ] {
        let diff = plan(&project, &candidates, None);
        assert!(
            !diff
                .rows
                .iter()
                .any(|(text, _)| text.contains("重绑定来源"))
        );
    }

    let mut project = project;
    let local = &mut project["episodes"][0]["scenes"][0]["setup"]["objects"][1];
    local["color"] = json!("blue");
    let diff = plan(&project, &[moved.clone(), moved], None);
    assert_eq!(diff.rows.len(), 1);
    assert_eq!(diff.rows[0].1, Some(false));
    assert_eq!(diff.apply_rebindings(&mut project, &[true]), 1);
    let objects = &project["episodes"][0]["scenes"][0]["setup"]["objects"];
    assert_eq!(objects[0]["aaXflSource"], "moved");
    assert_eq!(objects[1]["color"], "blue");
}
