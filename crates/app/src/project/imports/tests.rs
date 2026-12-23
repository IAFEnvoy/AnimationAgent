use super::*;
use crate::{
    editor::create,
    project::share,
    render::{self, Renderer},
    timeline::{arr, evaluate},
};
fn new_doc(dest: &Path) -> Result<Document> {
    let path = dest.join("sample.aaproj");
    create(&path)?;
    Document::open(&path)
}

#[test]
#[ignore = "set AA_FLA_PACK and AA_PANDA_DIR for the local Aigei fixtures"]
fn real_pack() -> Result<()> {
    let zip = PathBuf::from(std::env::var_os("AA_FLA_PACK").unwrap());
    let folder = PathBuf::from(std::env::var_os("AA_PANDA_DIR").unwrap());
    let dir = tempfile::tempdir()?;
    let mut doc = new_doc(dir.path())?;
    let mut batch = Batch::load(vec![zip], false)?;
    let items = &batch.items;
    let animated = items
        .iter()
        .filter(|i| i.origin == "SWF")
        .collect::<Vec<_>>();
    assert_eq!(animated.len(), 15);
    assert!(animated.iter().any(|i| i.name == "1动态"));
    assert!(
        animated
            .iter()
            .all(|i| i.len() == 2 && (i.duration() - 200.).abs() < 0.01)
    );
    // The legacy fixture assertions concern the FLA/SWF contents, not loose ZIP images.
    assert_eq!(
        items
            .iter()
            .filter(|i| i.origin.starts_with("FLA/XFL") || i.origin == "SWF")
            .count(),
        193
    );
    assert_eq!(
        items.iter().filter(|i| i.name.contains("元件 ")).count(),
        18
    );
    println!("{} items, {} SWFs", items.len(), animated.len());
    for i in &mut batch.items {
        i.checked = i.origin.starts_with("FLA/XFL");
    }
    assert_eq!(batch.commit(&mut doc, "expression", false, 10.)?, 178);
    for i in &mut batch.items {
        i.checked = i.origin == "SWF" && i.name != "1动态";
    }
    assert_eq!(batch.commit(&mut doc, "prop", false, 10.)?, 14);
    for i in &mut batch.items {
        i.checked = i.origin == "SWF" && i.name == "1动态";
    }
    assert_eq!(batch.commit(&mut doc, "prop", true, 10.)?, 1);
    let files = fs::read_dir(folder)?
        .map(|e| e.unwrap().path())
        .filter(|p| ext(p) == "png")
        .collect::<Vec<_>>();
    assert_eq!(files.len(), 36);
    let mut seq = Batch::load(files, true)?;
    seq.items[0].name = "熊猫头 · 36 帧".into();
    assert_eq!(seq.items[0].len(), 36);
    doc.select(0, 1);
    seq.commit(&mut doc, "prop", true, 12.)?;
    doc.scene_mut()["script"] = json!([{"type":"action","id":uid(),"actions":[],"duration":3000}]);
    doc.scene_mut()["title"] = json!("熊猫头 · PNG 序列");
    doc.select(0, 0);
    doc.scene_mut()["title"] = json!("动态表情 · SWF");
    doc.scene_mut()["script"] = json!([{"type":"action","id":uid(),"actions":[],"duration":1000}]);
    doc.save()?;
    let pack = dir.path().join("test.aapack");
    share::Plan::new(&doc.path, None)?.write(&pack)?;
    let path = share::unpack(&pack, &dir.path().join("copy"), None)?;
    if let Some(dest) = std::env::var_os("AA_FIXTURE_OUTPUT") {
        let dest = PathBuf::from(dest);
        ensure!(!dest.exists(), "测试输出目录已存在");
        share::unpack(&pack, &dest, None)?;
    }
    let doc = Document::open(&path)?;
    assert!(doc.warnings.is_empty());
    assert_eq!(doc.p["expressions"].as_object().unwrap().len(), 178);
    assert_eq!(crate::timeline::length(doc.scene()), 1000.);
    let mut gpu = Renderer::headless(320, 180)?;
    let mut pixels = vec![];
    for time in [0., 120., 200.] {
        gpu.draw_scene(doc.root(), &doc.p, doc.scene(), time, false);
        ensure!(gpu.warning.is_empty(), "{}", gpu.warning);
        pixels.push(gpu.pixels()?);
    }
    assert!(pixels[0] != pixels[1]);
    assert!(pixels[0] == pixels[2]);
    println!(
        "{} files after roundtrip, GPU 0 != 120 ms, 0 == 200 ms",
        crate::package::index(&path)?.len()
    );
    Ok(())
}

fn color(r: u8) -> RgbaImage {
    RgbaImage::from_pixel(3, 2, image::Rgba([r, 1, 5, 255]))
}
#[test]
fn gif_timing_and_sequence_order() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut d = new_doc(dir.path())?;
    let gif = dir.path().join("两帧.gif");
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(fs::File::create(&gif)?);
        encoder.set_repeat(image::codecs::gif::Repeat::Infinite)?;
        for (r, delay) in [(10, 40), (100, 160)] {
            encoder.encode_frame(image::Frame::from_parts(
                color(r),
                0,
                0,
                image::Delay::from_numer_denom_ms(delay, 1),
            ))?;
        }
    }
    let batch = Batch::load(vec![gif], false)?;
    assert_eq!(batch.items[0].duration(), 200.);
    batch.commit(&mut d, "prop", true, 10.)?;
    let frames = arr(&d.p["assets"]["props"][0], "frames");
    for (t, i) in [(0., 0), (39., 0), (40., 1), (199., 1), (200., 0)] {
        let f = evaluate(d.root(), &d.p, d.scene(), t, false);
        assert_eq!(
            render::source(&d.p, &f.objects[0], &f),
            st(&frames[i], "url")
        );
    }
    let mut paths = vec![];
    for i in [10, 1, 2] {
        let p = dir.path().join(format!("body{i}.png"));
        color(i).save(&p)?;
        paths.push(p);
    }
    let sequence = Batch::load(paths, true)?;
    let values = sequence.items[0]
        .frames
        .iter()
        .map(|f| image::load_from_memory(&f.image.bytes).unwrap().to_rgba8()[(0, 0)][0])
        .collect::<Vec<_>>();
    assert_eq!(values, [1, 2, 10]);
    sequence.commit(&mut d, "expression", true, 12.)?;
    d.save()?;
    let restored = Document::open(&d.path)?;
    let a = &restored.p["expressions"][st(&restored.objs()[1], "refId")];
    assert_eq!(a["speakingFps"], 12.);
    assert_eq!(arr(a, "speakingFrames").len(), 3);
    Ok(())
}
#[test]
fn xfl_directory_and_path_checks() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let lib = dir.path().join("LIBRARY");
    fs::create_dir(&lib)?;
    color(88).save(lib.join("eyes.png"))?;
    let dom = dir.path().join("DOMDocument.xml");
    fs::write(
        &dom,
        r#"<DOMDocument><DOMBitmapItem name="eye" href="eyes.png"/><Include href="eye.xml"/></DOMDocument>"#,
    )?;
    fs::write(
        lib.join("eye.xml"),
        r#"<DOMSymbolItem name="双眼"><DOMBitmapInstance libraryItemName="eye"/></DOMSymbolItem>"#,
    )?;
    let b = Batch::load(vec![dir.path().into()], false)?;
    assert_eq!(b.items[0].name, "双眼 · eye");
    fs::write(
        &dom,
        r#"<DOMDocument><DOMBitmapItem name="eye" href="../x.png"/></DOMDocument>"#,
    )?;
    assert!(Batch::load(vec![dom], false).is_err());
    Ok(())
}

