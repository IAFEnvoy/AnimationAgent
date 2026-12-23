use super::*;
use crate::{effects, render::Renderer, timeline::evaluate};
use std::path::Path;

fn scene(tracks: Vec<V>) -> V {
    json!({"setup":{"camera":{"x":0,"y":0,"width":16,"height":16},"objects":[
       {"id":"bg","type":"prop","width":16,"height":16,"color":"#000000","zIndex":-1},
       {"id":"group","type":"composite","compositeMode":"entity","alpha":0.5,
        "animations":{"a":{"tracks":tracks}},"initialAnimations":[{"name":"a"}]},
       {"id":"fg","type":"prop","parentId":"group","width":8,"height":8,"color":"#ff0000"}
    ]}})
}
fn track(p: V) -> V {
    json!({"trackType":"effect","effectParams":p})
}
fn invert() -> V {
    effects::snapshot()
        .plugins
        .values()
        .find(|p| p.id.ends_with(".invert"))
        .unwrap()
        .params()
}
#[test]
fn plugin_pixel_pass_roundtrip() -> anyhow::Result<()> {
    let mut gpu = Renderer::headless(16, 16)?;
    let root = Path::new(".");
    let mut run = |tracks| -> anyhow::Result<[u8; 3]> {
        gpu.draw(
            root,
            &V::Null,
            &evaluate(root, &V::Null, &scene(tracks), 1500., false),
        );
        assert!(gpu.warning.is_empty(), "{}", gpu.warning);
        let pixels = gpu.pixels()?;
        assert_eq!(&pixels[..3], &[0, 0, 0]);
        Ok(pixels[544..547].try_into().unwrap())
    };
    let inv = track(invert());
    let plain = run(vec![])?;
    assert_eq!(plain, [128, 0, 0]);
    assert_eq!(run(vec![inv.clone()])?, [0, 128, 128]);
    assert_eq!(run(vec![inv.clone(), inv.clone()])?, plain);
    let mut half = invert();
    half["values"]["amount"] = json!(0.5);
    assert_eq!(run(vec![track(half)])?, [64, 64, 64]);
    let glow = track(json!({"type":"glow","size":2,"intensity":2}));
    assert_eq!(
        run(vec![glow.clone(), inv.clone(), inv.clone()])?,
        run(vec![glow])?
    );
    Ok(())
}
#[test]
fn plugin_dependencies_survive_storage_and_missing_effects() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("sample.aaproj");
    let mut params = invert();
    params["digest"] = json!("unavailable");
    params["values"]["future"] = json!(3.25);
    let s = scene(vec![track(params.clone())]);
    let mut native = s.clone();
    native["id"] = json!("sample");
    let data = json!({"meta":{"version":"2.0.0"},"episodes":[{"id":"ep","scenes":[native]}]});
    crate::package::write(&path, &data, None, false)?;
    let reloaded = crate::package::read(&path)?;
    let ep = &reloaded["episodes"][0];
    assert_eq!(
        ep["scenes"][0]["setup"]["objects"][1]["animations"]["a"]["tracks"][0]["effectParams"],
        params
    );
    let mut gpu = Renderer::headless(16, 16)?;
    assert!(gpu.check_plugins(ep).is_err());
    let root = Path::new(".");
    gpu.draw(root, &V::Null, &evaluate(root, &V::Null, &s, 500., false));
    assert!(gpu.warning.contains("invert"));
    assert_eq!(&gpu.pixels()?[544..547], &[128, 0, 0]);
    let mut disabled = track(params);
    disabled["aaMuted"] = json!(true);
    gpu.check_plugins(&scene(vec![disabled]))?;
    Ok(())
}
#[test]
fn plugin_manifest_rejects_invalid_interfaces() -> anyhow::Result<()> {
    let xml = include_str!("../../../../effects/invert/effect.xml");
    let code = include_str!("../../../../effects/invert/effect.wgsl");
    for bad in [
        xml.replace("api=\"1\"", "api=\"3\""),
        xml.replace("slot=\"0\"", "slot=\"16\""),
        xml.replace("min=\"0\"", "min=\"2\""),
    ] {
        assert!(effects::Plugin::parse(&bad, code).is_err());
    }
    effects::Plugin::parse(xml, &format!("// for test purposes\n{code}"))?;
    assert!(
        effects::Plugin::parse(
            xml,
            &code.replace(
                "let inverted",
                "if color.a > 0. { loop { break; } } let inverted"
            )
        )
        .is_err()
    );
    assert!(effects::Plugin::parse(xml, "bad shader").is_err());
    assert!(
        effects::Plugin::parse(
            xml,
            &format!("{code}\n@group(1) @binding(0) var extra:texture_2d<f32>;")
        )
        .is_err()
    );
    let pixel = effects::Plugin::parse(xml, code)?;
    assert_eq!(
        pixel.digest,
        effects::Plugin::parse(&xml.replace('\n', "\r\n"), code)?.digest
    );
    Ok(())
}

