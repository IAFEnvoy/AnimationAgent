use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
fn png() -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    RgbaImage::from_pixel(2, 2, image::Rgba([230, 20, 10, 255]))
        .write_to(&mut out, image::ImageFormat::Png)?;
    Ok(out.into_inner())
}
fn animation(u: &str, p: &str) -> V {
    json!({"v":"5.8.0","fr":20,"w":8,"h":8,"ip":0,"op":2,
      "assets":[{"id":"img","w":2,"h":2,"u":u,"p":p,"e":0}],
      "layers":[{"ty":2,"ind":1,"refId":"img","ip":0,"op":2,"ks":{"p":{"a":1,"k":[{"t":0,"s":[1,2]},{"t":1,"s":[4,2]}]}}}]})
}
fn archive(files: &[(&str, &[u8])]) -> Result<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())?;
        zip.write_all(data)?;
    }
    Ok(zip.finish()?.into_inner())
}
fn assert_image(item: &Item) -> Result<()> {
    assert_eq!(item.len(), 2);
    assert_eq!(item.duration(), 100.);
    for (frame, x) in item.frames.iter().zip([1, 4]) {
        let img = image::load_from_memory(&frame.image.bytes)?.into_rgba8();
        assert_eq!(img[(x, 2)].0, [230, 20, 10, 255]);
        assert_eq!(img[(0, 0)][3], 0);
    }
    Ok(())
}
#[test]
fn relative_and_inline_images_follow_keyframes() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("sample.json");
    fs::create_dir(tmp.path().join("images"))?;
    fs::write(tmp.path().join("images/a.png"), png()?)?;
    let mut batch = Batch::default();
    batch.json_asset(&path, &serde_json::to_vec(&animation("images/", "a.png"))?)?;
    let mut embedded = animation(
        "",
        &format!("data:image/png;base64,{}", STANDARD.encode(png()?)),
    );
    embedded["assets"][0]["e"] = json!(1);
    batch.json_asset(&path, &serde_json::to_vec(&embedded)?)?;
    for item in &batch.items {
        assert_image(item)?;
    }
    Ok(())
}
#[test]
fn package_orders_and_preselects_manifest_animation() -> Result<()> {
    let data = serde_json::to_vec(&animation("images/", "a.png"))?;
    let manifest = br#"{"animations":[{"id":"run"},{"id":"idle"}],"initial":{"animation":"idle"}}"#;
    for (a, b, img) in [
        ("a/idle.json", "a/run.json", "i/a.png"),
        (
            "animations/idle.json",
            "animations/run.json",
            "images/a.png",
        ),
    ] {
        let package = archive(&[
            (a, &data),
            (b, &data),
            (img, &png()?),
            ("manifest.json", manifest),
        ])?;
        let mut batch = Batch::default();
        batch.dot_lottie("hero".into(), &package)?;
        assert_eq!(batch.items.len(), 2);
        assert_eq!(batch.items[0].name, "hero / run");
        assert!(!batch.items[0].checked && batch.items[1].checked);
        assert_eq!(batch.selected_count(), 1);
        batch.items[0].checked = true;
        assert_eq!(batch.selected_count(), 2);
        for item in &batch.items {
            assert_image(item)?;
        }
    }
    Ok(())
}
#[test]
fn unsafe_or_missing_resources_are_never_resolved() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    fs::create_dir(tmp.path().join("root"))?;
    fs::write(tmp.path().join("outside.png"), png()?)?;
    let path = tmp.path().join("root/a.json");
    for p in [
        "../outside.png",
        "/tmp/a.png",
        "C:/a.png",
        r"..\a.png",
        r"\\host\a.png",
        "file:///a.png",
        "https://host/a.png",
        "%2e%2e/a.png",
        "NUL.png",
        "x:stream",
        "missing.png",
    ] {
        let bytes = serde_json::to_vec(&animation("", p))?;
        assert!(Batch::default().json_asset(&path, &bytes).is_err(), "{p}");
        let zip = archive(&[("a/test.json", &bytes)])?;
        assert!(Batch::default().dot_lottie("test".into(), &zip).is_err());
    }
    let bytes = serde_json::to_vec(&animation("", "a.png"))?;
    let zip = archive(&[
        ("a/test.json", &bytes),
        ("i/a.png", &png()?),
        ("../escape", b"bad"),
    ])?;
    assert!(Batch::default().dot_lottie("test".into(), &zip).is_err());
    Ok(())
}
#[cfg(unix)]
#[test]
fn local_link_cannot_escape_json_directory() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("root");
    fs::create_dir(&root)?;
    let outside = tmp.path().join("outside.png");
    fs::write(&outside, png()?)?;
    std::os::unix::fs::symlink(outside, root.join("a.png"))?;
    assert!(
        Batch::default()
            .json_asset(
                &root.join("a.json"),
                &serde_json::to_vec(&animation("", "a.png"))?
            )
            .is_err()
    );
    Ok(())
}

