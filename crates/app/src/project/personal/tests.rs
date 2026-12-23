use super::*;
use crate::project::{document::Document, editor};
fn sample() -> V {
    json!({"meta":{"name":"片头","version":"2.0.0","fps":30,"resolution":{"w":1280,"h":720}},"assets":{"props":[{"id":"p","name":"道具","url":"a.png","tags":["红"]},{"id":"other","name":"同图","url":"b.png"}]},"expressions":{"face":{"id":"face","name":"笑","defaultFrame":{"url":"b.png"}}},"actors":[{"id":"hero","name":"角色","voice":{"apiKey":"SECRET"},"models":[{"id":"one","characterId":"c"},{"id":"two","characterId":"d"}]}],"compositeCharacters":[{"id":"c","name":"一阶段","rootCompositeId":"root","objects":[{"id":"root","type":"group"},{"id":"a","parentId":"root","refId":"p","type":"prop"}]},{"id":"d","rootCompositeId":"group","objects":[{"id":"group","type":"group"},{"id":"b","parentId":"group","refId":"face","type":"expression"}]}],"sceneTemplates":[{"id":"t","name":"布景","objects":[{"id":"o","refId":"p","type":"prop"}],"camera":{"zoom":2}}],"episodes":[{"id":"ep","scenes":[{"id":"scene","setup":{"camera":{"zoom":2},"objects":[{"id":"o","type":"prop","refId":"p"}]},"script":[{"text":"SECRET","audioPath":"missing.wav"}]}]}]})
}
fn setup() -> Result<(tempfile::TempDir, Store)> {
    let dir = tempfile::tempdir()?;
    for s in ["a.png", "b.png"] {
        image::RgbaImage::new(2, 2).save(dir.path().join(s))?;
    }
    let store = Store::open(&dir.path().join("library"))?;
    Ok((dir, store))
}
#[test]
fn independent_versions_and_dedup() -> Result<()> {
    let (dir, mut db) = setup()?;
    let base = dir.path();
    let p = sample();
    let plan = db.prepare(capture(&p, "props", "p")?, base)?;
    drop(plan);
    assert!(db.list("", "", 0)?.is_empty());
    let id = db.publish(db.prepare(capture(&p, "props", "p")?, base)?, None)?;
    let plan = db.prepare(capture(&p, "props", "other")?, base)?;
    assert_eq!(plan.added, 0);
    db.publish(plan, Some((&id, 1)))?;
    assert!(
        db.publish(
            db.prepare(capture(&p, "props", "p")?, base)?,
            Some((&id, 1))
        )
        .is_err()
    );
    assert_eq!(db.get(&id, 1)?["title"], "道具");
    db.flag(&id, "favorite")?;
    assert_eq!(db.list("同图", "favorites", 0)?.len(), 1);
    db.flag(&id, "used")?;
    assert_eq!(db.list("", "recent", 0)?.len(), 1);
    db.flag(&id, "trash")?;
    assert!(db.get(&id, 1).is_err());
    db.flag(&id, "trash")?;
    let mut next = p.clone();
    let item = db.import(db.get(&id, 1)?, base, &mut next)?;
    assert_ne!(item["id"], "p");
    drop(db);
    fs::remove_file(base.join("a.png"))?;
    fs::remove_dir_all(base.join("library"))?;
    assert_eq!(
        image::image_dimensions(base.join(st(&item, "url")))?,
        (2, 2)
    );
    Ok(())
}
#[test]
fn actor_graph_history_and_templates() -> Result<()> {
    let (dir, mut db) = setup()?;
    let base = dir.path();
    let p = sample();
    let path = base.join("test.aaproj");
    editor::create(&path)?;
    let mut d = Document::open(&path)?;
    let id = db.publish(db.prepare(capture(&p, "actors", "hero")?, base)?, None)?;
    let m = db.get(&id, 1)?;
    assert!(!m.to_string().contains("SECRET"));
    assert_eq!(arr(&m["data"], "entries").len(), 5);
    for _ in 0..2 {
        let actor = db.import(m.clone(), base, &mut d.p)?;
        d.cast_model(st(&actor, "id"), "one")?;
        d.cast_model(st(&actor, "id"), "two")?;
        d.save()?;
    }
    assert_eq!(arr(&d.p, "actors").len(), 2);
    d.history(false)?;
    assert_eq!(arr(&d.p, "actors").len(), 1);
    d.history(true)?;
    assert_eq!(arr(&Document::open(&path)?.p, "actors").len(), 2);
    let t = db.publish(db.prepare(capture(&p, "project", "")?, base)?, None)?;
    let m = db.get(&t, 1)?;
    assert!(!m.to_string().contains("SECRET"));
    for name in ["first", "second"] {
        let target = sub(base, name)?;
        let mut dest = V::Null;
        db.import(m.clone(), &target, &mut dest)?;
        assert_eq!(
            dest["episodes"][0]["scenes"][0]["setup"]["camera"]["zoom"],
            2
        );
        let out = target.join("new.aaproj");
        package::write(&out, &dest, None, false)?;
        assert!(Document::open(&out)?.warnings.is_empty());
        let packed = target.join("copy.aapack");
        crate::project::share::Plan::new(&out, None)?.write(&packed)?;
        let unpacked = crate::project::share::unpack(&packed, &target.join("clean"), None)?;
        let reopened = Document::open(&unpacked)?;
        assert!(reopened.warnings.is_empty());
        assert!(!reopened.p.to_string().contains("SECRET"));
    }
    Ok(())
}
#[test]
fn missing_or_changed_does_not_publish() -> Result<()> {
    let (dir, mut db) = setup()?;
    let mut p = sample();
    p["actors"][0]["models"][0]["characterId"] = json!("missing");
    assert!(capture(&p, "actors", "hero").is_err());
    let plan = db.prepare(capture(&p, "props", "p")?, dir.path())?;
    fs::write(dir.path().join("a.png"), b"changed")?;
    assert!(db.publish(plan, None).is_err());
    assert!(db.list("", "", 0)?.is_empty());
    Ok(())
}
#[test]
fn large_catalog_pages() -> Result<()> {
    let (_dir, db) = setup()?;
    db.db.execute_batch("WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<10000) INSERT INTO item(id,kind,title,tags,v) SELECT x,'props','角色'||x,'',1 FROM n")?;
    let t = std::time::Instant::now();
    assert_eq!(db.list("", "", 0)?.len(), 50);
    let first = t.elapsed();
    assert_eq!(db.list("角色9999", "", 0)?.len(), 1);
    let search = t.elapsed() - first;
    assert_eq!(db.list("", "", 9950)?.len(), 50);
    println!(
        "10000 rows: first {first:?}, search {search:?}, last {:?}",
        t.elapsed() - first - search
    );
    Ok(())
}
#[test]
fn scene_instances_and_audio_sidecars() -> Result<()> {
    let (dir, mut db) = setup()?;
    let base = dir.path();
    let mut p = sample();
    p["sceneTemplates"][0]["objects"] = json!([{"id":"g","type":"group"},{"id":"mask","type":"prop","refId":"p","parentId":"g"},{"id":"object","refId":"p","type":"prop","parentId":"g","maskId":"mask"}]);
    let id = db.publish(db.prepare(capture(&p, "sceneTemplates", "t")?, base)?, None)?;
    let mut d = Document::default();
    d.p = p.clone();
    let item = db.import(db.get(&id, 1)?, base, &mut d.p)?;
    d.instantiate(&item);
    d.instantiate(&item);
    let masked: Vec<_> = d
        .objs()
        .iter()
        .filter(|o| o["maskId"].is_string())
        .collect();
    assert_eq!(masked.len(), 2);
    assert_ne!(masked[0]["maskId"], masked[1]["maskId"]);
    for o in masked {
        assert!(
            d.objs()
                .iter()
                .any(|m| m["id"] == o["maskId"] && m["parentId"] == o["parentId"])
        );
    }
    fs::write(base.join("voice.wav"), b"audio")?;
    fs::write(base.join("voice.timing.json"), b"[]")?;
    p["assets"]["sounds"] = json!([{"id":"a","name":"音效","url":"voice.wav"}]);
    let id = db.publish(db.prepare(capture(&p, "sounds", "a")?, base)?, None)?;
    let m = db.get(&id, 1)?;
    let sound = db.import(m.clone(), base, &mut p)?;
    assert!(
        base.join(package::side(st(&sound, "url")).unwrap())
            .is_file()
    );
    let fp = m["files"].as_object().unwrap().values().next().unwrap();
    fs::write(db.blob(st(fp, "sha256"))?, b"corrupt")?;
    let old = p.clone();
    assert!(db.import(m, base, &mut p).is_err());
    assert_eq!(old, p);
    Ok(())
}
#[test]
fn version_replacement_roundtrips_as_one_edit() -> Result<()> {
    let (dir, mut db) = setup()?;
    let base = dir.path();
    let path = base.join("update.aaproj");
    editor::create(&path)?;
    let mut d = Document::open(&path)?;
    let mut p = sample();
    let id = db.publish(db.prepare(capture(&p, "actors", "hero")?, base)?, None)?;
    let initial = db.import(db.get(&id, 1)?, base, &mut d.p)?;
    d.save()?;
    p["actors"][0]["name"] = json!("第二季");
    p["assets"]["props"][0]["name"] = json!("新道具");
    db.publish(
        db.prepare(capture(&p, "actors", "hero")?, base)?,
        Some((&id, 1)),
    )?;
    let new = db.get(&id, 2)?;
    let plans = update::targets(&d.p, &new);
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].conflicts, 0);
    db.update(new, base, &mut d.p, &plans[0], false)?;
    d.save()?;
    assert_eq!(d.p["actors"][0]["id"], initial["id"]);
    assert_eq!(d.p["actors"][0]["name"], "第二季");
    assert_eq!(arr(&d.p["assets"], "props").len(), 1);
    assert_eq!(d.p["assets"]["props"][0]["name"], "新道具");
    d.history(false)?;
    assert_eq!(d.p["actors"][0]["name"], "角色");
    assert_eq!(d.p["assets"]["props"][0]["name"], "道具");
    d.history(true)?;
    assert_eq!(Document::open(&path)?.p["actors"][0]["name"], "第二季");
    Ok(())
}

