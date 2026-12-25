use super::*;
use crate::render::Renderer;

#[test]
fn vector_mask_subtracts_in_document_coordinates() -> Result<()> {
    let mut data = [3u32.to_be_bytes(), 0u32.to_be_bytes()].concat();
    for (op, corners) in [
        (1u16, [(0i32, 0i32), (8, 0), (8, 8), (0, 8)]),
        (2, [(3, 0), (5, 0), (5, 8), (3, 8)]),
    ] {
        data.extend([0, 0, 0, 4]);
        data.extend(op.to_be_bytes());
        data.extend([0; 20]);
        for (x, y) in corners {
            data.extend([0, 2]);
            for _ in 0..3 {
                data.extend((y << 21).to_be_bytes());
                data.extend((x << 21).to_be_bytes());
            }
        }
    }
    let mask = vector_mask::VectorMask::parse(Reader(&data))?;
    let mut image = RgbaImage::from_pixel(4, 2, image::Rgba([255; 4]));
    mask.apply(&mut image, (2, 2), (8, 8), 255, 0.)?;
    assert_eq!([0, 1, 2, 3].map(|x| image[(x, 0)][3]), [255, 0, 0, 255]);
    Ok(())
}

#[test]
fn zip_preview_prediction_restarts_each_row() -> Result<()> {
    use std::io::Write;
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&[250, 10, 2, 11])?;
    let data = encoder.finish()?;
    assert_eq!(zip_plane(&data, 2, 2, 2)?, [250, 10, 2, 11]);
    assert_eq!(zip_plane(&data, 2, 2, 3)?, [250, 4, 2, 13]);
    assert!(zip_plane(&data, 2, 3, 3).is_err());
    Ok(())
}

fn block(out: &mut Vec<u8>, data: &[u8]) {
    out.extend((data.len() as u32).to_be_bytes());
    out.extend(data);
}
// Bottom blue layer, then two opaque overlapping layers under an offset RLE
// user mask. The folder uses a section-divider blend key, not the record key.
fn sample(flags: u8, blend: &[u8; 4]) -> Vec<u8> {
    fixture(flags, blend, false, false, &[0, 0])
}
fn fixture(flags: u8, blend: &[u8; 4], clip_group: bool, tail: bool, params: &[u8]) -> Vec<u8> {
    let mut out = b"8BPS\x00\x01".to_vec();
    out.extend([0; 6]);
    out.extend(3u16.to_be_bytes());
    out.extend(4u32.to_be_bytes());
    out.extend(8u32.to_be_bytes());
    out.extend([0, 8, 0, 3]);
    out.extend([0; 8]);
    let mut kinds = vec![0u32, 3, 0, 0, 1];
    if tail {
        kinds.push(0);
    }
    let mut info = (kinds.len() as u16).to_be_bytes().to_vec();
    let mut planes = Vec::new();
    for (i, kind) in kinds.into_iter().enumerate() {
        let mut mask = vec![];
        if kind == 0 {
            for v in [0u32, 0, 4, 8] {
                info.extend(v.to_be_bytes());
            }
            info.extend(3u16.to_be_bytes());
            let color = match i {
                0 => [0u8, 0, 255],
                2 => [0, 255, 0],
                _ => [255, 0, 0],
            };
            for (id, value) in color.into_iter().enumerate() {
                info.extend((id as u16).to_be_bytes());
                info.extend(34u32.to_be_bytes());
                planes.extend([0u8, 0]);
                planes.extend([value; 32]);
            }
        } else if kind == 1 {
            for v in [0i32, 1, 0, 1] {
                info.extend(v.to_be_bytes());
            }
            info.extend(1u16.to_be_bytes());
            info.extend((-2i16).to_be_bytes());
            info.extend(18u32.to_be_bytes());
            planes.extend([0, 1]);
            for _ in 0..4 {
                planes.extend([0, 2]);
            }
            for _ in 0..4 {
                planes.extend([253, 128]);
            }
            for v in [0i32, 2, 4, 6] {
                mask.extend(v.to_be_bytes());
            }
            mask.extend([0, flags]);
            mask.extend_from_slice(params);
        } else {
            info.extend([0; 18]);
        }
        info.extend(b"8BIMnorm");
        info.extend([
            if clip_group && i == 0 { 128 } else { 255 },
            u8::from((clip_group && kind == 1) || i == 5),
            0,
            0,
        ]);
        let mut extra = vec![];
        block(&mut extra, &mask);
        extra.extend([0, 0, 0, 0, 1, b'A' + i as u8, 0, 0]);
        if kind != 0 {
            extra.extend(b"8BIMlsct");
            let mut divider = kind.to_be_bytes().to_vec();
            if kind == 1 {
                divider.extend(b"8BIM");
                divider.extend(blend);
            }
            block(&mut extra, &divider);
        }
        block(&mut info, &extra);
    }
    info.extend(planes);
    let mut section = vec![];
    block(&mut section, &info);
    block(&mut out, &section);
    out
}