#[test]
fn invalid_manifest_and_conflicting_ids_fail_before_rendering() -> Result<()> {
    let data = serde_json::to_vec(&animation("", "a.png"))?;
    let image = png()?;
    for package in [
        archive(&[
            ("a/test.json", &data),
            ("animations/test.json", &data),
            ("i/a.png", &image),
        ])?,
        archive(&[
            ("a/test.json", &data),
            ("i/a.png", &image),
            ("manifest.json", br#"{"animations":[{"id":"missing"}]}"#),
        ])?,
    ] {
        let mut batch = Batch::default();
        assert!(batch.dot_lottie("test".into(), &package).is_err());
        assert!(batch.items.is_empty());
    }
    Ok(())
}
#[test]
fn mixed_layers_respect_stacking_order() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    fs::write(tmp.path().join("a.png"), png()?)?;
    let mut anim = animation("", "a.png");
    let shape = json!({"ty":4,"ind":2,"ip":0,"op":2,"shapes":[{"ty":"gr","it":[
        {"ty":"rc","p":{"a":0,"k":[4,4]},"s":{"a":0,"k":[8,8]},"r":{"a":0,"k":0}},
        {"ty":"fl","c":{"a":0,"k":[0,1,0,1]},"o":{"a":0,"k":100}},
        {"ty":"tr","p":{"a":0,"k":[0,0]},"s":{"a":0,"k":[100,100]}}
    ]}]});
    anim["layers"].as_array_mut().unwrap().push(shape);
    for expected in [[230, 20, 10, 255], [0, 255, 0, 255]] {
        let mut batch = Batch::default();
        batch.json_asset(&tmp.path().join("test.json"), &serde_json::to_vec(&anim)?)?;
        let frame = image::load_from_memory(&batch.items[0].first().bytes)?.into_rgba8();
        assert_eq!(frame[(1, 2)].0, expected);
        anim["layers"].as_array_mut().unwrap().reverse();
    }
    Ok(())
}

fn composite_frames(anim: &V) -> Result<Vec<RgbaImage>> {
    let package = archive(&[
        ("a/test.json", &serde_json::to_vec(anim)?),
        ("i/a.png", &png()?),
    ])?;
    let mut batch = Batch::default();
    batch.dot_lottie("test".into(), &package)?;
    batch.items[0]
        .frames
        .iter()
        .map(|f| Ok(image::load_from_memory(&f.image.bytes)?.into_rgba8()))
        .collect()
}

fn nested() -> V {
    let mut anim = animation("", "a.png");
    let layers = anim["layers"].take();
    anim["assets"].as_array_mut().unwrap().extend([
        json!({"id":"inner","layers":layers}),
        json!({"id":"outer","layers":[{"ty":0,"ind":1,"refId":"inner","w":5,"h":5,"ip":0,"op":2,
            "ks":{"p":{"a":0,"k":[1,0]}}}]}),
    ]);
    anim["layers"] = json!([{"ty":0,"ind":1,"refId":"outer","parent":2,"ip":1,"op":5,"st":1,"sr":2,
        "ks":{"o":{"a":0,"k":50}}},{"ty":3,"ind":2,"ks":{"p":{"a":0,"k":[1,1]}}}]);
    anim["op"] = json!(6);
    anim
}

#[test]
fn nested_image_comp_local_time_clipping_and_group_opacity() -> Result<()> {
    let mut anim = nested();
    let frames = composite_frames(&anim)?;
    assert!(frames[0].pixels().all(|p| p[3] == 0));
    assert!(frames[5].pixels().all(|p| p[3] == 0));
    for (i, x) in [(1, 3), (3, 6), (4, 6)] {
        let p = frames[i][(x, 3)];
        assert!((126..=129).contains(&p[3]) && p[0] > 225, "{i}: {p:?}");
        assert_eq!(
            frames[i][(7, 3)][3],
            0,
            "inner canvas clips the last column"
        );
    }
    anim["layers"][0]["tm"] = json!({"a":0,"k":0.05});
    let frames = composite_frames(&anim)?;
    assert_eq!(frames[1][(3, 3)][3], 0);
    assert!(frames[1][(6, 3)][3] > 120);
    Ok(())
}

