use super::*;
#[test]
fn gpu_mask_and_seek() -> anyhow::Result<()> {
    use crate::{render::Renderer, timeline::*};
    let mut s = blank("s", "test");
    s["setup"]["camera"] = json!({"x":50,"y":50,"width":100,"height":100,"zoom":1});
    s["setup"]["objects"] = json!([
        {"id":"bg","type":"prop","x":50,"y":50,"color":"#0000ff","width":100,"height":100},
        {"id":"r","type":"prop","x":50,"y":50,"color":"#ff0000","width":100,"height":100,"zIndex":1},
        {"id":"m2","type":"mask","x":50,"y":50,"shape":"rectangle","targetIds":["r"],"width":10,"height":50},
        {"id":"m","type":"mask","x":50,"y":50,"shape":"ellipse","targetIds":["r"],"width":30,"height":30}
    ]);
    s["script"] = json!([{"type":"action","duration":1000,"actions":[{"type":"tween_transform","category":"duration","target":"m","slotSpan":1,"params":{"x":100}}]}]);
    let p = json!({});
    let mut r = Renderer::headless(100, 100)?;
    for (t, color) in [(0., [255, 0, 0]), (500., [0, 0, 255]), (0., [255, 0, 0])] {
        r.draw(
            std::path::Path::new("."),
            &p,
            &evaluate(std::path::Path::new("."), &p, &s, t, false),
        );
        let px = r.pixels()?;
        assert_eq!(px[20200..20203], color);
        assert_eq!(px[20240..20243], [0, 0, 255]);
        assert_eq!(px[0..3], [0, 0, 255]);
    }
    Ok(())
}

#[test]
fn gpu_xfl_mask_union_tracks_temporary_detach_and_seek() -> anyhow::Result<()> {
    use crate::render::Renderer;
    use std::path::Path;

    let mut renderer = Renderer::headless(64, 64)?;
    let scene = json!({"setup":{"camera":{"x":32,"y":32,"width":64,"height":64},"objects":[
        {"id":"bg","type":"prop","x":32,"y":32,"width":64,"height":64,"color":"#0000ff"},
        {"id":"fg","type":"prop","x":32,"y":32,"width":64,"height":64,"color":"#ff0000","zIndex":1},
        {"id":"layer","type":"composite","compositeMode":"entity"},
        {"id":"left","type":"mask","parentId":"layer","aaMaskGroup":"layer","targetIds":["fg"],"x":16,"y":32,"width":32,"height":64},
        {"id":"right","type":"mask","parentId":"layer","aaMaskGroup":"layer","targetIds":["fg"],"x":48,"y":32,"width":32,"height":64}
    ]},"script":[
        {"type":"action","duration":500,"actions":[]},
        {"type":"action","duration":500,"actions":[{"type":"set_scene_structure","params":{"operations":[
            {"kind":"group","groupId":"temporary","memberIds":["right"]}
        ]}}]}
    ]});
    for (time, covered) in [
        (499., true),
        (500., false),
        (1000., true),
        (700., false),
        (499., true),
    ] {
        renderer.draw_scene(Path::new("."), &V::Null, &scene, time, false);
        let pixels = renderer.pixels()?;
        let hit = renderer.hits.iter().find(|hit| hit.id == "fg").unwrap();
        for x in [16, 48] {
            let pixel = (32 * 64 + x) * 4;
            assert_eq!(
                &pixels[pixel..pixel + 3],
                if covered { &[255, 0, 0] } else { &[0, 0, 255] },
            );
            assert_eq!(hit.covers(x as f32 / 64., 0.5), covered);
        }
    }
    Ok(())
}

