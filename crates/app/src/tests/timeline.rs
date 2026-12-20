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

#[test]
fn mouth_seek_actor_isolation_and_override() {
    use crate::{render::source, timeline::evaluate};
    let p = json!({"actors":[{"id":"a","models":[{"id":"m","aaMouths":{"mouth":{"mode":"smart","rest":1,"open":2,"wide":3,"round":4,"closed":5}}}]}],"expressions":{"face":{"defaultFrame":{"url":"default"},"speakingFrames":[{"url":"rest"},{"url":"open"},{"url":"wide"},{"url":"round"},{"url":"closed"}]}}});
    let mut s = json!({"setup":{"objects":[{"id":"actor","type":"composite","extraInfo":{"kind":"actor_cast","modelId":"m","actorId":"a"}},{"id":"face","type":"expression","refId":"face","aaTemplateLayer":"mouth","parentId":"actor"},{"id":"other","type":"prop","aaMouth":{"mode":"layer","pose":"open"}}]},"script":[{"type":"dialogue","instanceId":"actor","ttsConfig":{"duration":400,"aaLipKeys":[[0,"rest"],[40,"open"],[120,"wide"],[160,"round"],[200,"closed"]]}},{"type":"dialogue","instanceId":"other","ttsConfig":{"duration":100}}]});
    let check = |s: &V, ms: f32, setup: bool, want: &str| {
        let f = evaluate(std::path::Path::new("."), &p, s, ms, setup);
        let face = f.objects.iter().find(|o| o["id"] == "face").unwrap();
        assert_eq!(source(&p, face, &f), want, "{ms}");
        if !setup {
            assert_eq!(
                f.objects.iter().find(|o| o["id"] == "other").unwrap()["visible"],
                (400.0..500.0).contains(&ms)
            );
        }
    };
    for (ms, want) in [
        (40., "open"),
        (200., "closed"),
        (160., "round"),
        (120., "wide"),
        (39., "rest"),
        (400., "rest"),
        (550., "rest"),
    ] {
        check(&s, ms, false, want);
    }
    check(&s, 40., true, "default");
    s["setup"]["objects"][1]["aaMouth"] = json!({"mode":"simple","open":2,"rest":1});
    check(&s, 160., false, "open");
    check(&s, 200., false, "rest");
}

#[test]
fn imported_audio_generates_reproducible_mouth_track() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    fs::write(
        dir.path().join("clip.wav"),
        include_bytes!("../../../../examples/chimes.wav"),
    )?;
    let (duration, keys) = crate::media::record_timing(dir.path(), "clip.wav")?;
    assert!(duration > 0);
    assert_eq!(keys[0][0], 0);
    assert_eq!(
        keys,
        crate::media::reanalyze_lips(dir.path(), "clip.wav", 0.08, 2)?
    );
    assert!(
        keys.as_array()
            .unwrap()
            .windows(2)
            .all(|w| w[0][0].as_u64() < w[1][0].as_u64() && w[0][1] != w[1][1])
    );
    assert_eq!(
        aa_animate_core::lip_keys(vec![0.; 32000], 16000, 0.08, 2)?,
        vec![(0, "rest")]
    );
    Ok(())
}

#[test]
fn mouth_pins_only_the_nested_symbol_clock() {
    use crate::timeline::evaluate;
    let scene = json!({"setup":{"objects":[
        {"id":"actor","type":"composite","aaSymbol":"body"},
        {"id":"mouth","type":"composite","aaSymbol":"mouth","parentId":"actor","aaMouth":{"mode":"simple","rest":1,"open":2}},
        {"id":"image","type":"prop","parentId":"mouth","initialAnimations":[{"name":"xfl"}],"animations":{"xfl":{"duration":80,"aaClock":[{"frame":40,"count":12},{"frame":40,"count":2,"mode":"single frame"}],"tracks":[{"trackType":"visibility","duration":80,"keyframes":[{"time":0,"alpha":0,"aaHold":true},{"time":0.5,"alpha":1}]}]}}}
    ]},"script":[{"type":"dialogue","instanceId":"actor","ttsConfig":{"duration":200,"aaLipKeys":[[0,"rest"],[80,"open"]]}}]});
    for (ms, alpha) in [(100., 1.), (50., 0.), (205., 0.), (80., 1.)] {
        let f = evaluate(std::path::Path::new("."), &V::Null, &scene, ms, false);
        let image = f.objects.iter().find(|o| o["id"] == "image").unwrap();
        assert_eq!(image["alpha"].as_f64(), Some(alpha));
        assert!(image["animations"]["xfl"]["aaClock"][0]["mode"].is_null());
    }
}

#[test]
fn voice_motion_is_additive_and_scoped_to_active_speaker() {
    let mut s = json!({"setup":{"objects":[{"id":"a","x":10,"scaleY":2,"extraInfo":{"modelId":"m"}},{"id":"b","x":20}]},"script":[{"type":"dialogue","instanceId":"a","ttsConfig":{"audioPath":"test.wav","duration":200,"aaPerformance":{"modelId":"m","target":"a","audioPath":"test.wav","keys":[[0,0,0,1,1,0,1],[100,6,0,1,1.5,90,1],[200,0,0,1,1,0,1]]}}}]});
    let frame = |s: &V, t, setup| {
        crate::timeline::evaluate(std::path::Path::new("."), &json!({}), s, t, setup).objects
    };
    let objects = frame(&s, 50., false);
    assert_eq!(objects[0]["x"], 13.);
    assert_eq!(objects[0]["scaleY"], 2.5);
    assert!((objects[0]["rotation"].as_f64().unwrap() - std::f64::consts::FRAC_PI_4).abs() < 1e-5);
    assert_eq!(objects[1]["x"], 20);
    assert_eq!(frame(&s, 50., true)[0]["x"], 10);
    assert_eq!(frame(&s, 200., false)[0]["x"], 10);
    s["script"][0]["ttsConfig"]["audioPath"] = json!("new.wav");
    assert_eq!(frame(&s, 50., false)[0]["x"], 10);
}