fn block(dst: &mut Vec<u8>, part: &[u8]) {
    dst.extend((part.len() as u32).to_be_bytes());
    dst.extend(part);
}
fn psd_header() -> Vec<u8> {
    let mut data = b"8BPS\x00\x01".to_vec();
    data.extend([0; 6]);
    data.extend(3u16.to_be_bytes());
    data.extend(4u32.to_be_bytes());
    data.extend(6u32.to_be_bytes());
    data.extend([0, 8, 0, 3]);
    data.extend([0; 8]);
    data
}
#[test]
fn psd_layers_and_flattened() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut d = new_doc(dir.path())?;
    let mut data = psd_header();
    let mut info = 2u16.to_be_bytes().to_vec();
    let mut planes = vec![];
    for i in [0u8, 1] {
        for v in [1, 1 + i, 2, 3 + i] {
            info.extend(u32::from(v).to_be_bytes());
        }
        info.extend(4u16.to_be_bytes());
        for chan in [0i16, 1, 2, -1] {
            info.extend(chan.to_be_bytes());
            let px = if chan < 0 { 255 } else { 25 + i };
            let raw = if i == 0 {
                vec![0, 0, px, px]
            } else {
                vec![0, 1, 0, 2, 255, px]
            };
            info.extend((raw.len() as u32).to_be_bytes());
            planes.extend(raw);
        }
        info.extend(b"8BIMnorm");
        info.extend([255 - i * 100, 0, 0, 0]);
        let mut extra = vec![0; 8];
        extra.extend([1, b'A' + i, 0, 0]);
        block(&mut info, &extra);
    }
    info.extend(planes);
    let mut section = vec![];
    block(&mut section, &info);
    block(&mut data, &section);
    let path = dir.path().join("layer.psd");
    fs::write(&path, data)?;
    let b = Batch::load(vec![path], false)?;
    assert_eq!(b.items.len(), 2);
    assert_eq!(
        image::load_from_memory(&b.items[1].first().bytes)?.into_rgba8()[(1, 0)][0],
        26
    );
    b.commit(&mut d, "prop", true, 10.)?;
    assert_eq!(d.objs().len(), 3);
    assert_eq!(d.objs()[0]["type"], "composite");
    assert_eq!(d.objs()[2]["parentId"], d.objs()[0]["id"]);
    assert_eq!(d.objs()[1]["x"], -1.);
    assert_eq!(d.objs()[2]["x"], 0.);
    assert_eq!(d.objs()[2]["name"], "B");
    assert!((crate::timeline::n(&d.objs()[2], "alpha", 1.) - 155. / 255.).abs() < 0.001);
    let mut flat = psd_header();
    flat.extend([0; 6]);
    flat.extend([128; 72]);
    let mut b = Batch::default();
    b.psd("flat".into(), &flat)?;
    assert!(b.notices.iter().any(|n| n.contains("改用合成图")));
    assert_eq!(b.items[0].first().size, [6, 4]);
    Ok(())
}

#[test]
fn webp_and_apng() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut apng = vec![];
    {
        let mut enc = png::Encoder::new(&mut apng, 3, 2);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_animated(2, 2)?;
        let mut w = enc.write_header()?;
        for (red, ms) in [(60, 60), (140, 140)] {
            w.set_frame_delay(ms, 1000)?;
            w.write_image_data(color(red).as_raw())?;
        }
        w.finish()?;
    }
    fn chunk(dst: &mut Vec<u8>, key: &[u8], body: &[u8]) {
        dst.extend(key);
        dst.extend((body.len() as u32).to_le_bytes());
        dst.extend(body);
        if body.len() % 2 == 1 {
            dst.push(0);
        }
    }
    let mut riff = b"WEBP".to_vec();
    chunk(&mut riff, b"VP8X", &[2, 0, 0, 0, 2, 0, 0, 1, 0, 0]);
    chunk(&mut riff, b"ANIM", &[0, 0, 0, 0, 2, 0]);
    for red in [60, 140] {
        let mut buf = Cursor::new(vec![]);
        color(red).write_to(&mut buf, image::ImageFormat::WebP)?;
        let mut frame = vec![0, 0, 0, 0, 0, 0, 2, 0, 0, 1, 0, 0, red, 0, 0, 2];
        frame.extend(&buf.into_inner()[12..]);
        chunk(&mut riff, b"ANMF", &frame);
    }
    let mut webp = vec![];
    chunk(&mut webp, b"RIFF", &riff);
    for (file, bytes) in [("dynamic.png", apng), ("dynamic.webp", webp)] {
        let path = dir.path().join(file);
        fs::write(&path, bytes)?;
        let batch = Batch::load(vec![path], false)?;
        let i = &batch.items[0];
        assert_eq!(i.len(), 2);
        assert_eq!(i.duration(), 200.);
        assert_eq!(i.frames[0].ms, 60.);
        assert_eq!(batch.total_plays(0).map(NonZeroU32::get), Some(2));
        for frame in &i.frames {
            assert_eq!(
                image::load_from_memory(&frame.image.bytes)?.into_rgba8()[(0, 0)][0],
                frame.ms as u8
            );
        }
    }
    Ok(())
}
#[test]
fn fla_timed_clip_and_invalid_swf() -> Result<()> {
    let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
    let opts = zip::write::SimpleFileOptions::default();
    z.start_file("DOMDocument.xml", opts)?;
    z.write_all(br#"<DOMDocument frameRate="25"><Include href="clip.xml"/><DOMBitmapItem name="a" href="a.png"/><DOMBitmapItem name="b" href="b.png"/></DOMDocument>"#)?;
    z.start_file("LIBRARY/clip.xml", opts)?;
    z.write_all(br#"<DOMSymbolItem name="blink"><DOMLayer><DOMFrame index="0" duration="3"><elements><DOMBitmapInstance libraryItemName="a"/></elements></DOMFrame><DOMFrame index="3"><elements><DOMBitmapInstance libraryItemName="b"/></elements></DOMFrame></DOMLayer></DOMSymbolItem>"#)?;
    for (key, red) in [("a", 30), ("b", 90)] {
        z.start_file(format!("LIBRARY/{key}.png"), opts)?;
        let mut png = Cursor::new(vec![]);
        color(red).write_to(&mut png, image::ImageFormat::Png)?;
        z.write_all(png.get_ref())?;
    }
    let mut b = Batch::default();
    let data = z.finish()?.into_inner();
    b.fla(&data)?;
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("selection.zip");
    let mut pack = zip::ZipWriter::new(fs::File::create(&file)?);
    pack.start_file("dir/clip.fla", opts)?;
    pack.write_all(&data)?;
    drop(pack.finish()?);
    let src = media_index::Source::open(file)?;
    let entries = Batch::list_media(&src.path)?;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].name, "blink");
    let mut request = media_index::Selection {
        partial: false,
        path: src.path.clone(),
        index: 0,
        entry: entries[0].clone(),
        start: 0,
        end: 1,
    };
    let selected = Batch::extract_media(&request)?;
    assert_eq!(selected.items.len(), 1);
    assert_eq!(selected.items[0].duration(), 120.);
    assert!(selected.stages.is_empty());
    request.start = 1;
    request.end = 2;
    let last = Batch::extract_media(&request)?;
    assert_eq!(last.items[0].duration(), 40.);
    assert_ne!(last.items[0].first().bytes, selected.items[0].first().bytes);
    request.end = 3;
    assert!(Batch::extract_media(&request).is_err());
    request.end = 2;
    request.entry.name.clear();
    assert!(Batch::extract_media(&request).is_err());
    drop(src);
    assert!(!request.path.exists());
    assert!(b.notices.iter().any(|n| n.contains("2 张位图 · 1 个序列")));
    assert_eq!(b.items.len(), 3);
    assert_eq!(b.items[2].duration(), 160.);
    assert_eq!(b.items[2].frames[0].ms, 120.);
    let mut swf = b"FWS\x08\x0f\0\0\0\0\0\x0a\x01\0\x00\x03".to_vec();
    for _ in 0..5 {
        assert!(b.swf("bad".into(), &swf).is_err());
        swf.pop();
    }
    Ok(())
}