#[test]
fn ten_thousand_virtual_rows_filter_and_boundary_windows() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Store::open(dir.path())?;
    db.db.execute_batch("WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<10000)
        INSERT INTO item(id,kind,title,tags,v,fav,used,trash) SELECT printf('id%d',n),'props',printf('道具%05d',n),CASE WHEN n%5=0 THEN '星光' ELSE '' END,1,n%2,n,0 FROM seq;
        INSERT INTO cover(id,hash) VALUES('id10000','bad');")?;
    assert_eq!(db.count("", "")?, 10000);
    assert_eq!(db.count("星光", "favorites")?, 1000);
    assert_eq!(db.count("", "trash")?, 0);
    assert_eq!(db.list("", "", 0)?.len(), 50);
    for offset in [0, 1, 49, 50, 1024, 5000, 9900, 9999, 10000] {
        let rows = db.window("", "", offset, 128)?;
        assert_eq!(rows.len(), 128.min(10000 - offset));
        for (i, row) in rows.iter().enumerate() {
            assert_eq!(row["id"], format!("id{}", 10000 - offset - i));
        }
        assert!(db.covers(&rows)?.is_empty());
    }
    assert!(!dir.path().join("blobs").exists());
    assert!(db.window("", "", 0, 10000).is_err());
    db.flag("id10000", "trash")?;
    assert_eq!(db.window("", "recent", 0, 1)?[0]["id"], "id9999");
    assert_eq!(db.count("", "trash")?, 1);
    Ok(())
}