fn left_mask() -> V {
    json!({"mode":"a","inv":false,"o":{"a":0,"k":100},"pt":{"a":0,"k":{
        "i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]],
        "v":[[0,0],[1,0],[1,2],[0,2]],"c":true}}})
}

#[test]
fn image_mask_follows_motion_inversion_subtraction_and_opacity() -> Result<()> {
    let mut anim = animation("", "a.png");
    for (mode, inv, left) in [
        ("a", false, true),
        ("a", true, false),
        ("s", false, false),
        ("i", false, true),
    ] {
        let mut mask = left_mask();
        mask["mode"] = json!(mode);
        mask["inv"] = json!(inv);
        anim["layers"][0]["masksProperties"] = json!([mask]);
        for (frame, x) in composite_frames(&anim)?.iter().zip([1, 4]) {
            assert_eq!(frame[(x, 2)][3], if left { 255 } else { 0 }, "{mode} {inv}");
            assert_eq!(frame[(x + 1, 2)][3], if left { 0 } else { 255 });
        }
    }
    let mut mask = left_mask();
    mask["o"] = json!({"a":1,"k":[{"t":0,"s":[100]},{"t":1,"s":[50]}]});
    anim["layers"][0]["masksProperties"] = json!([mask]);
    let frames = composite_frames(&anim)?;
    assert_eq!(frames[0][(1, 2)][3], 255);
    assert!((126..=129).contains(&frames[1][(4, 2)][3]));
    Ok(())
}

fn green_rect() -> V {
    json!({"ty":4,"ind":7,"ip":0,"op":2,"shapes":[{"ty":"gr","it":[
        {"ty":"rc","p":{"a":0,"k":[1,3]},"s":{"a":0,"k":[2,2]},"r":{"a":0,"k":0}},
        {"ty":"fl","c":{"a":0,"k":[0,1,0,1]},"o":{"a":0,"k":100}},
        {"ty":"tr","p":{"a":0,"k":[0,0]},"s":{"a":0,"k":[100,100]}}
    ]}]})
}

#[test]
fn vector_only_precomp_shadow_scales_in_local_space() -> Result<()> {
    let mut anim = animation("", "a.png");
    anim["assets"] = json!([{"id":"vector","layers":[green_rect()]}]);
    anim["layers"] = json!([{"ty":0,"ind":1,"refId":"vector","w":4,"h":4,
        "ks":{"s":{"a":0,"k":[200,100]},"o":{"a":0,"k":50}},
        "ef":[{"ty":25,"ef":[{"v":{"k":[1,0,0]}},{"v":{"k":255}},
            {"v":{"k":90}},{"v":{"k":1}},{"v":{"k":0}}]}]}]);
    let frames = composite_frames(&anim)?;
    let green = frames[0][(1, 2)];
    assert_eq!(&green.0[..3], &[0, 255, 0]);
    assert!((126..=129).contains(&green[3]));
    let shadow = frames[0][(5, 2)];
    assert_eq!(&shadow.0[..3], &[255, 0, 0]);
    assert!(shadow[3] > 80);
    assert_eq!(frames[0][(7, 2)][3], 0);
    Ok(())
}

#[test]
fn mixed_track_mattes_in_both_directions_and_luma() -> Result<()> {
    let mut anim = animation("", "a.png");
    let mut image = anim["layers"][0].take();
    let mut shape = green_rect();
    shape["td"] = json!(1);
    for (mode, lo, hi, outside) in [
        (1, 255, 255, 0),
        (2, 0, 0, 255),
        (3, 180, 184, 0),
        (4, 71, 75, 255),
    ] {
        image["tt"] = json!(mode);
        image["tp"] = json!(7);
        anim["layers"] = json!([image, shape]);
        let frames = composite_frames(&anim)?;
        assert_eq!(frames[0][(0, 2)][3], 0, "matte source leaked");
        let alpha = frames[0][(1, 2)][3];
        assert!((lo..=hi).contains(&alpha), "mode {mode}: {alpha}");
        assert_eq!(frames[0][(2, 2)][3], outside);
        assert_eq!(frames[1][(4, 2)][3], outside);
    }
    let mut image = animation("", "a.png")["layers"][0].take();
    image["td"] = json!(1);
    let mut target = green_rect();
    target["tt"] = json!(1);
    anim["layers"] = json!([image, target]);
    let frames = composite_frames(&anim)?;
    assert_eq!(frames[0][(1, 2)].0, [0, 255, 0, 255]);
    assert_eq!(frames[0][(0, 2)][3], 0);
    assert!(frames[1].pixels().all(|p| p[3] == 0));
    Ok(())
}