#[test]
#[ignore = "set AA_FLA_PACK to the original local ZIP"]
fn actual_stage() -> Result<()> {
    let src = PathBuf::from(std::env::var_os("AA_FLA_PACK").unwrap());
    let b = Batch::load(vec![src], false)?;
    assert_eq!(b.stages.len(), 1, "{:?}", b.notices);
    let s = &b.stages[0];
    println!(
        "{} × {} · {} fps · {} frames · {:?}",
        s.width, s.height, s.fps, s.frames, s.notes
    );
    let dir = tempfile::tempdir()?;
    let mut doc = new_doc(dir.path())?;
    let before = doc.p.clone();
    b.commit_stages(&mut doc, true)?;
    println!(
        "objects {} props {}",
        doc.objs().len(),
        arr(&doc.p["assets"], "props").len()
    );
    assert_eq!(doc.objs().len(), 164);
    assert_eq!(
        doc.objs()
            .iter()
            .filter(|o| o["type"] == "composite")
            .count(),
        2
    );
    assert_eq!(
        doc.objs()
            .iter()
            .filter(|o| !st(o, "refId").is_empty()
                || arr(&o["aaVector"], "frames")
                    .iter()
                    .any(|f| arr(f, "styles").iter().any(|s| !st(s, "refId").is_empty())))
            .count(),
        160
    );
    doc.save()?;
    let mut gpu = Renderer::headless(960, 540)?;
    gpu.draw_scene(doc.root(), &doc.p, doc.scene(), 0., false);
    ensure!(gpu.warning.is_empty(), "{}", gpu.warning);
    let frame = gpu.pixels()?;
    assert!(frame.chunks_exact(4).any(|c| c[..3] != frame[..3]));
    doc.history(false)?;
    assert_eq!(doc.p, before);
    doc.history(true)?;
    doc.select(0, 2);
    gpu.clear();
    gpu.draw_scene(doc.root(), &doc.p, doc.scene(), 0., true);
    assert!(frame == gpu.pixels()?);
    if let Some(path) = std::env::var_os("AA_STAGE_OUTPUT") {
        doc.p["episodes"][0]["scenes"]
            .as_array_mut()
            .unwrap()
            .drain(..2);
        doc.select(0, 0);
        doc.save()?;
        let dest = PathBuf::from(path);
        fs::create_dir(&dest)?;
        image::save_buffer(
            dest.join("frame.png"),
            &frame,
            960,
            540,
            image::ColorType::Rgba8,
        )?;
        let pack = dest.join("scene.aapack");
        share::Plan::new(&doc.path, None)?.write(&pack)?;
        share::unpack(&pack, &dest.join("unpacked"), None)?;
    }
    Ok(())
}

fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 0.005, "{a} != {b}");
}
#[test]
fn xfl_editable_stages() -> Result<()> {
    use crate::{
        render::Aff,
        timeline::{n, world_transform},
    };
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/animate-stage");
    let dir = tempfile::tempdir()?;
    let mut doc = new_doc(dir.path())?;
    let b = Batch::load(vec![source], false)?;
    assert_eq!(b.stages.len(), 2);
    let old = doc.p["episodes"][0]["scenes"].clone();
    assert_eq!(b.commit_stages(&mut doc, true)?, 2);
    assert_eq!(doc.p["episodes"][0]["scenes"][0], old[0]);
    doc.save()?;
    let mut doc = Document::open(&doc.path)?;
    doc.select(0, 2);
    let mut gpu = Renderer::headless(320, 180)?;
    for time in [0., 250., 500., 1000., 1750., 0.] {
        let f = evaluate(doc.root(), &doc.p, doc.scene(), time, false);
        let find = |name: &str| f.objects.iter().find(|o| o["name"] == name).unwrap();
        let motion = find("运动徽标");
        let p = (time / 1000.).min(1.);
        near(n(motion, "x", 0.), 40. + 200. * (p + 0.5 * p * (1. - p)));
        near(
            n(motion, "rotation", 0.),
            std::f32::consts::FRAC_PI_2 * (p + 0.5 * p * (1. - p)),
        );
        near(n(motion, "alpha", 1.), 1. - 0.5 * (p + 0.5 * p * (1. - p)));
        let m = Aff::local(find("镜像徽标"));
        for (a, b) in m.xy(15., -10.).into_iter().zip([248., 110.]) {
            near(a, b);
        }
        let mut instances = 0;
        for (i, o) in f
            .objects
            .iter()
            .enumerate()
            .filter(|(_, o)| o["name"] == "方块")
        {
            let parent = f.objects.iter().find(|x| x["id"] == o["parentId"]).unwrap();
            let moving = parent["parentId"] == motion["id"];
            let y = if moving && time % 500. < 250. {
                0.
            } else {
                -20.
            };
            near(n(o, "y", 0.), y);
            let base = if moving { Aff::local(motion) } else { m };
            let [xw, yw] = world_transform(&f.objects, i).xy(0., 0.);
            let [xe, ye] = base.xy(0., y);
            near(xw, xe);
            near(yw, ye);
            instances += 1;
        }
        assert_eq!(instances, 2);
        gpu.draw_scene(doc.root(), &doc.p, doc.scene(), time, false);
        assert!(gpu.warning.is_empty(), "{}", gpu.warning);
        if time == 0. {
            let pixels = gpu.pixels()?;
            let px = |x, y| &pixels[4 * (y * 320 + x)..4 * (y * 320 + x) + 3];
            assert_eq!(px(10usize, 10usize), [30, 38, 60]);
            assert_eq!(px(60, 70), [64, 234, 192]);
            assert_eq!(px(245, 115), [64, 234, 192]);
        }
    }
    doc.select(0, 3);
    let check = |doc: &Document, t: f32, expected: f32| {
        let frame = evaluate(doc.root(), &doc.p, doc.scene(), t, false);
        let tile = frame
            .objects
            .iter()
            .find(|o| o["name"] == "移动方块")
            .unwrap();
        near(n(tile, "x", 0.), expected);
    };
    check(&doc, 1000., 140.);
    let index = doc
        .objs()
        .iter()
        .position(|o| o["name"] == "移动方块")
        .unwrap();
    doc.scene_mut()["setup"]["objects"][index]["animations"]["xfl"]["tracks"][0]["keyframes"][20]
        ["x"] = json!(70.);
    doc.save()?;
    check(&doc, 1000., 110.);
    if let Some(out) = std::env::var_os("AA_TWEEN_OUTPUT") {
        doc.history(false)?;
        doc.p["episodes"][0]["scenes"]
            .as_array_mut()
            .unwrap()
            .drain(..2);
        doc.select(0, 0);
        doc.save()?;
        let path = PathBuf::from(out);
        ensure!(!path.exists(), "测试输出已存在");
        doc.save_copy(&path)?;
    }
    Ok(())
}

