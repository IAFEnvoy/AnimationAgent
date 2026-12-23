//! Conservative three-way refresh: only change the artwork of uniquely identifiable leaves.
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
            let summary = format!("已更新 {changed} 个分件外观");
            if changed == 0 {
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