#[test]
fn gpu_multiply_blends_with_backdrop() -> anyhow::Result<()> {
    use crate::{render::Renderer, timeline::evaluate};
    let s = json!({"setup":{"camera":{"x":0,"y":0,"width":10,"height":10},"objects":[
        {"id":"bg","type":"prop","width":10,"height":10,"color":"#0080ff"},
        {"id":"fg","type":"prop","width":10,"height":10,"color":"#ff8000","zIndex":1,"blendMode":"multiply","alpha":0.5}
    ]}});
    let root = std::path::Path::new(".");
    let mut gpu = Renderer::headless(10, 10)?;
    gpu.draw(root, &V::Null, &evaluate(root, &V::Null, &s, 0., false));
    let px = gpu.pixels()?;
    for (v, want) in px[220..223].iter().zip([0, 96, 128]) {
        assert!(v.abs_diff(want) <= 1, "{:?}", &px[220..223]);
    }
    Ok(())
}

#[test]
fn effects_render_and_seek_deterministically() -> anyhow::Result<()> {
    use crate::{render::Renderer, timeline::evaluate};
    let root = std::path::Path::new(".");
    let mut gpu = Renderer::headless(64, 64)?;
    for kind in [
        "wave",
        "ribbon",
        "petrify",
        "shatter",
        "glow",
        "motion_blur",
    ] {
        let s = json!({"setup":{"camera":{"x":0,"y":0,"width":64,"height":64},"objects":[
            {"type":"prop","id":"p","color":"#ffcc55","shape":"ellipse","width":36,"height":36,"animations":{"fx":{"loop":true,"tracks":[{"trackType":"effect","effectParams":{"type":kind}}]}},"initialAnimations":[{"name":"fx"}]}
        ]}});
        let mut frames = vec![];
        for t in [400., 800., 400.] {
            gpu.draw(root, &V::Null, &evaluate(root, &V::Null, &s, t, false));
            frames.push(gpu.pixels()?);
        }
        assert!(frames[0] == frames[2], "{kind} seek mismatch");
        if matches!(kind, "glow" | "motion_blur") {
            assert!(frames[0] == frames[1], "{kind} is a static filter");
        } else {
            assert!(frames[0] != frames[1], "{kind} should change");
        }
    }
    Ok(())
}

