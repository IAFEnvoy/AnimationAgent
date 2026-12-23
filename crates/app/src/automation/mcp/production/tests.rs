use super::*;

fn plan(s: &V) -> V {
    json!({"scene":s["id"],"revision":version(s),"scope":{"title":true},
        "steps":[{"kind":"commands","commands":[{"op":"title","text":"updated"}]}]})
}

#[test]
fn production_project_batch_is_atomic_and_revision_bound() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("demo.aaproj");
    create(&path)?;
    let p = load(&path)?;
    let mut args = json!({"project_revision":tracks::project_revision(&p),"plans":scenes(&p).map(plan).collect::<Vec<_>>()});
    let preview = invoke(&path, false, "preview_project_batch", &args)?;
    assert_eq!(preview["committed"], false);
    assert_eq!(load(&path)?, p);
    args["preview_id"] = preview["preview_id"].clone();
    let mut bad = args.clone();
    bad["plans"][1]["scope"]["title"] = json!(false);
    assert!(invoke(&path, false, "apply_project_batch", &bad).is_err());
    bad.as_object_mut().unwrap().remove("preview_id");
    assert!(invoke(&path, false, "preview_project_batch", &bad).is_err());
    assert_eq!(load(&path)?, p);
    let result = invoke(&path, false, "apply_project_batch", &args)?;
    let after = load(&path)?;
    assert_eq!(result["project_revision"], tracks::project_revision(&after));
    assert!(scenes(&after).all(|s| s["title"] == "updated"));
    assert!(invoke(&path, false, "apply_project_batch", &args).is_err());
    Ok(())
}

#[test]
fn production_timeline_and_tasks_are_scoped() -> Result<()> {
    let mut s = blank("a", "A");
    s["script"] = json!([{"type":"action","id":"b","duration":500,"actions":[{"slotIndex":5}]},
        {"type":"narration","id":"line","text":"待配音","actions":[],"ttsConfig":{"duration":500}}]);
    let args = json!({"scene":"a","revision":version(&s)});
    let timing = diagnose(&s, &args)?;
    assert_eq!(timing["blocks"][1]["start_ms"], 500.);
    assert_eq!(timing["warnings"], 2);
    let checklist = report(&s, &args, None)?;
    assert_eq!(checklist["project_checks"], false);
    assert!(
        arr(&checklist, "tasks")
            .iter()
            .any(|t| t["code"] == "missing_voice")
    );
    assert!(diagnose(&s, &json!({"scene":"b","revision":version(&s)})).is_err());
    for name in [
        "diagnose_project",
        "preview_project_batch",
        "apply_project_batch",
        "render_self_check",
    ] {
        assert!(scoped(&s, name, &args).is_err());
        assert!(!agent_tools().iter().any(|spec| spec["name"] == name));
    }
    Ok(())
}

#[test]
fn production_mixed_batch_enforces_scope_and_receipt() -> Result<()> {
    let mut s = blank("a", "A");
    s["setup"]["objects"] = json!([{"id":"actor","type":"prop","animations":{"walk":{"tracks":[{"trackType":"transform","duration":1000,"keyframes":[{"time":0,"x":0}]}]}}}]);
    s["script"] = json!([{"id":"b","type":"narration","text":"before","actions":[]}]);
    let mut args = plan(&s);
    args["scope"] = json!({"title":true,"objects":["actor"],"blocks":["b"]});
    args["steps"][0]["commands"]
        .as_array_mut()
        .unwrap()
        .push(json!({"op":"text","id":"b","text":"after"}));
    args["steps"].as_array_mut().unwrap().push(json!({"kind":"tracks","object":"actor","animation":"walk","edits":[{"op":"retime","index":0,"duration_ms":750}]}));
    for field in ["objects", "blocks", "title"] {
        let mut bad = args.clone();
        bad["scope"].as_object_mut().unwrap().remove(field);
        assert!(scoped(&s, "preview_scene_batch", &bad).is_err());
    }
    let Outcome::Read(preview) = scoped(&s, "preview_scene_batch", &args)? else {
        panic!()
    };
    args["preview_id"] = preview["preview_id"].clone();
    let Outcome::Write(after) = scoped(&s, "apply_scene_batch", &args)? else {
        panic!()
    };
    assert_eq!(after["script"][0]["text"], "after");
    assert_eq!(
        after["setup"]["objects"][0]["animations"]["walk"]["tracks"][0]["duration"].as_f64(),
        Some(750.)
    );
    assert!(scoped(&after, "apply_scene_batch", &args).is_err());
    args["steps"][0]["commands"][0]["text"] = json!("changed");
    assert!(scoped(&s, "apply_scene_batch", &args).is_err());
    Ok(())
}

#[test]
fn production_project_pages_are_revision_bound() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let mut p = json!({"episodes":[{"id":"ep","scenes":[blank("a","A"),blank("b","B")]}]});
    let first = project(&p, root, &json!({"limit":1}))?;
    assert_eq!(first["next_offset"], 1);
    assert_eq!(first["scenes"][0]["project_checks"], true);
    let page = json!({"offset":1,"project_revision":first["project_revision"]});
    assert_eq!(project(&p, root, &page)?["scenes"][0]["scene"], "b");
    p["episodes"][0]["scenes"][1]["id"] = json!("a");
    assert!(project(&p, root, &page).is_err());
    assert_eq!(project(&p, root, &json!({}))?["page_errors"], 2);
    Ok(())
}

#[test]
fn production_time_range_fails_closed() -> Result<()> {
    let mut s = blank("a", "A");
    s["script"] = json!([{"id":"intro","type":"action","duration":500,"actions":[]},{"id":"b","type":"narration","text":"早安","actions":[]}]);
    let end = length(&s);
    let mut args = json!({"scene":"a","revision":version(&s),"scope":{"title":true,"blocks":["b"],"time_range":{"start_ms":500,"end_ms":end}},"steps":[{"kind":"commands","commands":[{"op":"text","id":"b","text":"晚安"}]}]});
    let preview = |a: &V| scoped(&s, "preview_scene_batch", a);
    let Outcome::Read(diff) = preview(&args)? else {
        panic!()
    };
    let mut write = args.clone();
    write["preview_id"] = diff["preview_id"].clone();
    assert!(matches!(
        scoped(&s, "apply_scene_batch", &write)?,
        Outcome::Write(_)
    ));
    for range in [
        V::Null,
        json!({"start_ms":0}),
        json!({"start_ms":501,"end_ms":end}),
        json!({"start_ms":500,"end_ms":end-1.}),
        json!({"start_ms":0,"end_ms":end+1.}),
        json!({"start_ms":-1,"end_ms":end}),
        json!({"start_ms":500,"end_ms":500}),
    ] {
        let mut bad = args.clone();
        bad["scope"]["time_range"] = range;
        assert!(preview(&bad).is_err());
    }
    for step in [
        json!({"kind":"commands","commands":[{"op":"title","text":"other"}]}),
        json!({"kind":"video","edits":[]}),
        json!({"kind":"tracks","object":"o","animation":"a","edits":[]}),
        json!({"kind":"commands","commands":[{"op":"text","id":"b","text":"这是一条更长的台词，改变时长"}]}),
    ] {
        args["steps"][0] = step;
        assert!(preview(&args).is_err());
    }
    Ok(())
}
