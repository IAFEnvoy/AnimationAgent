use super::*;
#[test]
fn still_and_playback_frames() {
    use crate::{render::source, timeline::evaluate};
    let p = json!({"assets":{"props":[{"id":"p","url":"poster","frames":[{"url":"first"},{"url":"last"}],"fps":1}]}});
    let s = json!({"setup":{"objects":[{"id":"obj","type":"prop","refId":"p","initialAnimations":[{"name":"run"}],"animations":{"run":{"tracks":[{"trackType":"frame_sequence","fps":10,"loop":false}]}}}]}});
    for (time, setup, want) in [
        (0., true, "poster"),
        (0., false, "first"),
        (210., false, "last"),
        (3210., false, "last"),
    ] {
        let frame = evaluate(std::path::Path::new("."), &p, &s, time, setup);
        assert_eq!(source(&p, &frame.objects[0], &frame), want);
    }
}

#[test]
fn speech_timing_sidecar_is_used_for_seek() -> anyhow::Result<()> {
    use crate::timeline::evaluate;
    let f = TestFile::new();
    let path = f.0.with_extension("timing.json");
    fs::write(
        &path,
        r#"{"speechSegments":[{"startMs":0,"endMs":900}],"animationSpeechSegments":[{"startMs":0,"endMs":300},{"startMs":500,"endMs":800}]}"#,
    )?;
    let s = json!({"setup":{"objects":[{"id":"root","type":"composite"},{"id":"face","type":"expression","parentId":"root"}]},
        "script":[{"type":"dialogue","instanceId":"root","ttsConfig":{"duration":900,"audioPath":f.0.with_extension("wav").file_name().unwrap().to_str()}}]});
    for (ms, speaking, elapsed) in [(550., true, 50.), (350., false, 0.), (100., true, 100.)] {
        let frame = evaluate(path.parent().unwrap(), &V::Null, &s, ms, false);
        let face = frame.objects.iter().find(|o| o["id"] == "face").unwrap();
        assert_eq!(face["_speaking"], speaking);
        assert_eq!(face["_frameTime"], elapsed);
    }
    fs::remove_file(path)?;
    Ok(())
}
#[test]
fn upstream_presets_and_curves() {
    use crate::{motion::system_presets, timeline::*};
    let presets = system_presets();
    assert_eq!(presets.len(), 8);
    assert_eq!(
        presets
            .iter()
            .map(|v| arr(v, "targetTracks").len())
            .sum::<usize>(),
        40
    );
    let elbow = &presets[2]["targetTracks"][2]["tracks"][0]["keyframes"];
    assert!((n(&elbow[0], "rotation", 0.) - 30f32.to_radians()).abs() < 0.00001);
    assert_eq!(presets[3]["targetTracks"][0]["tracks"][0]["duration"], 600);
    for (effect, sx, sy) in [
        ("breathe", 1.05, 1.05),
        ("squash", 1.2, 0.8),
        ("jelly", 1.3, 1.3),
    ] {
        let s = json!({"setup":{"objects":[{"id":"obj","animations":{"fx":{"loop":true,"tracks":[{"trackType":"effect","effectParams":{"type":effect}}]}},"initialAnimations":[{"name":"fx"}]}]}});
        let time = match effect {
            "breathe" => 500.,
            "squash" => 125.,
            _ => 0.,
        };
        let f = evaluate(std::path::Path::new("."), &V::Null, &s, time, false);
        assert!((n(&f.objects[0], "scaleX", 0.) - sx).abs() < 0.00001);
        assert!((n(&f.objects[0], "scaleY", 0.) - sy).abs() < 0.00001);
    }
}

#[test]
fn onion_frames_are_preview_only() -> anyhow::Result<()> {
    use crate::{document::Document, timeline::evaluate, workbench::PathEditor};
    let f = TestFile::new();
    let mut d = Document::open(&f.0)?;
    d.scene_mut()["setup"]["objects"] = json!([{"id":"actor","type":"composite","animations":{"move":{"tracks":[{"trackType":"transform","keyframes":[{"time":0,"x":0},{"time":0.5,"x":50},{"time":1,"x":100}]}]}}},{"id":"child","parentId":"actor","type":"prop","x":5}]);
    d.object = "actor".into();
    let snapshot = d.p.clone();
    let mut editor = PathEditor::new("actor", "move", 0);
    editor.selected = 1;
    let mut frame = evaluate(d.root(), &d.p, d.scene(), 0., true);
    editor.preview(&d, &mut frame);
    assert_eq!(frame.objects.len(), 4);
    assert_eq!(frame.objects[2]["x"], 5.);
    assert_eq!(frame.objects[3]["x"], 105.);
    assert_eq!(snapshot, d.p);
    Ok(())
}

#[test]
fn split_frame_boundaries_and_flip_midpoint() {
    let t = json!({"trackType":"transform","keyframes":[{"time":0,"x":2,"out":{"x":4}},{"time":0.5,"flipX":true,"out":{"x":60}},{"time":1,"x":8,"out":{"x":999}}]});
    for (time, x, flip) in [
        (0., 4., false),
        (0.25, 2., true),
        (0.5, 60., true),
        (1., 8., false),
    ] {
        let mut o = json!({});
        crate::timeline::sample_track(&mut o, &t, time);
        assert_eq!(o["x"], x);
        assert_eq!(o["flipX"] == true, flip);
    }
}

#[test]
fn insert_and_copy_keyframe_without_overwrite() {
    use crate::motion::insert_pose;
    let mut t = json!({"trackType":"transform","keyframes":[{"time":0,"x":2,"out":{"x":10}},{"time":1,"x":60}]});
    assert_eq!(insert_pose(&mut t, 0.5, None), Some(1));
    assert_eq!(t["keyframes"][1]["x"], 35.);
    let copy = t["keyframes"][0].clone();
    assert_eq!(insert_pose(&mut t, 0.5, Some(copy.clone())), None);
    assert_eq!(insert_pose(&mut t, 0.75, Some(copy)), Some(2));
    assert_eq!(t["keyframes"][2]["out"]["x"], 10);
}

#[test]
fn path_key_edits_undo_and_roundtrip() -> anyhow::Result<()> {
    use crate::{document::Document, workbench::PathEditor};
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("path.aaproj");
    fs::write(
        &path,
        include_bytes!("../../../../examples/effects-path.aaproj"),
    )?;
    let mut d = Document::open(&path)?;
    d.object = "headline".into();
    let i = d.selected().unwrap();
    let mut editor = PathEditor::new("headline", "headline", 0);
    editor.selected = 1;
    let snapshot = d.p.clone();
    editor.edit_selected(&mut d, 1., -2., false);
    d.save()?;
    let keys =
        |d: &Document| d.objs()[i]["animations"]["headline"]["tracks"][0]["keyframes"].clone();
    assert_eq!(keys(&Document::open(&path)?)[1]["x"], 37.);
    editor.edit_selected(&mut d, 0., 0., true);
    d.save()?;
    assert_eq!(keys(&d).as_array().unwrap().len(), 4);
    d.history(false)?;
    d.history(false)?;
    assert_eq!(d.p, snapshot);
    Ok(())
}