#[test]
fn gpu_stack_order_mute_and_alpha() -> anyhow::Result<()> {
    use crate::{render::Renderer, timeline::evaluate};
    let mut gpu = Renderer::headless(128, 128)?;
    let root = std::path::Path::new(".");
    let mut run = |kinds: &[&str], mute: usize| -> anyhow::Result<Vec<u8>> {
        let tracks=kinds.iter().enumerate().map(|(i,k)|json!({"trackType":"effect","aaMuted":i==mute,"effectParams":{"type":k,"size":10,"color":"#ff0000","amplitude":8,"velocity":12,"intensity":1}})).collect::<Vec<_>>();
        let s = json!({"setup":{"camera":{"x":0,"y":0,"width":128,"height":128},"objects":[
            {"type":"prop","id":"a","width":54,"height":54,"shape":"ellipse","alpha":0.6,"color":"#33ff33","initialAnimations":[{"name":"stack"}],"animations":{"stack":{"tracks":tracks}}}
        ]}});
        gpu.draw(root, &V::Null, &evaluate(root, &V::Null, &s, 790., false));
        gpu.pixels()
    };
    let stack = run(&["glow", "petrify"], 99)?;
    assert!(stack != run(&["petrify", "glow"], 99)?);
    assert!(stack != run(&["petrify"], 99)?);
    assert!(run(&["wave", "glow", "petrify"], 0)? == stack);
    let all = [
        "wave",
        "ribbon",
        "petrify",
        "motion_blur",
        "glow",
        "shatter",
    ];
    let pixels = run(&all, 99)?;
    for i in 0..all.len() {
        assert!(pixels != run(&all, i)?, "missing {}", all[i]);
    }
    assert!(pixels == run(&all, 99)?);
    Ok(())
}
#[test]
fn composite_glsl_pixel_reference() -> anyhow::Result<()> {
    use crate::{render::Renderer, timeline::evaluate};
    let root = std::path::Path::new(".");
    let mut gpu = Renderer::headless(64, 64)?;
    let mut errors = vec![];
    for (name, reference) in [
        ("glow", include_bytes!("../../data/calibration/glow.rgb")),
        (
            "motion-blur",
            include_bytes!("../../data/calibration/motion-blur.rgb"),
        ),
        (
            "glow_motion-blur",
            include_bytes!("../../data/calibration/glow_motion-blur.rgb"),
        ),
        (
            "motion-blur_glow",
            include_bytes!("../../data/calibration/motion-blur_glow.rgb"),
        ),
        (
            "alpha_glow",
            include_bytes!("../../data/calibration/alpha_glow.rgb"),
        ),
        (
            "alpha_motion-blur",
            include_bytes!("../../data/calibration/alpha_motion-blur.rgb"),
        ),
        (
            "alpha_glow_motion-blur",
            include_bytes!("../../data/calibration/alpha_glow_motion-blur.rgb"),
        ),
        (
            "alpha_motion-blur_glow",
            include_bytes!("../../data/calibration/alpha_motion-blur_glow.rgb"),
        ),
    ] {
        let transparent = name.starts_with("alpha_");
        let alpha = if transparent { 128. / 255. } else { 1. };
        let tracks=name.trim_start_matches("alpha_").split('_').map(|kind|{
            let params=if kind=="glow"{json!({"type":"glow","color":"#00ff00","size":if transparent{7}else{4},"intensity":2})}
            else if transparent{json!({"type":"motion_blur","velocityX":5.5,"velocityY":-3.25,"kernelSize":7})}
            else{json!({"type":"motion_blur","velocity":8,"kernelSize":5})};
            json!({"trackType":"effect","effectParams":params})
        }).collect::<Vec<_>>();
        let s = json!({"setup":{"camera":{"x":32,"y":32,"width":64,"height":64},"objects":[
            {"id":"black","type":"prop","x":32,"y":32,"width":64,"height":64,"color":"#000000","zIndex":-1},
            {"id":"g","type":"composite","compositeMode":"entity","animations":{"run":{"tracks":tracks}},"initialAnimations":[{"name":"run"}]},
            {"id":"a","type":"prop","parentId":"g","alpha":alpha,"x":26,"y":32,"width":20,"height":16,"color":"#ff0000"},
            {"id":"b","type":"prop","parentId":"g","alpha":alpha,"x":38,"y":32,"width":20,"height":16,"color":"#0000ff","zIndex":1}
        ]}});
        gpu.draw(root, &V::Null, &evaluate(root, &V::Null, &s, 500., false));
        let pixels = gpu.pixels()?;
        let diff = pixels
            .chunks_exact(4)
            .flat_map(|v| &v[..3])
            .zip(reference)
            .map(|(a, b)| a.abs_diff(*b))
            .collect::<Vec<_>>();
        let max = *diff.iter().max().unwrap();
        let mae = diff.iter().map(|x| *x as f64).sum::<f64>() / diff.len() as f64;
        println!(
            "{name} max {max}, MAE {mae:.5}, changed channels {}",
            diff.iter().filter(|v| **v > 0).count()
        );
        if max > 2 || mae > 0.05 {
            errors.push(name);
        }
    }
    assert!(errors.is_empty(), "{errors:?}");
    Ok(())
}