#[test]
fn recursive_symbol_rejected() -> Result<()> {
    let dir = tempfile::tempdir()?;
    fs::create_dir(dir.path().join("LIBRARY"))?;
    let tl = r#"<DOMTimeline><layers><DOMLayer><frames><DOMFrame><elements><DOMSymbolInstance libraryItemName="x"/></elements></DOMFrame></frames></DOMLayer></layers></DOMTimeline>"#;
    fs::write(
        dir.path().join("DOMDocument.xml"),
        format!(
            r#"<DOMDocument><symbols><Include href="x.xml"/></symbols><timelines>{tl}</timelines></DOMDocument>"#
        ),
    )?;
    fs::write(
        dir.path().join("LIBRARY/x.xml"),
        format!(r#"<DOMSymbolItem name="x"><timeline>{tl}</timeline></DOMSymbolItem>"#),
    )?;
    let err = Batch::load(vec![dir.path().into()], false)
        .err()
        .context("递归未拒绝")?;
    assert!(format!("{err:#}").contains("循环元件"));
    Ok(())
}

#[test]
fn stage_mask_hold_and_stacking() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let dom = dir.path().join("DOMDocument.xml");
    fs::write(
        &dom,
        r##"<DOMDocument width="64" height="64" frameRate="10" backgroundColor="#000000">
 <timelines><DOMTimeline name="Mask"><layers>
 <DOMLayer layerType="mask"><frames><DOMFrame index="0" duration="6"><elements><DOMRectangleObject objectWidth="32" objectHeight="64"/></elements></DOMFrame></frames></DOMLayer>
 <DOMLayer parentLayerIndex="0" layerType="masked"><frames><DOMFrame index="2" duration="2"><elements>
 <DOMRectangleObject objectWidth="64" objectHeight="64"><fill><SolidColor color="#00ff00"/></fill></DOMRectangleObject>
 </elements></DOMFrame></frames></DOMLayer>
 <DOMLayer name="bottom"><frames><DOMFrame index="0" duration="6"><elements>
 <DOMRectangleObject objectWidth="64" objectHeight="64"><fill><SolidColor color="#ff0000"/></fill></DOMRectangleObject>
 </elements></DOMFrame></frames></DOMLayer>
 </layers></DOMTimeline></timelines></DOMDocument>"##,
    )?;
    let b = Batch::load(vec![dom], false)?;
    let mut d = new_doc(dir.path())?;
    b.commit_stages(&mut d, false)?;
    let mut gpu = Renderer::headless(64, 64)?;
    for (t, green) in [
        (0., false),
        (200., true),
        (399., true),
        (400., false),
        (250., true),
    ] {
        gpu.draw_scene(d.root(), &d.p, d.scene(), t, false);
        let pixels = gpu.pixels()?;
        let at = |x: usize| &pixels[4 * (32 * 64 + x)..4 * (32 * 64 + x) + 3];
        assert_eq!(
            at(16),
            if green { [0, 255, 0] } else { [255, 0, 0] },
            "t={t}"
        );
        assert_eq!(at(48), [255, 0, 0]);
    }
    Ok(())
}

#[test]
fn vector_stage_roundtrip() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut doc = new_doc(dir.path())?;
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/animate-vector");
    let batch = Batch::load(vec![source], false)?;
    batch.commit_stages(&mut doc, true)?;
    doc.p["episodes"][0]["scenes"]
        .as_array_mut()
        .unwrap()
        .drain(..2);
    doc.select(0, 0);
    doc.save()?;
    let mut doc = Document::open(&doc.path)?;
    if let Some(out) = std::env::var_os("AA_VECTOR_OUTPUT") {
        fs::copy(&doc.path, PathBuf::from(out))?;
    }
    let mut gpu = Renderer::headless(320, 180)?;
    let bg = [16, 24, 42];
    let mint = [48, 237, 176];
    for (ms, col) in [
        (0., Some(45)),
        (900., Some(158)),
        (1800., Some(270)),
        (1900., None),
        (900., Some(158)),
    ] {
        gpu.draw_scene(doc.root(), &doc.p, doc.scene(), ms, false);
        ensure!(gpu.warning.is_empty(), "{}", gpu.warning);
        let pixels = gpu.pixels()?;
        let at = |x: usize, y: usize| -> [u8; 3] {
            let start = (y * 320 + x) * 4;
            pixels[start..start + 3].try_into().unwrap()
        };
        assert_eq!(at(80, 46), bg, "hole");
        assert!(at(20, 46)[0] > 210 && at(140, 46)[2] > 210, "linear");
        assert!(at(230, 46)[1] > 220 && at(290, 46)[1] < 120, "radial");
        assert!(at(55, 10).iter().all(|&v| v > 235), "antialiased stroke");
        for x in [45, 158, 270] {
            assert_eq!(
                at(x, 124),
                if col == Some(x) { mint } else { bg },
                "mask t={ms} x={x}"
            );
        }
        assert_eq!(
            at(20, 146),
            if ms < 1800. { mint } else { bg },
            "union t={ms}"
        );
        if ms == 900. {
            assert_eq!(at(160, 98), [255, 204, 56], "guide");
        }
    }
    let index = doc.objs().iter().position(|o| o["name"] == "彩窗").unwrap();
    let style =
        &mut doc.scene_mut()["setup"]["objects"][index]["aaVector"]["frames"][0]["styles"][0];
    style["stops"][0]["color"] = json!("#00ff00");
    style["paths"][0]["points"][1]["cy"] = json!(40.);
    doc.save()?;
    let doc = Document::open(&doc.path)?;
    let style = &doc.objs()[index]["aaVector"]["frames"][0]["styles"][0];
    assert_eq!(style["paths"][0]["points"][1]["cy"], 40.);
    gpu.clear();
    gpu.draw_scene(doc.root(), &doc.p, doc.scene(), 0., false);
    let px = gpu.pixels()?;
    assert!(px[(46 * 320 + 20) * 4 + 1] > 220);
    Ok(())
}