fn packaged(name: &str) -> V {
    effects::snapshot()
        .plugins
        .values()
        .find(|p| p.id == format!("org.animationagent.{name}"))
        .unwrap()
        .params()
}
#[test]
fn plugin_v2_render() -> anyhow::Result<()> {
    let mut gpu = Renderer::headless(16, 16)?;
    let root = Path::new(".");
    let mut draw = |params: Vec<V>, ms| -> anyhow::Result<Vec<u8>> {
        let s = scene(params.into_iter().map(track).collect());
        gpu.draw(root, &V::Null, &evaluate(root, &V::Null, &s, ms, false));
        assert!(gpu.warning.is_empty(), "{}", gpu.warning);
        gpu.pixels()
    };
    let blur = packaged("soft_blur");
    let pixels = draw(vec![blur.clone()], 375.)?;
    let red = |x: usize, y: usize| pixels[(y * 16 + x) * 4];
    assert_eq!([red(3, 3), red(3, 8), red(8, 8)], [8, 32, 128]);
    for name in [
        "float",
        "shake",
        "breathe",
        "squash",
        "jelly",
        "shatter",
        "wave",
        "ribbon",
        "glow",
        "motion_blur",
        "petrify",
        "fragments",
    ] {
        let new = draw(vec![packaged(name)], 375.)?;
        let legacy = if name == "fragments" {
            json!({"type":"shatter","aaFragments":true})
        } else {
            json!({"type":name})
        };
        let old = draw(vec![legacy], 375.)?;
        let delta = new
            .iter()
            .zip(old)
            .map(|(a, b)| a.abs_diff(b))
            .max()
            .unwrap();
        assert!(delta <= 1, "{name}: {delta}");
    }
    let mut motion = packaged("motion_blur");
    motion["values"]["velocityX"] = json!(4.);
    let moving = draw(vec![motion], 375.)?;
    assert_ne!(moving, draw(vec![], 375.)?);
    assert_eq!(
        moving,
        draw(vec![json!({"type":"motion_blur","velocityX":4.})], 375.)?
    );
    let mut wave = packaged("wave");
    wave["values"]["amplitude"] = json!(2.);
    let stack = vec![packaged("breathe"), wave, blur.clone(), invert()];
    let first = draw(stack.clone(), 125.)?;
    assert_ne!(first, draw(stack.clone(), 625.)?);
    assert_eq!(first, draw(stack, 125.)?);
    assert_eq!(draw(vec![blur, invert(), invert()], 375.)?, pixels);
    Ok(())
}