#[test]
fn stone_glsl_pixel_reference() -> anyhow::Result<()> {
    use crate::{render::Renderer, timeline::evaluate};
    let root = std::path::Path::new(".");
    let mut gpu = Renderer::headless(64, 64)?;
    let s = json!({"setup":{"camera":{"x":0,"y":0,"width":64,"height":64},"objects":[
        {"id":"p","type":"prop","width":64,"height":64,"color":"#f9b14b","initialAnimations":[{"name":"stone"}],
        "animations":{"stone":{"tracks":[{"trackType":"effect","effectParams":{"type":"petrify","duration":1000,"intensity":1,"seed":0.25}}]}}}
    ]}});
    gpu.draw(root, &V::Null, &evaluate(root, &V::Null, &s, 500., false));
    let pixels = gpu.pixels()?;
    let reference = include_bytes!("../../data/calibration/stone.rgb");
    let diff = pixels
        .chunks_exact(4)
        .flat_map(|v| &v[..3])
        .zip(reference)
        .map(|(a, b)| a.abs_diff(*b))
        .collect::<Vec<_>>();
    let max = *diff.iter().max().unwrap();
    let mae = diff.iter().map(|v| *v as f64).sum::<f64>() / diff.len() as f64;
    println!(
        "stone max {max}, MAE {mae:.5}, changed channels {}",
        diff.iter().filter(|v| **v > 0).count()
    );
    assert!(mae < 0.1, "stone MAE {mae}, max {max}");
    Ok(())
}

#[test]
fn nested_group_opacity_mask_and_order() -> anyhow::Result<()> {
    use crate::{render::Renderer, timeline::evaluate};
    let root = std::path::Path::new(".");
    let mut gpu = Renderer::headless(64, 64)?;
    let mut s = json!({"setup":{"camera":{"x":32,"y":32,"width":64,"height":64},"objects":[
        {"id":"bg","type":"prop","width":64,"height":64,"x":32,"y":32,"color":"#000000","zIndex":-1},
        {"id":"outer","type":"composite","compositeMode":"entity","rotation":std::f64::consts::FRAC_PI_2,"flipX":true,"x":32,"y":32,"alpha":0.5,"scaleX":1.5,
         "animations":{"fx":{"tracks":[{"trackType":"effect","effectParams":{"type":"glow","size":4,"color":"#00ff00"}}]}},"initialAnimations":[{"name":"fx"}]},
        {"id":"inner","type":"composite","compositeMode":"entity","parentId":"outer","alpha":0.5,
         "animations":{"fx":{"tracks":[{"trackType":"effect","effectParams":{"type":"motion_blur","velocity":4}}]}},"initialAnimations":[{"name":"fx"}]},
        {"id":"a","type":"prop","parentId":"inner","width":16,"height":16,"color":"#ff0000","x":-4},
        {"id":"b","type":"prop","parentId":"inner","width":16,"height":16,"color":"#0000ff","x":4,"zIndex":1},
        {"id":"mask","type":"mask","shape":"rectangle","x":30,"y":32,"width":20,"height":64,"targetIds":["outer"]},
        {"id":"cover","type":"prop","width":4,"height":4,"x":32,"y":23,"color":"#ffffff","zIndex":10}
    ]}});
    let render = |gpu: &mut Renderer, s: &V| {
        gpu.draw(root, &V::Null, &evaluate(root, &V::Null, s, 500., false));
        gpu.pixels()
    };
    let p = render(&mut gpu, &s)?;
    let pixel = |x: usize, y: usize| &p[(y * 64 + x) * 4..(y * 64 + x) * 4 + 3];
    assert_eq!(pixel(32, 32), [0, 64, 64]);
    assert_eq!(pixel(32, 43)[0], 64);
    assert_eq!(pixel(32, 43)[2], 0);
    assert_eq!(pixel(32, 23), [255, 255, 255]);
    assert!(pixel(23, 32)[1] > 0);
    assert_eq!(pixel(40, 32), [0, 0, 0]);
    s["setup"]["objects"][2]["visible"] = json!(false);
    let other = render(&mut gpu, &s)?;
    assert_eq!(&other[8320..8323], [0, 0, 0]);
    s["setup"]["objects"][2]["visible"] = json!(true);
    assert!(p == render(&mut gpu, &s)?);
    Ok(())
}

