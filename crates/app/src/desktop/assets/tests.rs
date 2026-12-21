use super::*;
use std::fs;

#[test]
fn tags_merge_and_search_filters_sort() {
    assert_eq!(
        parse_tags([" A, b，夜 ", "a、B\n昼", " "]),
        ["A", "b", "夜", "昼"]
    );
    let still = json!({"id":"s","name":"背景","tags":["夜"],"createdAt":1});
    let moving = json!({"id":"m","gender":"female","speakingFrames":[{"url":"1"}],"createdAt":2});
    assert!(visible(
        &still,
        "夜",
        &Filters {
            format: 1,
            gender: 3,
            oldest: false
        },
        true
    ));
    assert!(!visible(
        &still,
        "夜",
        &Filters {
            format: 2,
            ..Default::default()
        },
        true
    ));
    assert!(visible(
        &moving,
        "",
        &Filters {
            format: 2,
            gender: 2,
            oldest: false
        },
        true
    ));
    let mut items = [&still, &moving];
    sort_items(&mut items, false);
    assert_eq!(items, [&moving, &still]);
    sort_items(&mut items, true);
    assert_eq!(items, [&still, &moving]);
}

#[test]
fn directory_import_plans_and_commits_static_sequence_and_expression() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input");
    let seq = input.join("motion");
    fs::create_dir_all(seq.join("ignored"))?;
    let img = image::RgbaImage::from_pixel(3, 2, image::Rgba([3, 9, 27, 255]));
    for path in [
        input.join("still.png"),
        seq.join("02.PNG"),
        seq.join("01.png"),
        seq.join("ignored/nested.png"),
    ] {
        img.save_with_format(path, image::ImageFormat::Png)?;
    }
    fs::write(input.join("ignore.txt"), "not media")?;
    let rows = batch::scan(&input, batch::Kind::Background)?;
    assert_eq!(rows.len(), 2);
    let sequence = rows.iter().find(|r| r.files.len() == 2).unwrap();
    let still = rows.iter().find(|r| r.files.len() == 1).unwrap();
    assert!(sequence.files[0].ends_with("01.png"));
    assert!(sequence.files[1].ends_with("02.PNG"));
    let mut doc = Document::default();
    doc.path = temp.path().join("project.aaproj");
    doc.p = json!({"assets":{},"expressions":{}});
    let common = json!({"tags":["夜"],"gender":"female","blendMode":"multiply"});
    batch::import_row(&mut doc, batch::Kind::Background, still, &common, 1)?;
    batch::import_row(&mut doc, batch::Kind::Prop, sequence, &common, 1)?;
    batch::import_row(&mut doc, batch::Kind::Expression, sequence, &common, 99)?;
    assert_eq!(doc.p["assets"]["backgrounds"][0]["type"], "static");
    let prop = &doc.p["assets"]["props"][0];
    assert_eq!(prop["type"], "animation");
    assert_eq!(prop["aaSize"], json!([3, 2]));
    assert_eq!(prop["url"], prop["frames"][0]["url"]);
    let exp = entries(&doc.p, "expressions")[0];
    assert_eq!(exp["gender"], "female");
    assert_eq!(exp["blendMode"], "multiply");
    assert_eq!(exp["tags"], json!(["夜"]));
    assert_eq!(exp["defaultFrame"], exp["speakingFrames"][1]);
    assert!(crate::render::resolve(doc.root(), pictures::cover(exp, true))?.is_file());
    Ok(())
}