#[test]
fn plugin_graph_branch_merge() -> anyhow::Result<()> {
    let mut gpu = Renderer::headless(16, 16)?;
    let root = Path::new(".");
    let mut draw = |params: Vec<V>| -> anyhow::Result<Vec<u8>> {
        let s = scene(params.into_iter().map(track).collect());
        gpu.draw(root, &V::Null, &evaluate(root, &V::Null, &s, 375., false));
        assert!(gpu.warning.is_empty(), "{}", gpu.warning);
        gpu.pixels()
    };
    let graph = packaged("cross_blur");
    let data = draw(vec![graph.clone()])?;
    let red = |x: usize, y: usize| data[(y * 16 + x) * 4];
    assert_eq!([red(3, 3), red(8, 8)], [0, 128]);
    assert_eq!(red(3, 8), red(8, 3));
    // 0.2 coverage multiplied by 0.5 group opacity gives 25.5 in RGBA8.
    assert!((25..=26).contains(&red(3, 8)));
    let mut identity = graph.clone();
    identity["values"]["amount"] = json!(0);
    assert_eq!(
        draw(vec![graph.clone(), identity.clone(), invert(), invert()])?,
        data
    );
    assert_eq!(draw(vec![identity, graph])?, data);
    Ok(())
}
#[test]
fn plugin_graph_validation() -> anyhow::Result<()> {
    let xml = include_str!("../../../../effects/cross_blur/effect.xml");
    let wgsl = include_str!("../../../../effects/cross_blur/effect.wgsl");
    for bad in [
        xml.replace("horizontal,vertical", "horizontal,merge"),
        xml.replace("horizontal,vertical", "horizontal"),
        xml.replace("horizontal,vertical", "horizontal,vertical,source,source"),
        xml.replace("vertical", "horizontal"),
        xml.replace("source", "unknown"),
        xml.replace("source", "merge"),
    ] {
        assert!(effects::Plugin::parse(&bad, wgsl).is_err(), "{bad}");
    }
    for bad in ["33u", "0u", "u32(ctx.info.y)"] {
        assert!(effects::Plugin::parse(xml, &wgsl.replace("5u", bad)).is_err());
    }
    let v2 = xml
        .split("<pass")
        .next()
        .unwrap()
        .replace("graph", "pixel")
        .replace("profile=\"pixel\"", "profile=\"extended\"")
        + "</effect>";
    effects::Plugin::parse(
        &v2,
        &wgsl
            .replace("aa_input(1u,uv)", "color")
            .replace("aa_input(2u,uv)", "color"),
    )?;
    Ok(())
}

#[test]
fn plugin_graph_texture_install() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path();
    let xml = r#"<effect api="1" profile="graph" kind="graph" id="test.overlay" name="overlay" version="1">
    <texture id="mask"/>
    <pass id="mix" inputs="source,source,source,mask"/>
    </effect>"#;
    let code = "fn aa_effect(c:vec4f,uv:vec2f,ctx:AaContext)->vec4f{return aa_input(3u,uv)*c.a;}";
    std::fs::write(path.join("effect.xml"), xml)?;
    std::fs::write(path.join("effect.wgsl"), code)?;
    let file = path.join("texture_mask.png");
    assert!(effects::Plugin::read(path).is_err());
    let img = image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 255, 0, 128]));
    img.save(&file)?;
    let source = effects::Plugin::read(path)?;
    let output = source.export_graph(
        path,
        &effects::Identity {
            id: "test.texture_copy".into(),
            name: "贴图 & 合成".into(),
            version: "1".into(),
        },
        &source.params(),
        &source.graph.defaults,
    )?;
    std::fs::remove_file(&file)?;
    let fx = effects::Plugin::read(&output)?;
    assert_eq!(fx.graph_family(), source.graph_family());
    let root = tempfile::tempdir()?;
    effects::install_into(&fx, root.path())?;
    let registry = effects::Registry::scan(Some(root.path()));
    let s = scene(vec![track(fx.params())]);
    registry.check(&s)?;
    let mut gpu = Renderer::headless(16, 16)?;
    gpu.set_test_registry(registry);
    let frame = crate::timeline::evaluate_with(path, &V::Null, &s, 0., false, gpu.registry());
    gpu.draw(path, &V::Null, &frame);
    assert!(gpu.warning.is_empty(), "{}", gpu.warning);
    assert_eq!(&gpu.pixels()?[544..547], &[0, 64, 0]);
    let changed = root.path().join(&fx.digest).join("texture_mask.png");
    image::RgbaImage::new(2, 2).save(changed)?;
    assert!(
        effects::Registry::scan(Some(root.path()))
            .check(&s)
            .is_err()
    );
    Ok(())
}