#[test]
fn mesh_pixel_reference() -> anyhow::Result<()> {
    use crate::{render::Renderer, timeline::evaluate};
    let root = std::path::Path::new(".");
    let mut gpu = Renderer::headless(96, 96)?;
    let mut draw = |effect: V, stacked: bool, alpha: f32| -> anyhow::Result<Vec<u8>> {
        let mut tracks = vec![json!({"trackType":"effect","effectParams":effect})];
        if stacked {
            tracks.push(
                json!({"trackType":"effect","effectParams":{"type":"motion_blur","velocity":0}}),
            );
        }
        let scene = json!({"setup":{"camera":{"x":0,"y":0,"width":96,"height":96},"objects":[
            {"id":"bg","type":"prop","width":96,"height":96,"color":"#000000","zIndex":-1},
            {"id":"p","type":"prop","width":48,"height":24,"color":"#ff0000","alpha":alpha,
            "animations":{"a":{"tracks":tracks}},"initialAnimations":[{"name":"a"}]}
        ]}});
        gpu.draw(
            root,
            &V::Null,
            &evaluate(root, &V::Null, &scene, 375., false),
        );
        gpu.pixels()
    };
    // Independently interpolate the reference plane's displaced rows or columns.
    for (kind, power, step) in [("wave", 1, 0.5), ("ribbon", 2, 0.31)] {
        for direction in ["horizontal", "vertical"] {
            let fx = json!({"type":kind,"segments":6,"direction":direction,"amplitude":9.25,
                "speed":1,"frequency":1,"phaseScale":step});
            let pixels = draw(fx.clone(), false, 1.)?;
            let layered = draw(fx, true, 1.)?;
            assert!(pixels == layered, "{kind} {direction} intermediate");
            let offset = |node: f64| {
                (0.375 * std::f64::consts::TAU + node * step).sin() * 9.25 * (node / 6.).powi(power)
            };
            for (i, pixel) in pixels.chunks_exact(4).enumerate() {
                let x = (i % 96) as f64 - 47.5;
                let y = (i / 96) as f64 - 47.5;
                let (axis, t, half) = if direction == "horizontal" {
                    (x, (y + 12.) / 4., 24.)
                } else {
                    (y, (x + 24.) / 8., 12.)
                };
                let delta = offset(t.floor()) * (1. - t.fract()) + offset(t.ceil()) * t.fract();
                let edge = (axis - delta).abs() - half;
                if edge.abs() > 0.005 {
                    assert_eq!(
                        pixel[0] > 127,
                        (0.0..6.).contains(&t) && edge < 0.,
                        "{kind} {direction} {x},{y}"
                    );
                }
            }
        }
    }
    for fx in [
        json!({"type":"shatter","aaFragments":true,"pieceCount":13,"explodeForce":18}),
        json!({"type":"ribbon","direction":"both","amplitude":19,"phaseScale":2}),
        json!({"type":"glow","size":5,"color":"#00ff00"}),
    ] {
        let direct = draw(fx.clone(), false, 0.5)?;
        let staged = draw(fx.clone(), true, 0.5)?;
        let max = direct
            .iter()
            .zip(staged)
            .map(|(a, b)| a.abs_diff(b))
            .max()
            .unwrap();
        assert!(max <= 2, "{fx} max error {max}");
    }
    Ok(())
}

