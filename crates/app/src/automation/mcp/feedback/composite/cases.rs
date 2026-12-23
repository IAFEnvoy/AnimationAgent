use super::*;

fn fixture() -> V {
    json!({
        "meta":{"fps":25,"resolution":{"w":160,"h":90},"aaSubtitles":{
            "fontSize":80,"color":"#ffff00","background":true,"backgroundColor":"#ff00ff",
            "backgroundOpacity":100,"radius":0
        }},
        "assets":{"props":[{"id":"local","url":"local.png"},
            {"id":"other","url":"../forbidden.png"}]},
        "episodes":[{"scenes":[
            {"id":"selected","setup":{"camera":{"x":0,"y":0,"width":160,"height":90},"objects":[
                {"type":"prop","id":"art","refId":"local","x":0,"y":0,"width":160,"height":90}
            ]},"script":[{"id":"line","type":"narration","text":"Scene subtitle",
                "ttsConfig":{"duration":1000},
                "aaSubtitleCues":[{"text":"Scene subtitle","startMs":100,"endMs":700}]}]},
            {"id":"unselected","setup":{"objects":[{"id":"other","type":"prop","refId":"other","url":"../forbidden.png"}]}}
        ]}]
    })
}

fn args(project: &V, time: V, mode: &str, key: &str) -> V {
    let scene = &project["episodes"][0]["scenes"][0];
    let mut args = json!({"scene":scene["id"],"revision":version(scene),"mode":mode});
    args[key] = time;
    args
}

#[test]
fn schemas_and_grid_are_bounded() {
    assert_eq!(super::super::frame_spec()["name"], FRAME);
    let sheet = super::super::contact_sheet_spec();
    assert_eq!(sheet["name"], SHEET);
    assert_eq!(
        sheet["inputSchema"]["properties"]["times_ms"]["maxItems"],
        MAX_TILES
    );
    for count in 1..=MAX_TILES {
        for (w, h) in [(1, 100), (100, 1), (16, 9), (9, 16)] {
            let project = json!({"meta":{"resolution":{"w":w,"h":h}}});
            let grid = Grid::new(&project, true, count);
            assert!(grid.width <= 1280 && grid.height <= 900);
            for i in 0..count {
                let (x, y) = grid.origin(i);
                assert!(x + grid.tile_w <= grid.width && y + grid.tile_h <= grid.height);
            }
        }
    }
}

#[test]
fn rejects_stale_ambiguous_and_invalid_requests_without_gpu() {
    let mut project = fixture();
    for (name, key, val, mode) in [
        (SHEET, "times_ms", json!([]), "performance"),
        (
            SHEET,
            "times_ms",
            json!(vec![0; MAX_TILES + 1]),
            "performance",
        ),
        (SHEET, "times_ms", json!([0, "300"]), "performance"),
        (SHEET, "times_ms", json!([0, -1]), "performance"),
        (FRAME, "time_ms", json!(1), "setup"),
        (FRAME, "time_ms", json!(1001), "performance"),
        (FRAME, "time_ms", json!(0), "edit"),
        (FRAME, "time_ms", V::Null, "setup"),
    ] {
        assert!(Request::parse(&project, name, &args(&project, val, mode, key)).is_err());
    }
    let mut valid = args(&project, json!(0), "setup", "time_ms");
    assert!(Request::parse(&project, FRAME, &valid).is_ok());
    valid["revision"] = json!("stale");
    assert!(Request::parse(&project, FRAME, &valid).is_err());
    valid = args(&project, json!(0), "setup", "time_ms");
    project["episodes"][0]["scenes"][1]["id"] = valid["scene"].clone();
    assert!(Request::parse(&project, FRAME, &valid).is_err());
}

fn local_guard(root: &Path) -> Result<guard::Guard> {
    guard::Guard::new(root, Instant::now() + Duration::from_secs(30))
}

#[test]
fn blocks_edited_paths_referenced_assets_and_oversized_media() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let mut project = fixture();
    let scene = project["episodes"][0]["scenes"][0].clone();
    for url in [
        "../outside.png",
        "/outside.png",
        r"C:\outside.png",
        "foo/../../outside.png",
        "http://localhost/outside.png",
    ] {
        let mut edited = scene.clone();
        edited["script"][0]["actions"] = json!([{"params":{"url":url}}]);
        assert!(
            local_guard(root)?.scene(&project, &edited, false).is_err(),
            "{url}"
        );
    }
    let mut check = local_guard(root)?;
    check.scene(&project, &scene, true)?;
    let frame = timeline::evaluate_with(root, &project, &scene, 0., true, &Default::default());
    project["assets"]["props"][0]["url"] = json!("../outside.png");
    assert!(
        check
            .frame(&project, &frame)
            .unwrap_err()
            .to_string()
            .contains("相对素材路径")
    );
    project["assets"]["props"][0]["url"] = json!("local.png");
    // A compressed image can be very small on disk while exceeding the allowed dimensions.
    RgbaImage::new(4097, 1).save(root.join("local.png"))?;
    assert!(
        local_guard(root)?
            .frame(&project, &frame)
            .unwrap_err()
            .to_string()
            .contains("解码尺寸")
    );
    Ok(())
}

