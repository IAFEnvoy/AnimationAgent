use super::*;
fn same_affine(a: crate::render::Aff, b: crate::render::Aff) {
    for (x, y) in [(0., 0.), (120., 20.), (-10., 70.)] {
        let p = a.xy(x, y);
        let q = b.xy(x, y);
        assert!(
            (p[0] - q[0]).abs() < 0.001 && (p[1] - q[1]).abs() < 0.001,
            "{p:?} != {q:?}"
        );
    }
}
#[test]
fn reparent_preserves_world_coordinates() {
    use crate::{render::Aff, timeline::evaluate};
    let s = json!({"setup":{"objects":[{"id":"group","type":"composite","x":200,"y":80,"flipX":true,"rotation":0.5},{"id":"child","x":13,"y":41,"transformOriginX":2}]},
        "script":[{"type":"action","duration":600,"actions":[{"type":"set_scene_structure","target":"_scene_","params":{"operations":[{"kind":"reparent","objectIds":["child"],"parentId":"group"}]}}]}]});
    let frame = evaluate(std::path::Path::new("."), &V::Null, &s, 50., false);
    let child = frame.objects.iter().find(|v| v["id"] == "child").unwrap();
    assert_eq!(child["parentId"], "group");
    let combined = Aff::local(&s["setup"]["objects"][0]).mul(Aff::local(child));
    let [x, y] = combined.xy(4., 5.);
    assert!((x - 17.).abs() < 0.001 && (y - 46.).abs() < 0.001);
}

#[test]
fn nested_structure_history_replays_temporary_groups_before_restoring() {
    use crate::timeline::{evaluate, world_transform};
    use std::path::Path;

    let scene = json!({"setup":{"objects":[
        {"id":"origin","type":"composite","x":-28,"rotation":0.63,"scaleX":2,"scaleY":0.4,"flipX":true},
        {"id":"piece","type":"prop","parentId":"origin","x":19,"y":32,"rotation":0.2,"transformOriginX":5},
        {"id":"other","type":"prop","parentId":"origin","x":-8,"y":7},
        {"id":"destination","type":"composite","rotation":-0.5,"scaleX":1.6}
    ]},"script":[
        {"type":"action","duration":500,"actions":[
            {"type":"set_scene_structure","params":{"operations":[
                {"kind":"group","groupId":"temporary","memberIds":["piece","other"]},
                {"kind":"group","groupId":"persistent","parentId":"temporary","memberIds":["piece"],"autoRestoreOnBlockEnd":false}
            ]}}
        ]},
        {"type":"action","duration":500,"actions":[
            {"type":"set_scene_structure","params":{"operations":[
                {"kind":"reparent","objectIds":["persistent"],"parentId":"destination"},
                {"kind":"reparent","objectIds":["destination"],"parentId":"persistent"},
                {"kind":"ungroup","groupId":"persistent"},
                {"kind":"reparent","objectIds":["other"],"parentId":"temporary"}
            ]}}
        ]}
    ]});
    let setup = scene["setup"]["objects"].as_array().unwrap();
    for (time, piece_parent, other_parent, persistent_spawned) in [
        (499., "persistent", "temporary", true),
        (500., "destination", "origin", false),
        (1200., "destination", "origin", false),
        (100., "persistent", "temporary", true),
    ] {
        let frame = evaluate(Path::new("."), &V::Null, &scene, time, false);
        let index = |id| frame.objects.iter().position(|o| o["id"] == id).unwrap();
        assert_eq!(frame.objects[index("piece")]["parentId"], piece_parent);
        assert_eq!(frame.objects[index("other")]["parentId"], other_parent);
        assert_eq!(
            frame.objects[index("persistent")]["spawned"],
            persistent_spawned
        );
        assert_eq!(frame.objects[index("temporary")]["spawned"], time < 500.);
        assert!(frame.objects[index("destination")]["parentId"].is_null());
        for (original, id) in [(1, "piece"), (2, "other")] {
            same_affine(
                world_transform(setup, original),
                world_transform(&frame.objects, index(id)),
            );
        }
    }
}