#[test]
fn expanded_layer_update_opt_in_preserves_stage_overrides_and_supports_undo() -> Result<()> {
    let (dir, mut db) = setup()?;
    let base = dir.path();
    let mut source = sample();
    source["compositeCharacters"][0]["objects"][0]["type"] = json!("composite");
    source["compositeCharacters"][0]["objects"][1] =
        json!({"id":"a","parentId":"root","type":"prop","refId":"p","width":20,"height":30,"x":3});
    let id = db.publish(db.prepare(capture(&source, "actors", "hero")?, base)?, None)?;
    let path = base.join("stage.aaproj");
    editor::create(&path)?;
    let mut d = Document::open(&path)?;
    let actor = db.import(db.get(&id, 1)?, base, &mut d.p)?;
    d.cast_model(st(&actor, "id"), "one")?;
    let i = d
        .objs()
        .iter()
        .position(|o| o["aaTemplateLayer"] == "a")
        .unwrap();
    let instance = &mut d.scene_mut()["setup"]["objects"][i];
    instance["height"] = json!(75);
    instance["x"] = json!(100);
    let instance_id = instance["id"].clone();
    d.save()?;
    let layer = &mut source["compositeCharacters"][0]["objects"][1];
    layer["width"] = json!(44);
    layer["height"] = json!(55);
    layer["x"] = json!(6);
    db.publish(
        db.prepare(capture(&source, "actors", "hero")?, base)?,
        Some((&id, 1)),
    )?;
    let m = db.get(&id, 2)?;
    let mut target = update::targets(&d.p, &m).remove(0);
    assert!(target.can_merge && !target.merge_layers);
    assert!(target.summary.contains("保留本地 1 项"));
    let mut untouched = d.p.clone();
    db.update(m.clone(), base, &mut untouched, &target, false)?;
    assert_eq!(
        untouched["episodes"][0]["scenes"][0]["setup"]["objects"][i]["width"],
        20
    );
    target.merge_layers = true;
    db.update(m, base, &mut d.p, &target, false)?;
    assert_eq!(d.objs()[i]["id"], instance_id);
    assert_eq!(d.objs()[i]["width"], 44);
    assert_eq!(d.objs()[i]["height"], 75);
    assert_eq!(d.objs()[i]["x"], 100);
    d.save()?;
    d.history(false)?;
    assert_eq!(d.objs()[i]["width"], 20);
    Ok(())
}