#[test]
fn zipped_fla_vector_morph_and_split() -> Result<()> {
    use std::io::Write;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("vector.fla");
    let mut z = zip::ZipWriter::new(fs::File::create(&path)?);
    z.start_file("DOMDocument.xml", zip::write::SimpleFileOptions::default())?;
    z.write_all(br##"<DOMDocument width="64" height="64" frameRate="10"><timelines><DOMTimeline name="test"><layers><DOMLayer><frames>
 <DOMFrame index="0" duration="10" tweenType="shape"><elements><DOMShape name="morph"><fills><FillStyle index="1"><SolidColor color="#ff0000"/></FillStyle></fills><edges><Edge fillStyle1="1" edges="!#FFFFFF.00 0|1280 0|1280 1280|0 1280|#FFFFFF.00 0"/></edges></DOMShape></elements></DOMFrame>
 <DOMFrame index="10" duration="10" tweenType="shape"><elements><DOMShape name="morph"><fills><FillStyle index="1"><SolidColor color="#0000ff"/></FillStyle></fills><edges><Edge fillStyle1="1" edges="!0 0|1280 0|1280 1280|0 1280|0 0"/></edges></DOMShape></elements></DOMFrame>
 <DOMFrame index="20"><elements><DOMShape name="morph"><fills><FillStyle index="1"><SolidColor color="#00ff00"/></FillStyle></fills><edges><Edge fillStyle1="1" edges="!0 0|1280 0|1280 1280|0 1280|0 0!40 40|80 40|80 80|40 40"/></edges></DOMShape></elements></DOMFrame>
 </frames></DOMLayer></layers></DOMTimeline></timelines></DOMDocument>"##)?;
    z.finish()?;
    let batch = Batch::load(vec![path], false)?;
    assert!(batch.stages[0].notes.iter().any(|s| s.contains("分裂")));
    let mut doc = new_doc(dir.path())?;
    batch.commit_stages(&mut doc, true)?;
    for (time, color) in [
        (500., [128, 0, 128, 255]),
        (1500., [0, 128, 128, 255]),
        (2000., [0, 255, 0, 255]),
    ] {
        let frame = evaluate(doc.root(), &doc.p, doc.scene(), time, false);
        let obj = frame.objects.iter().find(|o| o["name"] == "morph").unwrap();
        assert!((crate::timeline::n(&obj["aaVector"], "x", 0.) + 0.05).abs() < 1e-6);
        let img =
            render::vector::draw(obj, 128., doc.root(), &doc.p, &mut Default::default()).unwrap();
        let actual = img[(64, 64)].0;
        assert!(
            actual.iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 1),
            "t={time} {actual:?}"
        );
        if time == 2000. {
            assert_eq!(img[(6, 5)][3], 0, "new hole");
        }
    }
    Ok(())
}

#[test]
fn advanced_xfl_editable_roundtrip() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/animate-advanced");
    let tile = source.join("LIBRARY/Tile.png");
    assert!(tile.exists());
    let batch = Batch::load(vec![source], false)?;
    let mut d = new_doc(dir.path())?;
    batch.commit_stages(&mut d, true)?;
    d.p["episodes"][0]["scenes"]
        .as_array_mut()
        .unwrap()
        .drain(..2);
    d.select(0, 0);
    d.save()?;
    let pack = dir.path().join("sample.aapack");
    share::Plan::new(&d.path, None)?.write(&pack)?;
    let dest = dir.path().join("unpacked");
    share::unpack(&pack, &dest, None)?;
    let mut d = Document::open(&dest.join("project.aaproj"))?;
    let idx = |name: &str| d.objs().iter().position(|o| o["name"] == name).unwrap();
    let marker = idx("导航");
    let bitmap = idx("平铺");
    let split = idx("开合");
    let first = &d.objs()[split]["aaVector"]["frames"][0];
    assert_eq!(first["hints"][0]["x"], 16.);
    assert_eq!(first["hints"][0]["y"], 110.);
    assert_eq!(arr(first, "segments").len(), 2);
    let guide = &d.objs()[marker]["animations"]["xfl"]["tracks"][0]["keyframes"][0];
    assert_eq!(arr(guide, "aaBranches").len(), 1);
    let mut gpu = Renderer::headless(320, 180)?;
    let mut previous = None;
    for (ms, hole, window) in [
        (0., false, 199),
        (500., true, 239),
        (1000., true, 279),
        (1500., true, 237),
        (1950., false, 199),
        (500., true, 239),
    ] {
        gpu.draw_scene(d.root(), &d.p, d.scene(), ms, false);
        ensure!(gpu.warning.is_empty(), "{}", gpu.warning);
        let px = gpu.pixels()?;
        let at = |x: usize, y: usize| -> [u8; 3] {
            let start = (y * 320 + x) * 4;
            px[start..start + 3].try_into().unwrap()
        };
        let bg = [16, 24, 42];
        assert_eq!(at(80, 132) == bg, hole, "split at {ms}");
        assert_ne!(at(45, 132), bg);
        assert_ne!(at(window, 134), bg, "mask at {ms}");
        assert_eq!(at(175, 111), bg);
        if ms == 0. {
            for (x, y, width) in [
                (16, 17, 130),
                (172, 17, 130),
                (16, 40, 78),
                (115, 40, 85),
                (220, 40, 84),
            ] {
                let coverage = (x..x + width)
                    .filter(|&u| (y - 5..=y + 5).any(|v| at(u, v) != bg))
                    .count();
                assert!(coverage > width / 5, "笔刷 {x} {y} coverage={coverage}");
                if y == 17 {
                    assert!(coverage < width - 3);
                }
            }
            assert_eq!(at(199, 135), [65, 240, 184]);
            assert_eq!(at(279, 135), bg);
        }
        if ms == 1000. {
            assert_eq!(at(199, 135), bg);
        }
        if ms == 500. {
            if let Some(last) = previous.as_ref() {
                assert!(*last == px);
            }
            previous = Some(px);
        }
    }
    if let Some(path) = std::env::var_os("AA_ADVANCED_OUTPUT") {
        let path = PathBuf::from(path);
        share::unpack(&pack, &path, None)?;
        fs::copy(&pack, path.join("advanced.aapack"))?;
    }
    let y = |doc: &Document| {
        crate::timeline::n(
            evaluate(doc.root(), &doc.p, doc.scene(), 900., false)
                .objects
                .iter()
                .find(|v| v["name"] == "导航")
                .unwrap(),
            "y",
            0.,
        )
    };
    assert!(y(&d) < 77.);
    let guide = &mut d.scene_mut()["setup"]["objects"][marker]["animations"]["xfl"]["tracks"][0]["keyframes"]
        [0];
    guide["aaGuide"] = guide["aaBranches"][0].take();
    assert!(y(&d) > 77.);
    let fill = &mut d.scene_mut()["setup"]["objects"][bitmap]["aaVector"]["frames"][0]["styles"][0];
    fill["clip"] = json!(true);
    d.save()?;
    let d = Document::open(&d.path)?;
    gpu.draw_scene(d.root(), &d.p, d.scene(), 0., false);
    let px = gpu.pixels()?;
    let at = (135 * 320 + 199) * 4;
    assert_eq!(&px[at..at + 3], &[16, 24, 42]);
    Ok(())
}