#[test]
fn scene_pixel_reference() -> anyhow::Result<()> {
    use crate::{render::Renderer, timeline::evaluate};
    let root = std::path::Path::new(".");
    let mut gpu = Renderer::headless(128, 80)?;
    let reference =
        image::load_from_memory(include_bytes!("../../data/calibration/scene.png"))?.to_rgba8();
    let scene = json!({"setup":{"camera":{"x":70,"y":44,"width":128,"height":80},"objects":[
        {"id":"sky","type":"prop","x":70,"y":44,"width":128,"height":80,"color":"#172342","zIndex":-2},
        {"id":"floor","type":"prop","x":70,"y":68,"width":128,"height":32,"color":"#286764","zIndex":-1},
        {"id":"group","type":"composite","compositeMode":"union","x":68,"y":41,"rotation":0.19,
         "animations":{"a":{"tracks":[{"trackType":"effect","effectParams":{"type":"breathe"}}]}},"initialAnimations":[{"name":"a"}]},
        {"id":"blue","parentId":"group","type":"prop","x":-9,"y":1,"width":58,"height":31,"color":"#628aff","alpha":0.75},
        {"id":"gold","parentId":"group","type":"prop","x":10,"y":2,"width":52,"height":26,"color":"#ffb546","alpha":0.8,"zIndex":1,
         "animations":{"a":{"tracks":[{"trackType":"effect","effectParams":{"type":"float"}},{"trackType":"effect","effectParams":{"type":"shatter","pieceCount":5,"explodeForce":10,"duration":1500}}]}},"initialAnimations":[{"name":"a"}]},
        {"id":"red","parentId":"group","type":"prop","x":19,"y":-6,"width":13,"height":22,"color":"#ff6379","alpha":0.6,"zIndex":2},
        {"id":"bar","type":"prop","x":70,"y":60,"width":116,"height":6,"color":"#92fdf2","alpha":0.7,"zIndex":3},
        {"id":"clip","type":"mask","x":68.5,"y":60,"width":83,"height":12,"targetIds":["bar"],"shape":"rectangle"}
    ]}});
    let mut failed = false;
    for i in 0..5 {
        let ms = i as f32 * 375.;
        let frame = evaluate(root, &V::Null, &scene, ms, false);
        gpu.draw(root, &V::Null, &frame);
        let pixels = gpu.pixels()?;
        let expected = &reference.as_raw()[i * 128 * 80 * 4..(i + 1) * 128 * 80 * 4];
        let diff = pixels
            .iter()
            .zip(expected)
            .map(|(a, b)| a.abs_diff(*b))
            .collect::<Vec<_>>();
        let max = diff.iter().max().unwrap();
        let mae = diff.iter().map(|v| *v as f64).sum::<f64>() / diff.len() as f64;
        let outliers = diff
            .chunks_exact(4)
            .filter(|p| p.iter().any(|v| *v > 2))
            .count();
        println!("scene {ms}ms max {max} MAE {mae:.5} pixels >2 {outliers}");
        failed |= mae > 0.15 || outliers > 0;
    }
    assert!(!failed);
    Ok(())
}