#[test]
fn ungroup_preserves_shear_flip_and_pivot() -> anyhow::Result<()> {
    use crate::{document::Document, render::Aff};
    let f = TestFile::new();
    let mut d = Document::open(&f.0)?;
    d.scene_mut()["setup"] = json!({"camera":{},"renderChain":["g"],"objects":[
        {"id":"g","type":"composite","x":32,"y":9,"rotation":0.7,"scaleX":2,"scaleY":0.4,"transformOriginX":18,"flipX":true,"childIds":["c"]},
        {"id":"c","type":"prop","parentId":"g","x":-8,"y":14,"rotation":1.3,"scaleX":1.4,"transformOriginX":-7,"transformOriginY":16}]});
    let expected = Aff::local(&d.objs()[0]).mul(Aff::local(&d.objs()[1]));
    d.ungroup(0)?;
    assert!(d.objs()[0]["aaShearX"].is_number());
    Aff::move_pivot(&mut d.scene_mut()["setup"]["objects"][0], 44., -21.);
    same_affine(expected, Aff::local(&d.objs()[0]));
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("transform.aaproj");
    d.save_copy(&path)?;
    same_affine(expected, Aff::local(&d.objs()[0]));
    same_affine(expected, Aff::local(&Document::open(&path)?.objs()[0]));
    Ok(())
}
#[test]
fn split_pivot_preserves_both_sides() {
    use crate::{motion::move_track_pivot, render::Aff, timeline::evaluate};
    let mut s = json!({"setup":{"objects":[{"id":"o","flipX":true,"rotation":0.4,"scaleX":2,"scaleY":0.8,"transformOriginX":11,
        "animations":{"walk":{"tracks":[{"trackType":"transform","keyframes":[{"time":0,"x":4},{"time":0.5,"rotation":1,"flipX":true,"out":{"scaleY":3,"rotation":0.5}},{"time":1,"x":9}]}]}},"initialAnimations":[{"name":"walk"}]}]}});
    let pose = |s: &V, t| {
        Aff::local(&evaluate(std::path::Path::new("."), &V::Null, s, t, false).objects[0])
    };
    let times = [0., 499.999, 500., 1000.];
    let before = times.map(|t| pose(&s, t));
    let obj = &mut s["setup"]["objects"][0];
    let base = obj.clone();
    move_track_pivot(&mut obj["animations"]["walk"]["tracks"][0], &base, 32., 11.);
    for (t, expected) in times.into_iter().zip(before) {
        same_affine(expected, pose(&s, t));
    }
}
#[test]
fn nested_group_duplicate_ungroup_and_align() -> anyhow::Result<()> {
    use crate::{document::Document, timeline::world_transform, workbench::arrange};
    let f = TestFile::new();
    let mut d = Document::open(&f.0)?;
    d.scene_mut()["setup"] = json!({"camera":{},"renderChain":["root"],"objects":[
        {"id":"root","type":"composite","rotation":0.5,"scaleX":1.8,"scaleY":0.4,"flipX":true,"childIds":["b","a"],"renderChain":["b","a"]},
        {"id":"a","type":"prop","parentId":"root","x":43,"y":22},
        {"id":"b","type":"prop","parentId":"root","x":-25,"y":-7}]});
    let before = world_transform(d.objs(), 1);
    d.group(&["a".into(), "b".into()])?;
    same_affine(before, world_transform(d.objs(), 1));
    assert_eq!(d.objs()[3]["renderChain"], json!(["b", "a"]));
    d.ungroup(3)?;
    same_affine(before, world_transform(d.objs(), 1));
    assert_eq!(d.objs()[0]["renderChain"], json!(["b", "a"]));
    d.duplicate(1);
    assert_eq!(d.objs()[3]["parentId"], "root");
    assert_eq!(d.scene()["setup"]["renderChain"], json!(["root"]));
    arrange(&mut d, &["a".into(), "b".into()].into(), 0, 1)?;
    assert!((world_transform(d.objs(), 1).2 - world_transform(d.objs(), 2).2).abs() < 0.001);
    Ok(())
}
#[test]
fn manual_reparent_refuses_cycles_and_singular_parents() -> anyhow::Result<()> {
    use crate::{document::Document, timeline::world_transform};
    let tmp = TestFile::new();
    let mut d = Document::open(&tmp.0)?;
    d.scene_mut()["setup"] = json!({"renderChain":["g","o","bad"],"objects":[
        {"id":"g","type":"composite","flipX":true,"rotation":0.8,"scaleX":2,"scaleY":0.4,"transformOriginX":9,"childIds":[],"renderChain":[]},
        {"id":"o","type":"composite","rotation":-0.9,"x":31,"y":21},
        {"id":"bad","type":"composite","scaleY":0}]});
    let original = world_transform(d.objs(), 1);
    d.reparent(1, "g")?;
    same_affine(original, world_transform(d.objs(), 1));
    assert_eq!(d.objs()[0]["childIds"], json!(["o"]));
    let snapshot = d.p.clone();
    assert!(d.reparent(0, "o").is_err());
    assert!(d.reparent(1, "bad").is_err());
    assert_eq!(d.p, snapshot);
    d.reparent(1, "")?;
    same_affine(original, world_transform(d.objs(), 1));
    assert_eq!(d.objs()[0]["renderChain"], json!([]));
    Ok(())
}