#[test]
fn group_matrices_and_windows_library_paths() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let xfl = dir.path().join("xfl");
    let lib = xfl.join("LIBRARY/角色");
    fs::create_dir_all(&lib)?;
    let dom = r#"<DOMDocument width="200" height="100"><symbols><Include href="角色\衣服.xml"/></symbols>
    <timelines><DOMTimeline><layers><DOMLayer><frames><DOMFrame><elements>
    <DOMSymbolInstance libraryItemName="角色\衣服"><matrix><Matrix tx="10"/></matrix></DOMSymbolInstance>
    </elements></DOMFrame></frames></DOMLayer></layers></DOMTimeline></timelines></DOMDocument>"#;
    let symbol = r##"<DOMSymbolItem name="角色/衣服"><timeline><DOMTimeline><layers><DOMLayer><frames><DOMFrame><elements>
    <DOMGroup><matrix><Matrix tx="30" ty="20"/></matrix><members>
      <DOMGroup><matrix><Matrix tx="30"/></matrix><members>
        <DOMShape><matrix><Matrix tx="5" ty="20"/></matrix><fills><FillStyle index="1"><SolidColor color="#ff0000"/></FillStyle></fills>
          <edges><Edge fillStyle1="1" edges="!0 0|400 0|400 400|0 400|0 0"/></edges></DOMShape>
        <DOMShape><fills><FillStyle index="1"><SolidColor color="#008000"/></FillStyle></fills>
          <edges><Edge fillStyle1="1" edges="!0 0|400 0|400 400|0 400|0 0"/></edges></DOMShape>
      </members></DOMGroup>
    </members></DOMGroup></elements></DOMFrame></frames></DOMLayer></layers></DOMTimeline></timeline></DOMSymbolItem>"##;
    fs::write(xfl.join("DOMDocument.xml"), dom)?;
    fs::write(lib.join("衣服.xml"), symbol)?;
    let fla = dir.path().join("group.fla");
    let mut zip = zip::ZipWriter::new(fs::File::create(&fla)?);
    use std::io::Write;
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("DOMDocument.xml", options)?;
    zip.write_all(dom.as_bytes())?;
    zip.start_file("LIBRARY\\角色\\衣服.xml", options)?;
    zip.write_all(symbol.as_bytes())?;
    zip.finish()?;
    let mut gpu = Renderer::headless(200, 100)?;
    for path in [xfl, fla] {
        let batch = Batch::load(vec![path], false)?;
        assert!(
            batch.stages[0].notes.is_empty(),
            "{:?}",
            batch.stages[0].notes
        );
        let out = tempfile::tempdir()?;
        let mut doc = new_doc(out.path())?;
        batch.commit_stages(&mut doc, true)?;
        gpu.clear();
        gpu.draw_scene(doc.root(), &doc.p, doc.scene(), 0., false);
        let pixels = gpu.pixels()?;
        let rgb = |x: usize, y: usize| &pixels[(200 * y + x) * 4..][..3];
        assert_eq!(rgb(25, 30), [255, 0, 0]); // explicit matrix, no group offset
        assert_eq!(rgb(80, 30), [0, 128, 0]); // no matrix: inherit both group transforms
        assert_eq!(rgb(115, 30), [255; 3]);
    }
    Ok(())
}

#[test]
#[ignore = "set AA_ANCIENT_FLA_PACK, AA_ANCIENT_FLA and AA_ANCIENT_XFL for the local character fixture"]
fn ancient_character_stage() -> Result<()> {
    let pack = std::env::var_os("AA_ANCIENT_FLA_PACK").context("AA_ANCIENT_FLA_PACK")?;
    let fla = std::env::var_os("AA_ANCIENT_FLA").context("AA_ANCIENT_FLA")?;
    let xfl = std::env::var_os("AA_ANCIENT_XFL").context("AA_ANCIENT_XFL")?;
    let mut gpu = Renderer::headless(1280, 720)?;
    let mut previous = None;
    for path in [pack, fla, xfl] {
        let batch = Batch::load(vec![path.into()], false)?;
        assert_eq!(batch.stages.len(), 1);
        let stage = &batch.stages[0];
        assert_eq!(
            (stage.width, stage.height, stage.fps, stage.frames),
            (1280., 720., 30., 1)
        );
        println!(
            "notices: {:?}; stage notes: {:?}",
            batch.notices, stage.notes
        );
        let dir = tempfile::tempdir()?;
        let mut doc = new_doc(dir.path())?;
        batch.commit_stages(&mut doc, true)?;
        assert!(
            doc.objs()
                .iter()
                .filter(|o| o["aaVector"].is_object())
                .count()
                > 100
        );
        assert!(doc.objs().iter().any(|o| o["type"] == "mask"));
        doc.save()?;
        let mut doc = Document::open(&doc.path)?;
        let last = arr(&doc.p["episodes"][0], "scenes").len() - 1;
        doc.select(0, last);
        gpu.clear();
        gpu.draw_scene(doc.root(), &doc.p, doc.scene(), 0., false);
        ensure!(gpu.warning.is_empty(), "{}", gpu.warning);
        let pixels = gpu.pixels()?;
        let nonwhite = pixels
            .chunks_exact(4)
            .filter(|c| c[..3] != [255; 3])
            .count();
        println!("{} objects; {nonwhite} non-white pixels", doc.objs().len());
        assert!(nonwhite > 40000, "the character should be visible on stage");
        for (x, y) in [(660, 225), (681, 524)] {
            assert_ne!(&pixels[(y * 1280 + x) * 4..][..3], &[255; 3]);
        }
        assert_eq!(&pixels[(100 * 1280 + 25) * 4..][..3], &[255; 3]);
        if let Some(first) = &previous {
            assert!(*first == pixels, "ZIP, FLA, and XFL renders differ");
        } else {
            if let Some(path) = std::env::var_os("AA_ANCIENT_FRAME") {
                image::save_buffer(path, &pixels, 1280, 720, image::ColorType::Rgba8)?;
            }
            previous = Some(pixels);
        }
    }
    Ok(())
}

#[test]
fn lottie_json_and_package_sample_source_interval() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("pulse.json");
    let mut source = json!({"v":"5.8.0","w":12,"h":12,"fr":20,"ip":5,"op":6.5,
    "layers":[{"ty":4,"ind":1,"ip":5,"op":6,"nm":"pulse","shapes":[{"ty":"gr","it":[
        {"ty":"rc","p":{"a":0,"k":[6,6]},"s":{"a":0,"k":[6,6]},"r":{"a":0,"k":0}},
        {"ty":"fl","c":{"a":0,"k":[0,1,0,1]},"o":{"a":0,"k":100}},
        {"ty":"tr","p":{"a":0,"k":[0,0]},"s":{"a":0,"k":[100,100]}}
    ]}]}]});
    let bytes = serde_json::to_vec(&source)?;
    fs::write(&path, &bytes)?;
    let package = path.with_extension("lottie");
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("a/pulse.json", zip::write::SimpleFileOptions::default())?;
    zip.write_all(&bytes)?;
    fs::write(&package, zip.finish()?.into_inner())?;
    for input in [path.clone(), package] {
        let batch = Batch::load(vec![input], false)?;
        let item = &batch.items[0];
        assert_eq!(item.origin, "Lottie");
        assert_eq!(item.len(), 2);
        assert_eq!(item.duration(), 75.);
        for (frame, alpha) in item.frames.iter().zip([255, 0]) {
            assert_eq!(
                image::load_from_memory(&frame.image.bytes)?.into_rgba8()[(6, 6)][3],
                alpha
            );
        }
    }
    for (key, value) in [("fr", 0), ("op", 5000), ("w", 16385)] {
        let old = source[key].take();
        source[key] = json!(value);
        assert!(
            Batch::default()
                .json_asset(&path, &serde_json::to_vec(&source)?)
                .is_err()
        );
        source[key] = old;
    }
    Ok(())
}