#[test]
fn folder_mask_offset_relative_invert_disable_and_truncation() -> Result<()> {
    for (flags, expected) in [
        (0, [0, 128, 128, 0]),
        (1, [0, 0, 128, 128]),
        (4, [255, 127, 127, 255]),
    ] {
        let mut batch = Batch::default();
        batch.psd("group".into(), &sample(flags, b"over"))?;
        let mask = batch.items.last().unwrap();
        let layer = mask.layer.as_ref().unwrap();
        assert_eq!(layer.blend, "psdGroupMask");
        assert_eq!(layer.folders[0].blend, "overlay");
        let img = image::load_from_memory(&mask.first().bytes)?.to_rgba8();
        assert_eq!([1, 2, 5, 6].map(|x| img[(x, 2)][3]), expected);
        assert!(batch.notices.join("\n").contains("1 个组蒙版"));
    }
    let mut disabled = Batch::default();
    disabled.psd("group".into(), &sample(2, b"norm"))?;
    assert_eq!(disabled.items.len(), 3);
    let mut broken = sample(0, b"norm");
    *broken.last_mut().unwrap() = 0;
    let len = broken.len();
    broken[len - 2] = 254; // malformed last PackBits row
    assert!(Batch::default().psd("broken".into(), &broken).is_err());
    Ok(())
}

#[test]
fn imported_folder_composites_before_mask_and_blend() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("test.aaproj");
    crate::editor::create(&path)?;
    let mut doc = Document::open(&path)?;
    doc.scene_mut()["setup"]["camera"] = json!({"x":0,"y":0,"width":8,"height":4,"zoom":1});
    let mut batch = Batch::default();
    batch.psd("masked".into(), &sample(0, b"scrn"))?;
    batch.commit(&mut doc, "prop", true, 25.)?;
    let idx = doc
        .objs()
        .iter()
        .position(|o| o["blendMode"] == "psdGroupMask")
        .unwrap();
    let folder = doc
        .objs()
        .iter()
        .position(|o| o["id"] == doc.objs()[idx]["parentId"])
        .unwrap();
    assert_eq!(doc.objs()[folder]["blendMode"], "screen");
    let mut gpu = Renderer::headless(8, 4)?;
    let mut check = |d: &Document, inside: [u8; 3], outside: [u8; 3]| -> Result<()> {
        gpu.draw_scene(d.root(), &d.p, d.scene(), 0., false);
        let pixels = gpu.pixels()?;
        for (x, want) in [(0, outside), (3, inside), (7, outside)] {
            let start = (16 + x) * 4;
            for (got, target) in pixels[start..start + 3].iter().zip(want) {
                assert!(
                    got.abs_diff(target) <= 2,
                    "x={x}, {:?} != {want:?}",
                    &pixels[start..start + 3]
                );
            }
        }
        Ok(())
    };
    check(&doc, [128, 0, 255], [0, 0, 255])?;
    doc.scene_mut()["setup"]["objects"][folder]["blendMode"] = json!("normal");
    check(&doc, [128, 0, 127], [0, 0, 255])?;
    doc.scene_mut()["setup"]["objects"][idx]["visible"] = json!(false);
    check(&doc, [255, 0, 0], [255, 0, 0])?;
    Ok(())
}