#[test]
fn plugin_graph_reuse_and_storage() -> anyhow::Result<()> {
    let mut xml =
        String::from(r#"<effect api="1" profile="graph" kind="graph" id="test.chain" name="chain" version="1">"#);
    let code = "fn aa_effect(c:vec4f,uv:vec2f,ctx:AaContext)->vec4f{return vec4f(c.a-c.rgb,c.a);}";
    let mut input = "source".to_owned();
    for i in 0..8 {
        xml.push_str(&format!(r#"<pass id="node{i}" inputs="{input}"/>"#));
        input = format!("node{i}");
    }
    let fx = effects::Plugin::parse(&format!("{xml}</effect>"), code)?;
    assert_eq!(fx.graph.plan(&V::Null)?.slots, [0, 1, 0, 1, 0, 1, 0]);
    assert!(
        effects::Plugin::parse(
            &format!(r#"{xml}<pass id="ninth" inputs="node7"/></effect>"#),
            code
        )
        .is_ok()
    );
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("graph.aaproj");
    let mut s = scene(vec![track(fx.params())]);
    s["id"] = json!("test");
    crate::package::write(
        &path,
        &json!({"meta":{"version":"2.0.0"},"episodes":[{"id":"ep","scenes":[s]}]}),
        None,
        false,
    )?;
    let mut registry = effects::Registry::default();
    registry
        .plugins
        .insert(fx.digest.clone(), std::sync::Arc::new(fx));
    let mut gpu = Renderer::headless(16, 16)?;
    gpu.set_test_registry(registry);
    let data = crate::package::read(&path)?;
    let restored = &data["episodes"][0]["scenes"][0];
    assert_eq!(
        restored["setup"]["objects"][1]["animations"],
        s["setup"]["objects"][1]["animations"]
    );
    gpu.check_plugins(restored)?;
    let frame =
        crate::timeline::evaluate_with(dir.path(), &data, restored, 0., false, gpu.registry());
    gpu.draw(dir.path(), &data, &frame);
    assert!(gpu.warning.is_empty(), "{}", gpu.warning);
    assert_eq!(&gpu.pixels()?[544..547], &[128, 0, 0]);
    Ok(())
}

fn lab(nodes: V) -> V {
    let mut fx = packaged("node_lab");
    fx["nodes"] = nodes;
    fx
}
#[test]
fn plugin_feedback_seek_and_reset() -> anyhow::Result<()> {
    let mut gpu = Renderer::headless(16, 16)?;
    let root = Path::new(".");
    let fx = lab(json!([{"id":"trail","inputs":["source","@previous"],"op":1,"amount":0.5}]));
    let s = scene(vec![track(fx)]);
    let p = json!({"meta":{"fps":25}});
    let mut draw = |s: &V, t| -> anyhow::Result<u8> {
        gpu.draw_scene(root, &p, s, t, false);
        assert!(gpu.warning.is_empty(), "{}", gpu.warning);
        Ok(gpu.pixels()?[544])
    };
    assert_eq!(draw(&s, 0.)?, 64);
    assert!((95..=96).contains(&draw(&s, 40.)?));
    let end = draw(&s, 80.)?;
    assert!((111..=112).contains(&end));
    assert_eq!(draw(&s, 80.)?, end);
    assert_eq!(draw(&s, 0.)?, 64);
    assert_eq!(draw(&s, 80.)?, end);
    let mut other = s.clone();
    other["id"] = json!("other");
    assert_eq!(draw(&other, 0.)?, 64);
    Ok(())
}
#[test]
fn plugin_scene_input_and_node_size() -> anyhow::Result<()> {
    let root = Path::new(".");
    let mut gpu = Renderer::headless(16, 16)?;
    let fx = lab(
        json!([{"id":"small","inputs":["@object:other"],"width":4,"height":2},
        {"id":"merge","inputs":["small"],"scale":0.5}]),
    );
    let mut s = scene(vec![track(fx)]);
    s["setup"]["objects"].as_array_mut().unwrap().push(
        json!({"id":"other","type":"prop","color":"#00ff00","width":16,"height":16,"zIndex":-2}),
    );
    gpu.draw_scene(root, &V::Null, &s, 0., false);
    assert!(gpu.warning.is_empty(), "{}", gpu.warning);
    assert_eq!(&gpu.pixels()?[544..547], &[0, 128, 0]);
    assert_eq!(gpu.test_branch_size(), [4, 2]);
    s["setup"]["objects"].as_array_mut().unwrap().pop();
    gpu.draw_scene(root, &V::Null, &s, 0., false);
    assert!(gpu.warning.contains("other"));
    Ok(())
}
#[test]
fn plugin_node_constraints() -> anyhow::Result<()> {
    let registry = effects::snapshot();
    for node in [
        json!({"id":"n","inputs":["n"]}),
        json!({"id":"n","inputs":["source"],"scale":0.0}),
        json!({"id":"n","inputs":["source"],"width":4097,"height":2}),
        json!({"id":"n","inputs":["@object:"]}),
    ] {
        assert!(registry.check(&lab(json!([node]))).is_err());
    }
    let xml = r#"<effect api="1" profile="graph" id="test.graph" name="g" version="1" kind="graph">
        <pass id="a" inputs="source,@previous" scale="0.5"/>
        <pass id="b" inputs="a,@object:second" width="16" height="32"/>
    </effect>"#;
    let fx = effects::Plugin::parse(
        xml,
        include_str!("../../../../effects/node_lab/effect.wgsl"),
    )?;
    let plan = fx.graph.plan(&V::Null)?;
    assert!(plan.feedback);
    assert_eq!(plan.settings[0].scale, 0.5);
    assert_eq!(plan.settings[1].size, Some([16, 32]));
    Ok(())
}

#[test]
fn plugin_node_project_roundtrip() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("nodes.aaproj");
    let fx = lab(json!([
        {"id":"small","scale":0.5,"left":36.5,"top":28,"inputs":["source"]},
        {"id":"trail","width":4,"height":8,"inputs":["small","@previous"],"op":1,"amount":0.5},
        {"id":"finish","inputs":["trail","@object:bg"],"op":2}
    ]));
    let mut s = scene(vec![track(fx.clone())]);
    s["id"] = json!("graph");
    crate::package::write(
        &path,
        &json!({"meta":{"version":"2.0.0"},"episodes":[{"id":"ep","scenes":[s]}]}),
        None,
        false,
    )?;
    let data = crate::package::read(&path)?;
    let restored = &data["episodes"][0]["scenes"][0];
    assert_eq!(
        restored["setup"]["objects"][1]["animations"]["a"]["tracks"][0]["effectParams"],
        fx
    );
    let mut r = Renderer::headless(16, 16)?;
    r.check_plugins(restored)?;
    r.draw_scene(tmp.path(), &data, restored, 120., false);
    assert!(r.warning.is_empty(), "{}", r.warning);
    let first = r.pixels()?;
    r.clear();
    for t in [0., 40., 80., 120.] {
        r.draw_scene(tmp.path(), &data, restored, t, false);
    }
    assert_eq!(first, r.pixels()?);
    Ok(())
}

fn graph_track(inputs: &[&str], op: u32, amount: f32) -> V {
    track(lab(
        json!([{"id":"n","inputs":inputs,"op":op,"amount":amount}]),
    ))
}
fn extra(s: &mut V, id: &str, tracks: Vec<V>) {
    s["setup"]["objects"].as_array_mut().unwrap().push(json!({
        "id":id,"type":"prop","width":16,"height":16,"zIndex":-2,"color":"#00ff00",
        "initialAnimations":[{"name":"a"}],"animations":{"a":{"loop":true,"tracks":tracks}}
    }));
}
#[test]
fn plugin_post_graph_order_and_cycles() -> anyhow::Result<()> {
    let mut r = Renderer::headless(16, 16)?;
    let mut s = scene(vec![graph_track(&["@post:a"], 0, 1.)]);
    extra(&mut s, "a", vec![graph_track(&["@post:z"], 0, 1.)]);
    extra(&mut s, "z", vec![graph_track(&["source"], 4, 1.)]);
    let draw = |r: &mut Renderer, s: &V| -> anyhow::Result<Vec<u8>> {
        r.draw_scene(Path::new("."), &V::Null, s, 0., false);
        Ok(r.pixels()?[544..547].to_vec())
    };
    assert_eq!(draw(&mut r, &s)?, [128, 0, 128]);
    assert!(r.warning.is_empty());
    let set = |s: &mut V, i: usize, input: &str| {
        s["setup"]["objects"][i]["animations"]["a"]["tracks"][0] = graph_track(&[input], 0, 1.);
    };
    set(&mut s, 3, "@object:z");
    assert_eq!(draw(&mut r, &s)?, [0, 128, 0]);
    set(&mut s, 3, "@post:z");
    set(&mut s, 4, "@post:a");
    assert_eq!(draw(&mut r, &s)?, [0, 0, 0]);
    assert!(r.warning.contains("a → z → a"), "{}", r.warning);
    set(&mut s, 4, "@object:a");
    assert_eq!(draw(&mut r, &s)?, [0, 128, 0]);
    assert!(r.warning.is_empty());
    set(&mut s, 1, "@post:group");
    draw(&mut r, &s)?;
    assert!(r.warning.contains("group → group"));
    set(&mut s, 1, "source");
    let fg = &mut s["setup"]["objects"][2];
    fg["animations"] = json!({"a":{"tracks":[graph_track(&["@post:group"],0,1.)]}});
    fg["initialAnimations"] = json!([{"name":"a"}]);
    draw(&mut r, &s)?;
    assert!(r.warning.contains("group → group"));
    Ok(())
}
#[test]
fn plugin_feedback_checkpoints() -> anyhow::Result<()> {
    let mut r = Renderer::headless(16, 16)?;
    let mut s = scene(vec![graph_track(&["@post:dot", "@previous"], 1, 0.75)]);
    extra(
        &mut s,
        "dot",
        vec![
            graph_track(&["source", "@previous"], 1, 0.3),
            json!({"trackType":"transform","duration":1320,"keyframes":[{"time":0,"x":-7},{"time":0.5,"x":7},{"time":1,"x":-7}]}),
        ],
    );
    s["setup"]["objects"][3]["width"] = json!(5);
    let p = json!({"meta":{"fps":25}});
    let draw = |r: &mut Renderer, s: &V, t: u64| -> anyhow::Result<Vec<u8>> {
        r.draw_scene(Path::new("."), &p, s, t as f32 * 40., false);
        assert!(r.warning.is_empty(), "{}", r.warning);
        r.pixels()
    };
    let mut reference = std::collections::BTreeMap::new();
    for tick in 0..=300 {
        r.draw_scene(Path::new("."), &p, &s, tick as f32 * 40., false);
        assert!(r.warning.is_empty(), "{}", r.warning);
        if [0, 107, 108, 251, 299, 300].contains(&tick) {
            reference.insert(tick, r.pixels()?);
        }
    }
    assert_ne!(reference[&107], reference[&108]);
    assert!(r.feedback_stats().2 > 0);
    for (tick, expected) in [
        (299, 1),
        (107, 8),
        (107, 0),
        (108, 1),
        (251, 1),
        (0, 1),
        (300, 1),
    ] {
        assert_eq!(draw(&mut r, &s, tick)?, reference[&tick]);
        let cost = r.feedback_stats().0;
        println!("seek {tick}: {cost} frames");
        assert_eq!(cost, expected);
    }
    r.drop_checkpoints();
    assert_eq!(r.feedback_stats().1, 0);
    assert_eq!(draw(&mut r, &s, 107)?, reference[&107]);
    assert_eq!(r.feedback_stats().0, 108);
    s["setup"]["objects"][3]["color"] = json!("#0000ff");
    assert_ne!(draw(&mut r, &s, 107)?, reference[&107]);
    assert_eq!(r.feedback_stats().0, 108);
    r.sequential_export();
    draw(&mut r, &s, 108)?;
    assert_eq!(r.feedback_stats(), (1, 0, 0));
    r.reload_plugins();
    assert_eq!(r.feedback_stats(), (0, 0, 0));
    draw(&mut r, &s, 25)?;
    r.clear();
    assert_eq!(r.feedback_stats(), (0, 0, 0));
    Ok(())
}

#[test]
fn plugin_export_roundtrip_feedback_and_defaults() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let installed = tempfile::tempdir()?;
    let catalog = effects::snapshot();
    let mut gpu = Renderer::headless(16, 16)?;
    let mut blur = packaged("cross_blur");
    blur["values"]["amount"] = json!(0.375);
    blur["duration"] = json!(900);
    let mut graph = lab(json!([
        {"id":"first","group":"雾 & 光","op":4,"amount":0.7,"inputs":["source"],"scale":0.5,"left":77.5},
        {"id":"second","group":"雾 & 光","op":1,"amount":0.3,"inputs":["first","@previous"]},
        {"id":"third","width":16,"height":16,"op":4,"amount":0.25,"inputs":["second"]},
        {"id":"last","op":0,"inputs":["third"]}
    ]));
    for (i, q) in [&mut graph, &mut blur].into_iter().enumerate() {
        let fx = catalog.resolve(q)?;
        if q["nodes"].is_null() {
            q["nodes"] = fx.graph.defaults.clone();
        }
        let identity = effects::Identity {
            id: format!("test.export{i}"),
            name: "雾 & 光 <实验> \"A\"".into(),
            version: "2.1.0".into(),
        };
        let dest = fx.export_graph(root, &identity, q, &q["nodes"])?;
        assert!(fx.export_graph(root, &identity, q, &q["nodes"]).is_err());
        let loaded = effects::Plugin::read(&dest)?;
        assert_eq!(loaded.name, identity.name);
        assert_eq!(loaded.graph_family(), fx.graph_family());
        if i == 0 {
            assert_eq!(loaded.graph.defaults[0]["group"], "雾 & 光");
            assert_eq!(loaded.graph.defaults[0]["left"], 77.5);
        } else {
            assert_eq!(loaded.params()["values"]["amount"], 0.375);
            assert_eq!(loaded.duration, Some(900.));
        }
        effects::install_into(&loaded, installed.path())?;
        gpu.set_test_registry(effects::Registry::scan(Some(installed.path())));
        let render = |gpu: &mut Renderer, params: V| -> anyhow::Result<Vec<u8>> {
            let scene = scene(vec![track(params)]);
            gpu.clear();
            gpu.check_plugins(&scene)?;
            gpu.draw_scene(root, &V::Null, &scene, 160., false);
            assert!(gpu.warning.is_empty(), "{}", gpu.warning);
            gpu.pixels()
        };
        let old = render(&mut gpu, q.clone())?;
        let new = render(&mut gpu, loaded.params())?;
        assert_eq!(old, new);
    }
    Ok(())
}

#[test]
fn linked_passes_gpu_and_cross_project() -> anyhow::Result<()> {
    let mut gpu = Renderer::headless(16, 16)?;
    let mut root = vec![];
    let mut flat = vec![];
    let mut input = "@post:z".to_owned();
    for i in 0..12 {
        let id = format!("pass{i}");
        root.push(json!({"id":id,"ref":"outer","inputs":[input]}));
        flat.push(json!({"id":id,"inputs":[input],"op":4,"amount":0.2}));
        input = id;
    }
    root[0]["inputs"][0] = json!("@post:old");
    root[0]["bindings"] = json!({"0":{"id":"old","name":"树","type":"prop"}});
    let doc = json!({"format":"aa-links-1","root":root,"defs":{
 "outer":{"ports":1,"rows":[{"id":"nested","ref":"inner","inputs":["$0"]}]},
 "inner":{"ports":1,"rows":[{"id":"invert","op":4,"amount":0.2,"inputs":["$0"]}]}}});
    let make = |nodes: V| {
        let mut s = scene(vec![track(lab(nodes))]);
        extra(&mut s, "z", vec![graph_track(&["source"], 4, 1.)]);
        s["setup"]["objects"][3]["name"] = json!("树");
        s["id"] = json!("linked");
        s
    };
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("nested.aaproj");
    crate::package::write(
        &path,
        &json!({"meta":{"version":"2.0.0"},"episodes":[{"id":"ep","scenes":[make(doc)]}]}),
        None,
        false,
    )?;
    let p = crate::package::read(&path)?;
    let linked = &p["episodes"][0]["scenes"][0];
    gpu.draw_scene(tmp.path(), &p, linked, 0., false);
    assert!(gpu.warning.is_empty(), "{}", gpu.warning);
    let frame = gpu.pixels()?;
    gpu.clear();
    gpu.draw_scene(tmp.path(), &p, &make(json!(flat)), 0., false);
    assert_eq!(frame, gpu.pixels()?);
    Ok(())
}

#[test]
fn plugin_nested_graph_scratch_stabilizes_and_releases() -> anyhow::Result<()> {
    let mut renderer = Renderer::headless(1280, 720)?;
    let mut s = scene(Vec::new());
    s["setup"]["camera"]["width"] = json!(1280);
    s["setup"]["camera"]["height"] = json!(720);
    let objects = s["setup"]["objects"].as_array_mut().unwrap();
    objects.truncate(1);
    let mut parent = String::new();
    for i in 0..8 {
        let id = format!("nested{i}");
        objects.push(
            json!({"id":id,"parentId":parent,"type":"composite","compositeMode":"entity",
            "initialAnimations":[{"name":"a"}],
            "animations":{"a":{"tracks":[track(packaged("cross_blur"))]}}}),
        );
        parent = id;
    }
    objects.push(json!({"id":"leaf","parentId":parent,"type":"prop","width":1280,"height":720,"color":"#ff0000"}));
    let root = Path::new(".");
    let mut steady = None;
    for tick in 0..8 {
        let frame = evaluate(root, &V::Null, &s, tick as f32 * 40., false);
        renderer.draw(root, &V::Null, &frame);
        assert!(renderer.warning.is_empty(), "{}", renderer.warning);
        let (surfaces, bytes) = renderer.test_scratch_usage();
        assert!(
            surfaces >= 16 && bytes <= 128 * 1024 * 1024,
            "{surfaces} surfaces; {bytes} bytes"
        );
        if let Some(prior) = steady {
            assert_eq!((surfaces, bytes), prior);
        } else {
            steady = Some((surfaces, bytes));
            println!("8 nested groups, {surfaces} scratch surfaces, {bytes} RGBA8 bytes");
        }
    }
    let pixels = renderer.pixels()?;
    let center = (360 * 1280 + 640) * 4;
    assert_eq!(&pixels[center..center + 4], &[255, 0, 0, 255]);
    let empty = evaluate(root, &V::Null, &scene(Vec::new()), 0., false);
    renderer.draw(root, &V::Null, &empty);
    // A still-active unfiltered entity can retain its own small intermediate.
    assert!(renderer.test_scratch_usage().1 < 1024 * 1024);
    Ok(())
}