#[cfg(any(unix, windows))]
#[test]
fn blocks_external_symlink_and_implicit_timing_sidecar() -> Result<()> {
    #[cfg(unix)]
    use std::os::unix::fs::symlink as link;
    #[cfg(windows)]
    use std::os::windows::fs::symlink_file as link;
    let root = tempfile::tempdir()?;
    let outside = tempfile::tempdir()?;
    std::fs::write(outside.path().join("timing.json"), b"{}")?;
    if let Err(e) = link(
        outside.path().join("timing.json"),
        root.path().join("line.timing.json"),
    ) {
        #[cfg(windows)]
        if e.raw_os_error() == Some(1314) {
            eprintln!("Windows symlink creation requires Developer Mode or privilege");
            return Ok(());
        }
        return Err(e.into());
    }
    let mut scene = json!({"script":[{"ttsConfig":{"audioPath":"line.wav"}}]});
    assert!(
        local_guard(root.path())?
            .scene(&V::Null, &scene, false)
            .is_err()
    );
    scene["script"][0]["ttsConfig"]["audioPath"] = json!("line.timing.json");
    assert!(
        local_guard(root.path())?
            .scene(&V::Null, &scene, true)
            .is_err()
    );
    Ok(())
}

fn decode(value: &V) -> Result<RgbaImage> {
    let img = &value["frame_image"];
    assert_eq!(img["mimeType"], "image/png");
    assert_eq!(img["encoding"], "base64");
    let bytes = STANDARD.decode(img["data"].as_str().unwrap())?;
    let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)?.into_rgba8();
    assert_eq!(img["width"], image.width());
    assert_eq!(img["height"], image.height());
    Ok(image)
}

#[test]
fn real_png_uses_local_media_and_subtitles_without_other_scenes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut project = fixture();
    project["meta"]["aaVideo"] = json!({
        "watermark":{"enabled":true,"kind":"image","url":"stamp.png","opacity":100,"size":8},
        "progress":{"enabled":true,"band":20,"fill":"#00ff00","track":"#000000"}
    });
    let root = dir.path();
    let color = Rgba([22, 109, 196, 255]);
    RgbaImage::from_pixel(4, 4, color).save(root.join("local.png"))?;
    let stamp = Rgba([255, 0, 0, 255]);
    RgbaImage::from_pixel(8, 4, stamp).save(root.join("stamp.png"))?;
    let single = super::super::render(
        &project,
        root,
        FRAME,
        &args(&project, json!(0), "setup", "time_ms"),
    )?;
    let frame = decode(&single)?;
    assert_eq!(single["kind"], "composite");
    assert_eq!(
        *frame.get_pixel(frame.width() / 2, frame.height() / 2),
        color
    );
    assert!(!frame.pixels().any(|p| *p == stamp));
    assert_eq!(*frame.get_pixel(10, frame.height() - 1), color);

    let times = json!([350, 0, 350]);
    let check = super::super::render(
        &project,
        root,
        "render_self_check",
        &args(&project, times.clone(), "performance", "times_ms"),
    )?;
    assert_eq!(check["rendered"], true);
    assert_eq!(check["samples"].as_array().unwrap().len(), 3);
    assert_eq!(check["samples"][0], check["samples"][2]);
    assert!(check.get("frame_image").is_none());
    let sheet = super::super::render(
        &project,
        root,
        SHEET,
        &args(&project, times.clone(), "performance", "times_ms"),
    )?;
    let image = decode(&sheet)?;
    let grid = Grid::new(&project, true, 3);
    let tile = |i| {
        let (x, y) = grid.origin(i);
        image::imageops::crop_imm(&image, x, y, grid.tile_w, grid.tile_h).to_image()
    };
    assert_eq!(sheet["kind"], "contact_sheet");
    assert_eq!(sheet["tiles"].as_array().unwrap().len(), 3);
    for i in 0..3 {
        let (x, y) = grid.origin(i);
        assert_eq!(
            sheet["tiles"][i],
            json!({"time_ms":times[i],"x":x,"y":y,"width":grid.tile_w,"height":grid.tile_h})
        );
    }
    let late = tile(0);
    assert_eq!(late, tile(2));
    assert_eq!(*tile(1).get_pixel(grid.tile_w / 2, grid.tile_h / 2), color);
    assert!(
        !tile(1)
            .pixels()
            .any(|p| p[0] > 240 && p[1] < 15 && p[2] > 240)
    );
    assert!(
        late.pixels().any(|p| p[0] > 240 && p[1] < 15 && p[2] > 240),
        "project subtitle background missing"
    );
    assert!(
        late.pixels().any(|p| *p == stamp),
        "image watermark missing"
    );
    assert_eq!(
        *late.get_pixel(10, late.height() - 1),
        Rgba([0, 255, 0, 255])
    );
    assert_eq!(
        *tile(1).get_pixel(10, late.height() - 1),
        Rgba([0, 0, 0, 255])
    );
    assert!(
        late.enumerate_pixels()
            .filter(|(_, _, p)| p[0] > 240 && p[1] < 15 && p[2] > 240)
            .all(|(_, y, _)| y < (late.height() * 4 / 5)),
        "subtitle must not overlap the progress band"
    );
    Ok(())
}

#[test]
fn blocks_external_video_overlay_assets() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut project = fixture();
    project["meta"]["aaVideo"] = json!({
        "watermark":{"enabled":true,"kind":"image","url":"../stamp.png"}
    });
    assert!(local_guard(root.path())?.overlay(&project).is_err());
    project["meta"]["aaVideo"] = json!({
        "progress":{"enabled":true,"kind":"model","model":"cursor"}
    });
    project["compositeCharacters"] =
        json!([{"id":"cursor","objects":[{"type":"prop","refId":"other"}]}]);
    assert!(local_guard(root.path())?.overlay(&project).is_err());
    Ok(())
}