fn wav(seconds: u32) -> Vec<u8> {
    let rate = 8000_u32;
    let bytes = seconds * rate * 2;
    let mut wav = b"RIFF".to_vec();
    wav.extend((bytes + 36).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(rate.to_le_bytes());
    wav.extend((rate * 2).to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(bytes.to_le_bytes());
    wav.resize(wav.len() + bytes as usize, 0);
    wav
}

#[test]
fn audio_duration_boundary_and_manual_override() -> Result<()> {
    assert_eq!(batch::audio_type(20_000.), "sfx");
    assert_eq!(batch::audio_type(20_000.01), "bgm");
    let temp = tempfile::tempdir()?;
    let file = temp.path().join("cue.wav");
    fs::write(&file, wav(21))?;
    let ms = batch::duration_ms(&file)?;
    assert!((ms - 21_000.).abs() < 100.);
    let mut rows = batch::scan(temp.path(), batch::Kind::Audio)?;
    assert_eq!(rows.len(), 1);
    rows[0].meta["durationMs"] = json!(ms);
    rows[0].meta["type"] = json!("sfx");
    let mut doc = Document::default();
    doc.path = temp.path().join("project.aaproj");
    doc.p = json!({"assets":{}});
    batch::import_row(
        &mut doc,
        batch::Kind::Audio,
        &rows[0],
        &json!({"tags":["cue"]}),
        1,
    )?;
    assert_eq!(doc.p["assets"]["sounds"][0]["tags"], json!(["cue"]));
    assert_eq!(doc.p["assets"]["sounds"][0]["durationMs"], json!(ms));
    rows[0].meta["type"] = json!("bgm");
    batch::import_row(
        &mut doc,
        batch::Kind::Audio,
        &rows[0],
        &json!({"tags":[]}),
        1,
    )?;
    assert_eq!(doc.p["assets"]["musics"][0]["type"], "bgm");
    Ok(())
}

#[test]
fn independent_cover_and_playback_match_renderer() {
    let mut asset = json!({"id":"a","type":"animation","frames":[{"url":"1"},{"url":"2"}],"fps":10,"loop":true});
    pictures::set_still(&mut asset, false, None, "cover.png");
    let object = json!({"type":"prop","refId":"a"});
    let project = json!({"assets":{"props":[asset]}});
    let asset = &project["assets"]["props"][0];
    let frame = |setup, time| Frame {
        setup,
        time,
        camera: V::Null,
        objects: vec![],
        subtitle: String::new(),
        subtitle_style: V::Null,
    };
    assert_eq!(pictures::preview_url(asset, false, None), "cover.png");
    assert_eq!(
        crate::render::source(&project, &object, &frame(true, 999.)),
        "cover.png"
    );
    for (time, expected) in [(0., "1"), (100., "2"), (200., "1")] {
        assert_eq!(pictures::preview_url(asset, false, Some(time)), expected);
        assert_eq!(
            crate::render::source(&project, &object, &frame(false, time)),
            expected
        );
    }
    let mut item = asset.clone();
    item["loop"] = json!(false);
    assert_eq!(pictures::preview_url(&item, false, Some(300.)), "2");
    pictures::set_still(&mut item, false, Some(1), "2");
    assert_eq!(pictures::preview_url(&item, false, None), "2");
    assert!(item.get("stillFrameCustomUrl").is_none());
}

#[test]
fn bulk_removal_keeps_references_and_repairs_current_material() {
    let mut project = json!({"assets":{"props":[{"id":"used","name":"ref"},{"id":"free","name":"unused"}]},"sceneTemplates":[{"objects":[{"refId":"used"}]}]});
    let mut checked = BTreeSet::from(["other".into(), "free".into()]);
    let ids = [String::from("used"), String::from("free")];
    invert(&mut checked, &ids);
    assert_eq!(checked, BTreeSet::from(["other".into(), "used".into()]));
    checked.insert("free".into());
    let (count, failures) = delete_items(&mut project, "props", &checked);
    assert_eq!((count, failures.len()), (1, 1));
    assert_eq!(project["assets"]["props"][0]["id"], "used");
    let mut symbol = json!({"currentMaterialId":"free","materials":[{"id":"free"},{"id":"used"}]});
    assert_eq!(
        pictures::remove_materials(&mut symbol, &checked, &BTreeSet::from(["used".into()])),
        (1, 1)
    );
    assert_eq!(symbol["currentMaterialId"], "used");
}

#[test]
fn template_subset_keeps_hierarchy_and_internal_references_then_remaps() {
    let setup = json!({"objects":[
        {"id":"root","type":"composite","renderChain":["child","no"],"childIds":["child","no"]},
        {"id":"child","parentId":"root","refId":"shared","targetIds":["root","no"]},
        {"id":"no","parentId":"root","refId":"excluded"},
        {"id":"discard","refId":"also-excluded"}
    ],"renderChain":["discard","root"]});
    let mut chosen = BTreeSet::new();
    templates::toggle(arr(&setup, "objects"), &mut chosen, "root", true);
    assert_eq!(chosen.len(), 3);
    templates::toggle(arr(&setup, "objects"), &mut chosen, "root", false);
    assert!(chosen.is_empty());
    templates::toggle(arr(&setup, "objects"), &mut chosen, "child", true);
    let draft = templates::subset(&setup, &chosen);
    assert_eq!(draft["renderChain"], json!(["root"]));
    assert_eq!(draft["objects"][0]["renderChain"], json!(["child"]));
    assert_eq!(draft["objects"][1]["targetIds"], json!(["root"]));
    assert!(!draft.to_string().contains("excluded"));
    let mut doc = Document::default();
    doc.p =
        json!({"episodes":[{"scenes":[{"setup":{"objects":[],"renderChain":[]},"script":[]}]}]});
    let before = doc.p.clone();
    let _preview = draft.clone();
    assert_eq!(doc.p, before);
    doc.instantiate(&draft);
    doc.instantiate(&draft);
    assert_eq!(doc.objs().len(), 4);
    let obj = doc.objs();
    for pair in obj.chunks(2) {
        assert_ne!(pair[0]["id"], "root");
        assert_eq!(pair[1]["parentId"], pair[0]["id"]);
        assert_eq!(pair[0]["renderChain"][0], pair[1]["id"]);
        assert_eq!(pair[1]["refId"], "shared");
    }
    assert_ne!(obj[0]["id"], obj[2]["id"]);
}
