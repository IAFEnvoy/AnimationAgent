use super::*;
use crate::{
    document::Document,
    package,
    project::share::{self, Plan},
};
use anyhow::Result;

#[test]
fn xml_external_rebase_and_drift() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let child = dir.path().join("project");
    fs::create_dir(&child)?;
    let path = child.join("demo.aaproj");
    create(&path)?;
    let file = dir.path().join("声.wav");
    fs::write(&file, b"abc")?;
    let mut doc = Document::open(&path)?;
    doc.import(&file, "audio")?;
    doc.p["ext"] = json!({"<key>":"a&b<>\r\n\u{0}","unicode":"🐈","other":[null,true,3.75]});
    let expected = doc.p.clone();
    doc.save()?;
    assert_eq!(doc.p, expected);
    assert_eq!(doc.p["assets"]["sounds"][0]["url"], "../声.wav");
    let files = package::index(&path)?;
    assert_eq!(
        files["../声.wav"]["sha256"],
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let z = zip::ZipArchive::new(fs::File::open(&path)?)?;
    assert!(z.file_names().all(|s| s.ends_with(".xml")));
    assert_eq!(
        z.file_names().filter(|s| s.starts_with("scenes/")).count(),
        2
    );
    drop(z);
    let copy = dir.path().join("copy.aaproj");
    doc.save_copy(&copy)?;
    assert_eq!(doc.p["assets"]["sounds"][0]["url"], "声.wav");
    fs::write(&file, b"xyz")?;
    let mut changed = Document::open(&path)?;
    assert_eq!(changed.warnings.len(), 1);
    changed.scene_mut()["title"] = json!("改名");
    changed.save()?;
    assert_eq!(package::index(&path)?, files);
    assert!(Plan::new(&path, None).is_err());
    changed.accept_changes()?;
    assert!(Document::open(&path)?.warnings.is_empty());
    let pack = dir.path().join("full.aapack");
    Plan::new(&path, None)?.write(&pack)?;
    fs::remove_file(file)?;
    assert_eq!(Document::open(&path)?.warnings.len(), 1);
    let new = share::unpack(&pack, &dir.path().join("out"), None)?;
    assert!(Document::open(&new)?.warnings.is_empty());
    Ok(())
}

#[test]
fn faa_copy_and_portable_bundle_preserve_external_media_and_extensions() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::create_dir_all(root.join("work/copy"))?;
    fs::create_dir(root.join("media"))?;
    for (name, data) in [
        ("脸.png", "image"),
        ("声.wav", "voice"),
        ("声.timing.json", "[]"),
    ] {
        fs::write(root.join("media").join(name), data)?;
    }

    let source = root.join("work/source.anime");
    let original = json!({
        "meta": {"version":"2.0.0"},
        "episodes": [{"id":"ep","scenes":[]}],
        "screenplays": {"ep":{"scenes":[{
            "id":"scene",
            "setup": {"objects":[{
                "id":"face", "type":"symbol", "aaShearX":0.25,
                "materials":[{"id":"mat","type":"static","url":"../media/脸.png"}],
                "animations":{"act":{"tracks":[
                    {"trackType":"transform","aaMuted":true,"keyframes":[{"time":0,"aaShearX":0.5}]},
                    {"trackType":"effect","effectParams":{"type":"shatter","aaFragments":true,"aaSeed":42}}
                ]}}
            }],"renderChain":["face"]},
            "script":[{"id":"line","actions":[],"ttsConfig":{"audioPath":"../media/声.wav"}}]
        }]}}
    });
    let bytes = serde_json::to_vec(&original)?;
    fs::write(&source, &bytes)?;
    let mut doc = Document::open(&source)?;
    let copy = root.join("work/copy/copy.aaproj");
    doc.save_copy(&copy)?;
    assert_eq!(fs::read(&source)?, bytes);
    assert!(doc.warnings.is_empty());
    let mut expected = original["screenplays"]["ep"]["scenes"][0].clone();
    expected["setup"]["objects"][0]["materials"][0]["url"] = json!("../../media/脸.png");
    expected["script"][0]["ttsConfig"]["audioPath"] = json!("../../media/声.wav");
    assert_eq!(*doc.scene(), expected);
    assert_eq!(doc.p["screenplays"]["ep"]["scenes"][0], expected);
    let index = package::index(&copy)?;
    assert_eq!(index.len(), 3);
    assert!(index.contains_key("../../media/声.timing.json"));

    let pack = root.join("portable.aapack");
    Plan::new(&copy, None)?.write(&pack)?;
    fs::rename(root.join("media"), root.join("moved"))?;
    let out = root.join("out");
    let unpacked = share::unpack(&pack, &out, None)?;
    let doc = Document::open(&unpacked)?;
    assert!(doc.warnings.is_empty());
    let image_path = share::portable("../../media/脸.png")?;
    let audio_path = share::portable("../../media/声.wav")?;
    expected["setup"]["objects"][0]["materials"][0]["url"] = json!(image_path);
    expected["script"][0]["ttsConfig"]["audioPath"] = json!(audio_path);
    assert_eq!(*doc.scene(), expected);
    assert_eq!(doc.p["screenplays"]["ep"]["scenes"][0], expected);
    assert_eq!(fs::read(out.join(image_path))?, b"image");
    assert_eq!(fs::read(out.join(&audio_path))?, b"voice");
    assert_eq!(
        fs::read(out.join(audio_path).with_extension("timing.json"))?,
        b"[]"
    );
    Ok(())
}

