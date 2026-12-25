use super::*;
use serde_json::json;

fn write(root: &Path, path: &str) -> Result<PathBuf> {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(&path, b"placeholder media")?;
    Ok(path)
}

#[test]
fn preview_prefers_longer_suffix_and_updates_only_media_pointers() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    write(root, "new/alt/Face.PNG")?;
    let path = write(root, "new/cast/Face.PNG")?;
    let mut p = json!({"assets":{"face/~name":{"url":"old/cast/face.png","frames":[{"url":"old/cast/face.png"}],"name":"old/cast/face.png"}},"ignored":{"url":"data:image/png;base64,aa"}});
    let old = p.clone();
    let problems = inspect(&p, root)?;
    assert_eq!(problems.len(), 1);
    assert!(problems[0].missing);
    assert_eq!(
        problems[0].locations,
        [
            "/assets/face~1~0name/frames/0/url",
            "/assets/face~1~0name/url"
        ]
    );
    let plan = Plan::build(&p, root, &root.join("new"))?;
    let Match::Ready(candidate) = &plan.rows[0].matched else {
        panic!("{:?}", plan.rows)
    };
    assert_eq!(candidate.url, "new/cast/Face.PNG");
    assert_eq!(old, p);
    assert_eq!(
        plan.apply(&mut p, root, &BTreeSet::from(["old/cast/face.png".into()]))?,
        2
    );
    assert_eq!(
        p.pointer("/assets/face~1~0name/url").unwrap(),
        &candidate.url
    );
    assert_eq!(
        p.pointer("/assets/face~1~0name/name").unwrap(),
        "old/cast/face.png"
    );
    assert_eq!(fs::read(path)?, b"placeholder media");
    assert!(inspect(&p, root)?.is_empty());
    Ok(())
}

#[test]
fn rejects_ambiguity_many_to_one_and_already_referenced_target() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    for path in [
        "new/a/ambig.png",
        "new/b/ambig.png",
        "new/shared.png",
        "new/occupied.png",
    ] {
        write(root, path)?;
    }
    let p = json!({"files":[{"url":"lost/ambig.png"},{"url":"lost/a/shared.png"},{"url":"lost/b/shared.png"},{"url":"lost/occupied.png"},{"url":"new/occupied.png"},{"url":"https://example.invalid/shared.png"},{"url":"no-match.png"}]});
    let plan = Plan::build(&p, root, &root.join("new"))?;
    let state = |raw| {
        &plan
            .rows
            .iter()
            .find(|r| r.problem.raw == raw)
            .unwrap()
            .matched
    };
    assert!(matches!(state("lost/ambig.png"), Match::Ambiguous(a) if a.len() == 2));
    for path in [
        "lost/a/shared.png",
        "lost/b/shared.png",
        "lost/occupied.png",
    ] {
        assert!(matches!(state(path), Match::Conflict(_)));
    }
    assert!(matches!(
        state("https://example.invalid/shared.png"),
        Match::Unavailable
    ));
    assert!(matches!(state("no-match.png"), Match::NoMatch));
    Ok(())
}

#[test]
fn confirm_is_atomic_when_references_or_candidates_change() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    write(root, "new/a.png")?;
    let candidate = write(root, "new/b.png")?;
    let mut p = json!({"a":{"url":"a.png"},"b":{"url":"b.png"},"title":"unchanged"});
    let plan = Plan::build(&p, root, &root.join("new"))?;
    let chosen = BTreeSet::from(["a.png".into(), "b.png".into()]);
    let initial = p.clone();
    p["added"] = json!({"url":"b.png"});
    let current = p.clone();
    assert!(plan.apply(&mut p, root, &chosen).is_err());
    assert_eq!(p, current);
    p = initial.clone();
    fs::write(candidate, b"different length")?;
    assert!(plan.apply(&mut p, root, &chosen).is_err());
    assert_eq!(p, initial);
    let plan = Plan::build(&p, root, &root.join("new"))?;
    write(root, "new/other/b.png")?;
    assert!(plan.apply(&mut p, root, &chosen).is_err());
    assert_eq!(p, initial);
    let count = plan.apply(&mut p, root, &BTreeSet::from(["a.png".into()]))?;
    assert_eq!(count, 1);
    assert_eq!(p["b"], initial["b"]);
    Ok(())
}

#[test]
fn a_restored_source_and_a_candidate_claimed_after_preview_are_not_rewritten() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let path = write(root, "new/asset.png")?;
    let mut project = json!({"a":{"url":"old/asset.png"}});
    let plan = Plan::build(&project, root, &root.join("new"))?;
    let chosen = BTreeSet::from(["old/asset.png".into()]);
    project["claimed"] = json!({"url":"new/asset.png"});
    assert!(plan.apply(&mut project, root, &chosen).is_err());
    assert_eq!(project["a"]["url"], "old/asset.png");
    project.as_object_mut().unwrap().remove("claimed");
    let restored = write(root, "old/asset.png")?;
    assert!(plan.apply(&mut project, root, &chosen).is_err());
    assert_eq!(project["a"]["url"], "old/asset.png");
    assert_eq!(fs::read(path)?, fs::read(restored)?);
    Ok(())
}

#[test]
fn matches_legacy_separators_and_protects_implicit_audio_companions() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    write(root, "new/right/face.png")?;
    write(root, "new/wrong/face.png")?;
    write(root, "new/line.wav")?;
    write(root, "new/line.timing.json")?;
    let project = json!({"a":{"url":r"old\right\face.png"},"b":{"audioPath":"new/line.wav"},"c":{"timingAudioPath":"old/line.timing.json"}});
    let plan = Plan::build(&project, root, &root.join("new"))?;
    assert!(
        plan.rows.iter().any(
            |row| matches!(&row.matched, Match::Ready(file) if file.url == "new/right/face.png")
        )
    );
    assert!(
        plan.rows
            .iter()
            .any(|row| row.problem.raw == "old/line.timing.json"
                && matches!(row.matched, Match::Conflict(_)))
    );
    Ok(())
}