#[test]
fn psd_nested_groups_and_offset_mask() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut doc = new_doc(dir.path())?;
    let mut data = psd_header();
    let mut info = 5u16.to_be_bytes().to_vec();
    let mut planes = vec![];
    for (kind, label) in [(3u32, b'-'), (3, b'-'), (0, b'P'), (2, b'I'), (1, b'O')] {
        let mut mask = vec![];
        if kind == 0 {
            for v in [1u32, 2, 2, 4] {
                info.extend(v.to_be_bytes());
            }
            info.extend(5u16.to_be_bytes());
            for id in [-2i16, 0, 1, 2, -1] {
                info.extend(id.to_be_bytes());
                let raw = if id == -2 {
                    vec![0, 1, 0, 2, 0, 128]
                } else {
                    vec![0, 0, 128, 128]
                };
                info.extend((raw.len() as u32).to_be_bytes());
                planes.extend(raw);
            }
            for v in [1u32, 3, 2, 4] {
                mask.extend(v.to_be_bytes());
            }
            mask.extend([0; 4]);
        } else {
            info.extend([0; 18]);
        }
        info.extend(b"8BIMnorm");
        info.extend(if kind == 1 {
            [128, 0, 2, 0]
        } else {
            [255, 0, 0, 0]
        });
        let mut extra = vec![];
        block(&mut extra, &mask);
        extra.extend([0, 0, 0, 0, 1, label, 0, 0]);
        if kind != 0 {
            extra.extend(b"8BIMlsct");
            let mut divider = kind.to_be_bytes().to_vec();
            if kind == 1 {
                divider.extend(b"8BIMmul ");
            }
            if kind == 2 {
                divider.extend(b"8BIMpass");
            }
            block(&mut extra, &divider);
        }
        block(&mut info, &extra);
    }
    info.extend(planes);
    let mut section = vec![];
    block(&mut section, &info);
    block(&mut data, &section);
    let path = dir.path().join("nested.psd");
    fs::write(&path, data)?;
    let batch = Batch::load(vec![path], false)?;
    assert!(
        batch
            .notices
            .iter()
            .any(|n| n.contains("烘入像素蒙版 1 个"))
    );
    let pixels = image::load_from_memory(&batch.items[0].first().bytes)?.into_rgba8();
    assert_eq!([pixels[(0, 0)][3], pixels[(1, 0)][3]], [0, 64]);
    batch.commit(&mut doc, "prop", true, 10.)?;
    let objects = doc.objs();
    assert_eq!(objects.len(), 4);
    for (i, name) in [(1, "O"), (2, "I"), (3, "P")] {
        assert_eq!(objects[i]["name"], name);
        assert_eq!(objects[i]["parentId"], objects[i - 1]["id"]);
        assert_eq!(objects[i - 1]["renderChain"][0], objects[i]["id"]);
    }
    assert_eq!(objects[1]["blendMode"], "multiply");
    assert_eq!(objects[2]["blendMode"], "normal");
    assert_eq!(objects[2]["compositeMode"], "union");
    assert_eq!(objects[1]["visible"], false);
    assert!((objects[1]["alpha"].as_f64().unwrap() - 128. / 255.).abs() < 0.001);
    Ok(())
}

#[test]
fn psd_smart_preview_blends_and_clip_chain() -> Result<()> {
    let mut data = psd_header();
    let mut info = 5u16.to_be_bytes().to_vec();
    let mut planes = Vec::new();
    // Bottom to top: orphan, smart base, two siblings, missing smart preview.
    for (index, key) in [b"norm", b"mul ", b"scrn", b"scrn", b"norm"]
        .into_iter()
        .enumerate()
    {
        let left = if index == 1 { 1i32 } else { 0 };
        for v in [0, left, 1, left + 2] {
            info.extend(v.to_be_bytes());
        }
        if index == 4 {
            info.extend(0u16.to_be_bytes());
        } else {
            info.extend(4u16.to_be_bytes());
            for id in [0i16, 1, 2, -1] {
                info.extend(id.to_be_bytes());
                info.extend(4u32.to_be_bytes());
                let a = match (id, index) {
                    (-1, 1) => 128,
                    (-1, 2) => 64,
                    _ => 255,
                };
                planes.extend([0u8, 0, a, a]);
            }
        }
        info.extend(b"8BIM");
        info.extend(key);
        info.extend([
            if index == 1 { 128 } else { 255 },
            u8::from(matches!(index, 0 | 2 | 3)),
            0,
            0,
        ]);
        let mut extra = vec![0; 8];
        extra.extend([1, b'A' + index as u8, 0, 0]);
        if index == 1 || index == 4 {
            extra.extend(b"8BIMSoLd");
            block(&mut extra, b"soLD");
        }
        block(&mut info, &extra);
    }
    info.extend(planes);
    let mut section = vec![];
    block(&mut section, &info);
    block(&mut data, &section);
    let mut batch = Batch::default();
    batch.psd("sample".into(), &data)?;
    assert_eq!(batch.items.len(), 4);
    assert!(!batch.items[0].layer.as_ref().unwrap().visible);
    assert_eq!(batch.items[1].origin, "PSD 智能对象预览");
    assert_eq!(batch.items[1].layer.as_ref().unwrap().blend, "multiply");
    for (index, alpha) in [(2, 32), (3, 128)] {
        let item = &batch.items[index];
        let layer = item.layer.as_ref().unwrap();
        assert_eq!(layer.blend, "normal");
        assert_eq!(layer.alpha, 128. / 255.);
        let pixels = image::load_from_memory(&item.first().bytes)?.into_rgba8();
        assert_eq!([pixels[(0, 0)][3], pixels[(1, 0)][3]], [0, alpha]);
    }
    let notices = batch.notices.join("\n");
    assert!(notices.contains("可用图层 4"));
    assert_eq!(notices.matches("scrn").count(), 1);
    for msg in ["降级为正常", "缺少可用 RGB 预览", "默认隐藏", "2 个剪贴层"] {
        assert!(notices.contains(msg), "{notices}");
    }
    Ok(())
}