#[test]
fn ballistic_shards_seek_and_seed() -> anyhow::Result<()> {
    use crate::{render::Renderer, timeline::evaluate};
    let root = std::path::Path::new(".");
    let mut gpu = Renderer::headless(160, 120)?;
    let mut draw = |seed: u32, ms: f32, force: f32| -> anyhow::Result<Vec<u8>> {
        let scene = json!({"setup":{"camera":{"x":0,"y":0,"width":160,"height":120},"objects":[
          {"id":"bg","type":"prop","width":160,"height":120,"color":"#000000","zIndex":-1},
          {"id":"p","type":"prop","width":72,"height":24,"color":"#ffffff",
           "animations":{"a":{"tracks":[{"trackType":"effect","effectParams":{"type":"shatter","aaFragments":true,"aaSeed":seed,"pieceCount":3,"explodeForce":force}}]}},"initialAnimations":[{"name":"a"}]}
        ]}});
        gpu.draw(root, &V::Null, &evaluate(root, &V::Null, &scene, ms, false));
        gpu.pixels()
    };
    let a = draw(1, 750., 25.)?;
    assert!(a != draw(17, 750., 25.)?);
    assert!(a != draw(1, 750., 0.)?);
    assert!(
        a.chunks_exact(4)
            .enumerate()
            .any(|(i, p)| p[0] > 0 && !(44..116).contains(&(i % 160)))
    );
    assert!(draw(1, 1500., 25.)?.chunks_exact(4).all(|p| p[0] == 0));
    assert!(a == draw(1, 750., 25.)?);
    assert!(draw(1, 0., 25.)? == draw(17, 0., 25.)?);
    Ok(())
}
#[test]
fn audit_gpu_screen_modes_and_feather() -> anyhow::Result<()> {
    use crate::{render::Renderer, timeline::*};
    let root = std::path::Path::new(".");
    let mut gpu = Renderer::headless(100, 100)?;
    let mut scene = json!({"setup":{"camera":{"x":0,"y":0,"width":100,"height":100},"objects":[{"type":"prop","id":"base","width":100,"height":100,"color":"#808080"},{"type":"screen_effect","id":"fx","zIndex":1,"params":{"lightColor":"#808080","holeWidth":80,"holeHeight":80,"openRatio":1,"baseColor":"#000000"}}]}});
    let mut draw = |mode: &str, falloff: &str, feather: f32| -> anyhow::Result<Vec<u8>> {
        let q = &mut scene["setup"]["objects"][1]["params"];
        q["lightMode"] = json!(mode);
        q["lightFalloff"] = json!(falloff);
        q["feather"] = json!(feather);
        gpu.draw(root, &V::Null, &evaluate(root, &V::Null, &scene, 0., false));
        Ok(gpu.pixels()?)
    };
    let flat = draw("", "", 0.)?;
    let soft = draw("", "", 10.)?;
    let add = draw("additive", "linear", 0.)?;
    let screen = draw("soft", "linear", 0.)?;
    let quad = draw("additive", "quadratic", 0.)?;
    let smooth = draw("additive", "smooth", 0.)?;
    let pix = |v: &[u8], x: usize| v[(5000 + x) * 4];
    assert_eq!(pix(&flat, 50), 128);
    assert_eq!(pix(&flat, 99), 0);
    assert!(pix(&soft, 85) < pix(&flat, 85));
    assert!(pix(&add, 50) > pix(&screen, 50));
    assert!(pix(&screen, 50) > 128);
    assert!(pix(&quad, 70) < pix(&add, 70));
    assert!(pix(&smooth, 60) > pix(&add, 60));
    assert_eq!(pix(&add, 99), 128);
    Ok(())
}

#[test]
fn audit_gpu_lamp_composition_flicker_and_opt_out() -> anyhow::Result<()> {
    use crate::{render::Renderer, timeline::*};
    let root = std::path::Path::new(".");
    let mut gpu = Renderer::headless(100, 100)?;
    let mut scene = json!({"setup":{"camera":{"x":0,"y":0,"width":100,"height":100},"objects":[{"type":"prop","id":"base","width":100,"height":100,"color":"#808080"},{"type":"light","id":"r","lightColor":"#ff0000","lightRadius":40,"lightIntensity":0.5,"flicker":1},{"type":"light","id":"b","lightColor":"#0000ff","lightRadius":40,"lightIntensity":0.5}]}});
    let mut draw = |s: &V, t: f32| -> anyhow::Result<Vec<u8>> {
        gpu.draw(root, &V::Null, &evaluate(root, &V::Null, s, t, false));
        Ok(gpu.pixels()?)
    };
    let a = draw(&scene, 0.)?;
    let b = draw(&scene, 160.)?;
    let i = 5050 * 4;
    assert!(a[i] > a[i + 1] && a[i + 2] > a[i + 1]);
    assert!(a[i] > a[i + 4 * 42]);
    assert_ne!(a[i], b[i]);
    assert_eq!(a, draw(&scene, 0.)?);
    scene["setup"]["objects"][0]["receiveLighting"] = json!(false);
    assert_eq!(&draw(&scene, 0.)?[i..i + 3], &[128, 128, 128]);
    Ok(())
}