#[test]
fn delta_reuses_only_verified_content() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let path = root.join("original.aaproj");
    create(&path)?;
    let mut d = Document::open(&path)?;
    for (name, data) in [("a.wav", "first"), ("b.wav", "second")] {
        let f = root.join(name);
        fs::write(&f, data)?;
        d.import(&f, "audio")?;
    }
    d.save()?;
    let full = root.join("full.aapack");
    Plan::new(&path, None)?.write(&full)?;
    let base = share::unpack(&full, &root.join("receiver"), None)?;
    fs::write(root.join("b.wav"), "update")?;
    d.accept_changes()?;
    let delta = root.join("delta.aapack");
    let plan = Plan::new(&path, Some(&base))?;
    assert_eq!(plan.sources.len(), 1);
    plan.write(&delta)?;
    assert!(share::needs_base(&delta)?);
    let out = root.join("merged");
    assert!(share::unpack(&delta, &out, None).is_err());
    assert!(!out.exists());
    let a = base.parent().unwrap().join("a.wav");
    fs::write(&a, "other")?;
    assert!(share::unpack(&delta, &out, Some(&base)).is_err());
    assert!(!out.exists());
    fs::write(&a, "first")?;
    let merged = share::unpack(&delta, &out, Some(&base))?;
    assert_eq!(fs::read(out.join("b.wav"))?, b"update");
    assert_eq!(fs::read(base.parent().unwrap().join("b.wav"))?, b"second");
    assert_eq!(load(&merged)?, d.p);
    Ok(())
}

#[test]
fn independent_xml_edits_merge_and_conflicts_fail() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("multi.aaproj");
    create(&path)?;
    let mut a = Document::open(&path)?;
    let mut b = Document::open(&path)?;
    let mut c = Document::open(&path)?;
    a.scene_mut()["title"] = json!("一");
    b.select(0, 1);
    b.scene_mut()["title"] = json!("二");
    c.scene_mut()["title"] = json!("三");
    a.save()?;
    b.save()?;
    assert!(c.save().is_err());
    let disk = load(&path)?;
    assert_eq!(disk["episodes"][0]["scenes"][0]["title"], "一");
    assert_eq!(disk["episodes"][0]["scenes"][1]["title"], "二");
    Ok(())
}