#[test]
fn bad_nested_references_mattes_and_oversized_surfaces_are_rejected() {
    for (key, value) in [
        ("refId", json!("outer")),
        ("refId", json!("missing")),
        ("w", json!(999999)),
        ("sr", json!(0)),
    ] {
        let mut anim = nested();
        anim["assets"][2]["layers"][0][key] = value;
        assert!(composite_frames(&anim).is_err(), "{key}");
    }
    for mode in [1, 5] {
        let mut anim = animation("", "a.png");
        anim["layers"][0]["tt"] = json!(mode);
        assert!(composite_frames(&anim).is_err());
    }
}

#[test]
fn masked_nested_image_with_solid_matte_and_background() -> Result<()> {
    let mut anim = nested();
    anim["assets"][1]["layers"][0]["masksProperties"] = json!([left_mask()]);
    let layers = anim["layers"].as_array_mut().unwrap();
    layers[0]["tt"] = json!(1);
    layers.insert(
        0,
        json!({"ty":1,"ind":9,"sw":5,"sh":8,"sc":"#ffffff","td":1}),
    );
    layers.push(json!({"ty":1,"ind":10,"sw":8,"sh":8,"sc":"#0000ff"}));
    let frames = composite_frames(&anim)?;
    let mixed = frames[1][(3, 3)];
    assert!((110..=120).contains(&mixed[0]) && (125..=140).contains(&mixed[2]));
    assert_eq!(frames[1][(4, 3)].0, [0, 0, 255, 255]);
    assert_eq!(frames[3][(6, 3)].0, [0, 0, 255, 255]);
    Ok(())
}

#[test]
fn chained_mattes_apply_inner_inversion_before_outer_alpha() -> Result<()> {
    let mut anim = animation("", "a.png");
    let mut target = anim["layers"][0].take();
    target["tt"] = json!(1);
    let mut middle = target.clone();
    middle["ind"] = json!(2);
    middle["tt"] = json!(2);
    anim["layers"] = json!([green_rect(), middle, target]);
    let frames = composite_frames(&anim)?;
    assert_eq!([0, 1, 2].map(|x| frames[0][(x, 2)][3]), [0, 0, 255]);
    assert_eq!(frames[1][(4, 2)][3], 255);
    anim["layers"][0]["tt"] = json!(1);
    anim["layers"][0]["tp"] = json!(1);
    assert!(composite_frames(&anim).is_err());
    Ok(())
}

#[test]
fn animated_fill_shadow_blur_and_compatibility_notes() -> Result<()> {
    let mut anim = animation("", "a.png");
    anim["layers"][0]["ef"] = json!([
 {"ty":21,"ef":[{"mn":"ADBE Fill-0002","v":{"a":1,"k":[{"t":0,"s":[0,1,0,1]},{"t":1,"s":[0,0,1,1]}]}},{"mn":"ADBE Fill-0005","v":{"k":0.5}}]},
 {"ty":25,"ef":[{"v":{"k":[1,0,0,1]}},{"v":{"k":255}},{"v":{"k":90}},{"v":{"k":2}},{"v":{"k":0}}]},
 {"ty":29,"en":0,"ef":[{"v":{"k":8}}]}, {"ty":999,"mn":"Other"},{"ty":999,"mn":"Other"}]);
    let frames = composite_frames(&anim)?;
    assert_eq!(frames[0][(1, 2)].0, [0, 255, 0, 128]);
    assert_eq!(frames[1][(4, 2)].0, [0, 0, 255, 128]);
    assert_eq!(frames[0][(3, 2)].0, [255, 0, 0, 128]);
    let mut batch = Batch::default();
    batch.dot_lottie(
        "test".into(),
        &archive(&[
            ("a/test.json", &serde_json::to_vec(&anim)?),
            ("i/a.png", &png()?),
        ])?,
    )?;
    assert_eq!(
        batch.notices.iter().filter(|s| s.contains("Other")).count(),
        1
    );
    anim["layers"][0]["ef"] = json!([{"ty":20,"ef":[{"v":{"k":[0,1,0]}},{"v":{"k":[0,1,0]}}]},{"ty":29,"ef":[{"v":{"k":2}}]}]);
    let frames = composite_frames(&anim)?;
    let pixel = frames[0][(3, 2)];
    assert!(pixel[3] > 0 && pixel[3] < 255);
    assert_eq!(pixel[1], 255);
    Ok(())
}