#[test]
fn xfl_report_distinguishes_library_and_scene_losses() -> Result<()> {
    let dir = tempfile::tempdir()?;
    fs::create_dir(dir.path().join("LIBRARY"))?;
    fs::write(
        dir.path().join("LIBRARY/group.xml"),
        r#"<DOMSymbolItem name="group"/>"#,
    )?;
    fs::write(
        dir.path().join("DOMDocument.xml"),
        r#"<DOMDocument>
        <Include href="lost.xml"/><Include href="group.xml"/>
        <DOMBitmapItem name="eye" href="eye.png"/>
        <timelines><DOMTimeline name="opening"><layers><DOMLayer><frames>
        <DOMFrame index="0" soundName="voice"><elements>
        <DOMBitmapInstance libraryItemName="eye"/><DOMBitmapInstance libraryItemName="eye"/>
        <DOMSymbolInstance libraryItemName="lost"/>
        </elements></DOMFrame></frames></DOMLayer></layers></DOMTimeline></timelines>
        </DOMDocument>"#,
    )?;
    let batch = Batch::load(vec![dir.path().into()], false)?;
    let notes = batch.notices.join("\n");
    for message in [
        "1 个场景",
        "元件 XML 缺失",
        "lost.xml",
        "eye.png",
        "素材模式不展开",
        "group",
    ] {
        assert!(notes.contains(message), "{notes}");
    }
    assert!(batch.items.is_empty());
    let stage = &batch.stages[0];
    assert!(stage.notes.contains("缺失位图，已跳过对应实例 2 个"));
    assert!(stage.notes.contains("缺失元件，已跳过对应实例 1 个"));
    assert!(stage.notes.contains("音轨未导入"));
    Ok(())
}

#[test]
fn swf_report_preserves_timing_and_counts_ignored_tags() -> Result<()> {
    fn tag(out: &mut Vec<u8>, id: u16, body: &[u8]) {
        out.extend(((id << 6) | body.len().min(63) as u16).to_le_bytes());
        if body.len() >= 63 {
            out.extend((body.len() as u32).to_le_bytes());
        }
        out.extend(body);
    }
    let mut file = b"FWS\x08\0\0\0\0\0\0\x0a\x02\0".to_vec();
    let mut data = Cursor::new(vec![]);
    color(80).write_to(&mut data, image::ImageFormat::Png)?;
    let mut bitmap = 1u16.to_le_bytes().to_vec();
    bitmap.extend(data.into_inner());
    tag(&mut file, 9, &[0, 1, 2]);
    tag(&mut file, 43, b"start\0");
    tag(&mut file, 21, &bitmap);
    tag(&mut file, 26, &[2, 1, 0, 1, 0]);
    tag(&mut file, 1, &[]);
    tag(&mut file, 1, &[]);
    tag(&mut file, 0, &[]);
    let size = file.len() as u32;
    file[4..8].copy_from_slice(&size.to_le_bytes());
    let mut batch = Batch::default();
    batch.swf("blink".into(), &file)?;
    assert_eq!(batch.items[0].duration(), 200.);
    let notes = batch.notices.join("\n");
    for message in ["SWF · blink", "2 帧 → 1 段", "背景设置 1 处", "帧标签 1 处"] {
        assert!(notes.contains(message), "{notes}");
    }
    Ok(())
}

#[test]
#[ignore = "AA_ANIMATE_SAMPLE: local FLA or downloaded ZIP; never bundled"]
fn animate_sample_roundtrip() -> Result<()> {
    let path = PathBuf::from(std::env::var_os("AA_ANIMATE_SAMPLE").context("AA_ANIMATE_SAMPLE")?);
    let batch = Batch::load(vec![path], false)?;
    let stage = batch.stages.first().context("没有场景")?;
    let dir = tempfile::tempdir()?;
    let mut doc = new_doc(dir.path())?;
    batch.commit_stages(&mut doc, stage.exportable())?;
    drop(batch);
    let objects = doc.objs().len();
    ensure!(objects > 1, "仅有背景");
    doc.save()?;
    let path = doc.path.clone();
    drop(doc);
    let mut doc = Document::open(&path)?;
    let last = arr(&doc.p["episodes"][0], "scenes").len() - 1;
    doc.select(0, last);
    assert_eq!(objects, doc.objs().len());
    let mut gpu = Renderer::headless(640, 360)?;
    gpu.draw_scene(doc.root(), &doc.p, doc.scene(), 0., false);
    ensure!(gpu.warning.is_empty(), "{}", gpu.warning);
    let px = gpu.pixels()?;
    ensure!(px.chunks_exact(4).any(|p| p != &px[..4]), "首帧单色");
    println!("objects={objects}, bytes={}", fs::metadata(path)?.len());
    Ok(())
}
#[test]
fn library_symbol_subset() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("test.fla");
    let mut z = zip::ZipWriter::new(fs::File::create(&file)?);
    let opts = zip::write::SimpleFileOptions::default();
    z.start_file("DOMDocument.xml", opts)?;
    z.write_all(br#"<DOMDocument frameRate="25"><Include href="s.xml"/><DOMBitmapItem name="unused" href="missing.png"/><DOMBitmapItem name="a" href="a.png"/></DOMDocument>"#)?;
    z.start_file("LIBRARY/s.xml", opts)?;
    z.write_all(br#"<DOMSymbolItem name="A&amp;B"><timeline><DOMTimeline><layers><DOMLayer><frames><DOMFrame index="0" duration="10"><elements><DOMBitmapInstance libraryItemName="a"/></elements></DOMFrame><DOMFrame index="10"><elements><DOMBitmapInstance libraryItemName="unused"/></elements></DOMFrame></frames></DOMLayer></layers></DOMTimeline></timeline></DOMSymbolItem>"#)?;
    z.start_file("LIBRARY/a.png", opts)?;
    let mut buf = Cursor::new(vec![]);
    image::RgbaImage::new(4, 4).write_to(&mut buf, image::ImageFormat::Png)?;
    z.write_all(buf.get_ref())?;
    drop(z.finish()?);
    let entries = Batch::list_media(&file)?;
    let (index, entry) = entries.iter().enumerate().find(|(_, v)| v.symbol).unwrap();
    assert_eq!(entry.count, 11);
    let mut req = media_index::Selection {
        partial: false,
        path: file,
        index,
        entry: entry.clone(),
        start: 3,
        end: 6,
    };
    assert!(Batch::extract_media(&req).is_err());
    req.partial = true;
    let b = Batch::extract_media(&req)?;
    assert_eq!(b.stages[0].frames, 3);
    assert_eq!(b.stages[0].title, "A&B");
    assert_eq!(b.stages[0].assets.items.len(), 1);
    let mut doc = new_doc(dir.path())?;
    let original = doc.p.clone();
    let before = doc.objs().len();
    b.place_symbol(&mut doc, [321., 456.])?;
    assert_eq!(doc.sc, 0);
    let root = &doc.objs()[doc.selected().unwrap()];
    assert_eq!(root["aaSymbol"], "A&B");
    assert_eq!(
        (root["x"].as_f64(), root["y"].as_f64()),
        (Some(321.), Some(456.))
    );
    assert!(
        !doc.objs()[before..]
            .iter()
            .any(|o| o["type"] == "background")
    );
    doc.history(false)?;
    assert_eq!(doc.p, original);
    doc.history(true)?;
    assert!(doc.objs().len() > before);
    let other = tempfile::tempdir()?;
    let mut doc = new_doc(other.path())?;
    b.commit_stages(&mut doc, true)?;
    assert!(doc.objs().iter().any(|o| o["aaSymbol"] == "A&B"));
    Ok(())
}
