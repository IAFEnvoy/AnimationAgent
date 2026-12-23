use super::*;
use serde_json::json;
use std::fs;

#[test]
fn inventory_counts_paths_refs_and_real_bytes() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    fs::write(root.join("a.png"), b"abc")?;
    let p = json!({"a/~":{"url":"a.png"},"thumbnail":"a.png","audioPath":"gone.wav","path":"./a.png","text":"a.png","thumbnailPath":"data:ignore","backgroundImage":"https://bad"});
    let rows = operations::inspect(&p, root)?;
    assert_eq!(rows.len(), 4);
    assert_eq!(operations::total(&rows), 3);
    let row = rows.iter().find(|r| r.raw == "a.png").unwrap();
    assert_eq!(row.refs.len(), 2);
    assert!(row.refs.contains(&"/a~1~0/url".to_owned()));
    assert!(rows.iter().any(|r| r.status == "缺失"));
    assert!(rows.iter().any(|r| r.status == "无效或不可读"));
    assert!(Change::collect(&p, root).is_err());
    Ok(())
}

#[test]
fn single_revalidates_content_and_only_rewrites_media() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let target = root.join("new.png");
    fs::write(&target, b"one")?;
    let mut p = json!({"url":"old.png","thumbnail":"old.png","name":"old.png"});
    let before = p.clone();
    let audio = root.join("other.wav");
    fs::write(&audio, b"audio")?;
    assert!(Change::single(&p, root, "old.png", &audio).is_err());
    let change = Change::single(&p, root, "old.png", &target)?;
    fs::write(&target, b"two")?;
    assert!(change.apply(&mut p, root).is_err());
    assert_eq!(p, before);
    let change = Change::single(&p, root, "old.png", &target)?;
    assert_eq!(change.apply(&mut p, root)?.0, 2);
    assert_eq!(
        p,
        json!({"url":"new.png","thumbnail":"new.png","name":"old.png"})
    );
    p["path"] = json!("missing.png");
    assert!(Change::single(&p, root, "missing.png", &target).is_err());
    Ok(())
}

#[test]
fn collect_preserves_companions_names_and_rollback() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    for dir in ["a", "b"] {
        fs::create_dir(root.join(dir))?;
        fs::write(root.join(dir).join("line.wav"), dir)?;
    }
    fs::write(root.join("a/line.timing.json"), b"[]")?;
    let p = json!([{"audioPath":"a/line.wav"},{"url":"b/line.wav"},{"url":"./a/line.wav"}]);
    let change = Change::collect(&p, root)?;
    let dir = change.directory.as_ref().unwrap();
    assert!(!dir.exists());
    assert_eq!(change.copies().count(), 3);
    let mut next = p.clone();
    let (n, guard) = change.apply(&mut next, root)?;
    assert_eq!(n, 3);
    assert_eq!(next[0]["audioPath"], next[2]["url"]);
    let a = root.join(next[0]["audioPath"].as_str().unwrap());
    assert_eq!(fs::read(&a)?, b"a");
    assert_eq!(fs::read(a.with_extension("timing.json"))?, b"[]");
    assert_eq!(fs::read(root.join(next[1]["url"].as_str().unwrap()))?, b"b");
    drop(guard);
    assert!(!dir.exists());
    let (_, guard) = change.apply(&mut p.clone(), root)?;
    guard.unwrap().keep();
    assert!(change.apply(&mut p.clone(), root).is_err());
    assert!(a.exists() && root.join("a/line.wav").exists());
    Ok(())
}

#[test]
fn batch_only_applies_selected_matches() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    for file in ["a.png", "b.png"] {
        fs::write(root.join(file), b"x")?;
    }
    let mut p = json!({"url":"old/a.png","thumbnail":"old/b.png"});
    let plan = Plan::build(&p, root, root)?;
    assert_eq!(
        plan.apply(&mut p, root, &BTreeSet::from(["old/a.png".into()]))?,
        1
    );
    assert_eq!(p, json!({"url":"a.png","thumbnail":"old/b.png"}));
    Ok(())
}

#[test]
fn scene_and_object_locations() {
    assert_eq!(
        location("/episodes/1/scenes/2/setup/objects/3/url"),
        Some((1, 2, Some(3)))
    );
    assert_eq!(
        location("/episodes/0/scenes/1/audioPath"),
        Some((0, 1, None))
    );
    assert_eq!(location("/assets/1/url"), None);
}

fn observe(p: &Value, root: &Path) -> Result<audit::Audit> {
    audit::scan(p, root, &operations::inspect(p, root)?)
}

#[test]
fn compares_only_observed_files_in_successive_scans() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("project");
    fs::create_dir(&root)?;
    let outside = tmp.path().join("original.png");
    fs::write(&outside, b"old")?;
    let p = json!({"url":"../original.png"});
    let first = observe(&p, &root)?;
    assert!(audit::changes(None, &first.observations).is_empty());
    assert!(audit::changes(Some(&first.observations), &first.observations).is_empty());
    fs::write(&outside, b"new")?;
    let second = observe(
        &json!({"url":"../original.png","thumbnail":"new.png"}),
        &root,
    )?;
    let changes = audit::changes(Some(&first.observations), &second.observations);
    assert_eq!(changes.len(), 1);
    assert!(changes.contains_key("../original.png"));
    let missing =
        audit::Observations::from([("../original.png".to_owned(), audit::Observation::Missing)]);
    assert_eq!(
        audit::changes(Some(&second.observations), &missing).len(),
        1
    );
    assert_eq!(
        audit::changes(Some(&missing), &second.observations).len(),
        1
    );
    Ok(())
}

#[test]
fn unused_is_read_only_and_excludes_aliases_and_audio_companions() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    fs::create_dir_all(root.join("assets/nested"))?;
    fs::create_dir(root.join("Collected-0001"))?;
    let paths = [
        "assets/line.wav",
        "assets/line.timing.json",
        "assets/nested/a.png",
        "assets/nested/spare.PNG",
        "Collected-0001/spare.mp3",
        "unrelated.png",
    ];
    for raw in paths {
        fs::write(root.join(raw), b"unchanged")?;
    }
    let p = json!({"audioPath":"assets/line.wav","url":"./assets/nested/a.png"});
    let result = observe(&p, root)?;
    assert!(result.warning.is_none());
    assert_eq!(
        result
            .unused
            .iter()
            .map(|r| r.raw.as_str())
            .collect::<Vec<_>>(),
        ["Collected-0001/spare.mp3", "assets/nested/spare.PNG"]
    );
    for raw in paths {
        assert_eq!(fs::read(root.join(raw))?, b"unchanged");
    }
    Ok(())
}

#[test]
fn type_filter_uses_case_insensitive_suffixes() {
    use audit::Kind;
    for (raw, kind) in [
        ("a.PNG", Kind::Image),
        ("line.WaV", Kind::Audio),
        ("a.MOV", Kind::Video),
        ("a.TIMING.JSON", Kind::Timing),
        ("other.json", Kind::Other),
    ] {
        let path = Path::new(raw);
        assert!(Kind::All.matches(path));
        assert!(kind.matches(path));
        assert_eq!(
            Kind::FILTERS
                .into_iter()
                .filter(|k| k.matches(path))
                .count(),
            2
        );
    }
}