#[test]
fn blend_keys_match_reference_pixels_at_full_and_half_opacity() -> Result<()> {
    let mut gpu = Renderer::headless(8, 8)?;
    let mut scene = json!({"setup":{"camera":{"x":0,"y":0,"width":8,"height":8},"objects":[
        {"id":"base","type":"prop","color":"#40a0e0","width":8,"height":8},
        {"id":"src","type":"prop","color":"#c06020","width":8,"height":8,"zIndex":1}
    ]}});
    let mut degraded = Default::default();
    for (key, expected) in [
        (b"mul ", [48u8, 60, 28]),
        (b"scrn", [208, 196, 228]),
        (b"over", [96, 137, 201]),
        (b"hLit", [161, 120, 56]),
        (b"sLit", [96, 145, 204]),
        (b"dark", [64, 96, 32]),
        (b"lite", [192, 160, 224]),
        (b"diff", [128, 64, 192]),
        (b"smud", [160, 136, 200]),
        (b"lddg", [255, 255, 255]),
        (b"lbrn", [1, 1, 1]),
        (b"div ", [255, 255, 255]),
        (b"idiv", [1, 3, 8]),
    ] {
        let mode = blend_mode(key, false, &mut degraded);
        scene["setup"]["objects"][1]["blendMode"] = json!(mode);
        for alpha in [1., 0.5] {
            scene["setup"]["objects"][1]["alpha"] = json!(alpha);
            gpu.draw_scene(Path::new("."), &V::Null, &scene, 0., false);
            let pixels = gpu.pixels()?;
            for i in 0..3 {
                let want = (alpha * expected[i] as f32 + (1. - alpha) * [64., 160., 224.][i])
                    .round() as u8;
                assert!(
                    pixels[144 + i].abs_diff(want) <= 2,
                    "{mode} {alpha}: {:?} vs {want}",
                    &pixels[144..147]
                );
            }
        }
    }
    assert!(degraded.is_empty());
    assert_eq!(blend_mode(b"hue ", false, &mut degraded), "normal");
    assert_eq!(degraded.len(), 1);
    Ok(())
}

#[test]
fn isolated_blends_preserve_source_over_transparent_backdrop() -> Result<()> {
    let mut gpu = Renderer::headless(8, 8)?;
    gpu.transparent_output = true;
    let mut scene = json!({"setup":{"camera":{"x":0,"y":0,"width":8,"height":8},"objects":[
        {"id":"src","type":"prop","color":"#c06020","width":8,"height":8,"alpha":0.5}
    ]}});
    for mode in ["multiply", "screen", "overlay", "colorBurn", "difference"] {
        scene["setup"]["objects"][0]["blendMode"] = json!(mode);
        gpu.draw_scene(Path::new("."), &V::Null, &scene, 0., false);
        let pixels = gpu.pixels()?;
        for (got, want) in pixels[144..148].iter().zip([96, 48, 16, 128]) {
            assert!(got.abs_diff(want) <= 1, "{mode}: {:?}", &pixels[144..148]);
        }
    }
    Ok(())
}

#[test]
fn group_clip_chain_restores_sibling_base_and_bakes_group_mask() -> Result<()> {
    for clip in [false, true] {
        let mut batch = Batch::default();
        batch.psd("chain".into(), &fixture(0, b"pass", clip, true, &[0, 0]))?;
        let tail = batch.items.last().unwrap();
        let img = image::load_from_memory(&tail.first().bytes)?.to_rgba8();
        let layer = tail.layer.as_ref().unwrap();
        assert!(layer.visible && layer.folders.is_empty());
        if clip {
            assert_eq!(img[(0, 0)][3], 255);
            assert_eq!(layer.alpha, 128. / 255.);
            assert_eq!(
                batch.items[1].layer.as_ref().unwrap().folders[0].alpha,
                layer.alpha
            );
        } else {
            assert_eq!([img[(0, 0)][3], img[(3, 2)][3]], [0, 128]);
        }
        assert!(batch.notices.join(" ").contains("隔离组"));
    }
    let mut batch = Batch::default();
    batch.psd("pass".into(), &sample(2, b"pass"))?;
    assert_eq!(
        batch.items[1].layer.as_ref().unwrap().folders[0].blend,
        "passThrough"
    );
    Ok(())
}

#[test]
fn density_feather_across_mask_boundary_and_invalid_parameters() -> Result<()> {
    let mut params = vec![3, 128];
    params.extend(1f64.to_be_bytes());
    let mut batch = Batch::default();
    batch.psd("soft".into(), &fixture(16, b"norm", false, false, &params))?;
    let img = image::load_from_memory(&batch.items.last().unwrap().first().bytes)?.to_rgba8();
    assert!(img[(1, 2)][3] > 127 && img[(1, 2)][3] < img[(2, 2)][3]);
    assert!(img[(3, 2)][3] <= 192);
    for f in [f64::NAN, -1.] {
        params.truncate(2);
        params.extend(f.to_be_bytes());
        assert!(
            Batch::default()
                .psd("bad".into(), &fixture(16, b"norm", false, false, &params))
                .is_err()
        );
    }
    assert!(
        Batch::default()
            .psd("bad".into(), &fixture(16, b"norm", false, false, &[2]))
            .is_err()
    );
    Ok(())
}
