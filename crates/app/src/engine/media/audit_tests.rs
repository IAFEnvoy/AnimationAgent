use super::*;
use std::{sync::mpsc, time::Duration};

pub(super) fn test_wav(root: &Path) -> Result<()> {
    let samples = 800u32;
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + samples * 2).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    for n in [16u32, 65537, 8000, 16000, 1048578] {
        wav.extend(n.to_le_bytes());
    }
    wav.extend(b"data");
    wav.extend((samples * 2).to_le_bytes());
    for _ in 0..samples {
        wav.extend(8192i16.to_le_bytes());
    }
    fs::write(root.join("test.wav"), wav)?;
    Ok(())
}

#[test]
fn same_slot_audio_matches_explicit_and_legacy_action_order() -> Result<()> {
    let dir = tempfile::tempdir()?;
    test_wav(dir.path())?;
    let p = json!({"assets":{"sounds":[{"id":"snd","url":"test.wav"}]}});
    let play = json!({"type":"set_audio","target":"sound","params":{"action":"play"}});
    let stop = json!({"type":"set_audio","target":"sound","params":{"action":"stop"}});
    let mut b = json!({"type":"action","duration":100,"actions":[play,stop]});
    let mix = |block: &V| {
        Mix::episode(
            dir.path(),
            &p,
            &json!({"scenes":[{
                "setup":{"objects":[{"type":"audio","refId":"snd","id":"sound"}]},
                "script":[block]
            }]}),
        )
    };
    assert_eq!(mix(&b)?.sample(0.05), [0., 0.]);
    b["actions"][0]["order"] = json!(10);
    b["actions"][1]["order"] = json!(0);
    assert_eq!(mix(&b)?.sample(0.05), [0.25, 0.25]);
    Ok(())
}

#[test]
fn character_timestamps_take_priority_over_slot_number() {
    let b = json!({"type":"dialogue","text":"甲 乙","ttsConfig":{"duration":100,"aaCharacters":[{"startMs":40},{"startMs":10}]},"actions":[
        {"type":"set_audio","slotIndex":0,"aaCharacter":0,"params":{"action":"stop"}},
        {"type":"set_audio","slotIndex":1,"aaCharacter":1,"params":{"action":"play"}}
    ]});
    let events = audio_events(&b);
    assert_eq!(events[0].0, 10.);
    assert_eq!(events[0].1["params"]["action"], "play");
    assert_eq!(events[1].0, 40.);
}

#[test]
fn preview_reports_missing_and_broken_voice_and_keeps_good_clips() -> Result<()> {
    let dir = tempfile::tempdir()?;
    test_wav(dir.path())?;
    let episode = json!({"scenes":[{"script":[
        {"type":"dialogue","text":"有声音","ttsConfig":{"audioPath":"test.wav","duration":100}},
        {"type":"narration","text":"未配音"},
        {"type":"dialogue","text":"   "},
        {"type":"action","duration":100}
    ]},{"script":[{"type":"dialogue","text":"配音丢失","ttsConfig":{"audioPath":"missing.wav"}}]}]});
    let mut updates = vec![];
    let prepared = Mix::prepare_preview(dir.path(), &V::Null, &episode, |p| {
        updates.push((p.scene, p.done, p.total));
        Ok(())
    })?;
    assert_eq!(prepared.mix.sample(0.05), [0.25, 0.25]);
    assert_eq!(prepared.mix.sample(0.11), [0., 0.]);
    assert_eq!(prepared.issues.len(), 2);
    assert_eq!((prepared.issues[0].scene, prepared.issues[0].block), (0, 1));
    assert_eq!((prepared.issues[1].scene, prepared.issues[1].block), (1, 0));
    assert_eq!(updates.first(), Some(&(Some(0), 0, 7)));
    assert_eq!(updates.last(), Some(&(None, 7, 7)));
    assert!(updates.windows(2).all(|pair| pair[0].1 <= pair[1].1));
    assert!(Mix::episode(dir.path(), &V::Null, &episode).is_err());
    let error = Mix::prepare_preview(dir.path(), &V::Null, &episode, |_| {
        Err(ExportCancelled.into())
    })
    .err()
    .expect("preparation should stop on cancellation");
    assert!(error.is::<ExportCancelled>());
    Ok(())
}

#[test]
fn staged_publish_never_overwrites_and_cancel_leaves_no_new_target() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let staging = tempfile::tempdir_in(dir.path())?;
    let scratch = staging.path().to_owned();
    let video = scratch.join("attempt.mp4");
    let existing = dir.path().join("existing.mp4");
    let new = dir.path().join("new.mp4");
    fs::write(&existing, b"keep")?;
    fs::write(&video, b"other")?;
    let control = ExportControl::new(Default::default());
    assert!(control.publish(&video, &existing).is_err());
    assert_eq!(fs::read(&existing)?, b"keep");
    fs::write(&video, b"partial")?;
    control.cancel();
    assert!(
        control
            .publish(&video, &new)
            .unwrap_err()
            .is::<ExportCancelled>()
    );
    assert!(!new.exists());
    drop(staging);
    assert!(!scratch.exists());
    Ok(())
}

#[test]
fn cancellation_after_publication_keeps_the_completed_output() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let staged = dir.path().join("staged.mp4");
    let dest = dir.path().join("result.mp4");
    fs::write(&staged, b"complete")?;
    let percent = Arc::new(AtomicU32::new(0));
    let control = ExportControl::new(percent.clone());
    assert_eq!(control.publish(&staged, &dest)?, 8);
    control.cancel();
    assert_eq!(percent.load(Ordering::Relaxed), 100);
    assert_eq!(fs::read(&dest)?, b"complete");
    assert!(!staged.exists());
    Ok(())
}

#[test]
fn export_progress_counts_frames_and_resets_eta_for_fallback() {
    let percent = Arc::new(AtomicU32::new(0));
    let control = ExportControl::new(percent.clone());
    control.begin();
    control.totals(3, 20);
    control.encode(Encoder::Qsv, false);
    control.stage(ExportStage::Frames);
    control.frame(1, 10);
    let p = control.snapshot();
    assert_eq!((p.scene, p.scenes, p.done, p.frames), (Some(1), 3, 10, 20));
    assert!(p.eta.is_some());
    assert_eq!(percent.load(Ordering::Relaxed), 50);
    control.stage(ExportStage::Finalize);
    assert!(control.snapshot().eta.is_none());
    control.encode(Encoder::Cpu, true);
    let p = control.snapshot();
    assert!(p.fallback && p.eta.is_none());
    assert_eq!(p.codec, Some(Encoder::Cpu));
    assert_eq!(p.done, 0);
    assert_eq!(percent.load(Ordering::Relaxed), 0);
}

#[test]
#[ignore = "subprocess fixture for cancellation test"]
fn encoder_never_reads_stdin_fixture() {
    let Some(path) = std::env::var_os("AA_TEST_STALLED_ENCODER_READY") else {
        return;
    };
    fs::write(path, b"ready").unwrap();
    std::thread::sleep(Duration::from_secs(10));
}

#[test]
fn cancellation_unblocks_frame_write_and_reaps_encoder() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let marker = dir.path().join("ready");
    let control = Arc::new(ExportControl::new(Default::default()));
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.args(["--ignored", "encoder_never_reads_stdin_fixture"])
        .env("AA_TEST_STALLED_ENCODER_READY", &marker)
        .stdout(Stdio::null());
    let mut child = EncoderProcess::spawn(&mut cmd, control.clone())?;
    let start = std::time::Instant::now();
    while !marker.exists() {
        ensure!(
            start.elapsed() < Duration::from_secs(5),
            "encoder fixture did not start"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut input = child.input.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let writer = std::thread::spawn(move || {
        let result = input.write_all(&vec![0; 4 * 1024 * 1024]);
        let _ = tx.send(result);
    });
    let blocked = matches!(
        rx.recv_timeout(Duration::from_millis(80)),
        Err(mpsc::RecvTimeoutError::Timeout)
    );
    control.cancel();
    assert!(
        blocked,
        "fixture consumed the input or stopped before cancellation"
    );
    assert!(rx.recv_timeout(Duration::from_secs(3))?.is_err());
    assert!(!child.finish()?.success());
    writer.join().unwrap();
    Ok(())
}

#[test]
fn insert_gain_only_affects_bgm_and_legacy_videos_are_silent() -> Result<()> {
    let dir = tempfile::tempdir()?;
    test_wav(dir.path())?;
    let p = json!({"assets":{"sounds":[{"id":"snd","url":"test.wav"}],
        "props":[{"id":"v","type":"video","url":"missing.mp4","durationMs":100}]}});
    let ep = json!({"scenes":[
        {"id":"before","script":[{"type":"action","duration":100}]},
        {"id":"silent","aaVideoInsert":true,"script":[],"setup":{"objects":[
            {"type":"prop","refId":"v"},
            {"type":"prop","refId":"v","videoClip":{"sourceOutMs":100}}]}},
        {"id":"duck","aaVideoInsert":true,"aaBgmGain":0.5,"script":[
            {"type":"action","duration":100,"ttsConfig":{"audioPath":"test.wav"}}]},
        {"id":"after","script":[{"type":"action","duration":100}]}
    ],"bgmTracks":[{"assetId":"snd","loop":true,"start":{"sceneId":"before"},"end":{"sceneId":"after"}}]});
    let mix = Mix::episode(dir.path(), &p, &ep)?;
    assert_eq!(mix.sample(0.05), [0.25; 2]);
    assert_eq!(mix.sample(0.1), [0.; 2]);
    assert_eq!(mix.sample(0.25), [0.375; 2]);
    assert_eq!(mix.sample(0.3), [0.25; 2]);
    Ok(())
}

#[test]
fn video_audio_preview_export_trim_speed_fades_and_loop() -> Result<()> {
    let dir = tempfile::tempdir()?;
    fs::write(
        dir.path().join("ramp.mov"),
        include_bytes!("../../audio/fixtures/ramp.mov"),
    )?;
    let p =
        json!({"assets":{"props":[{"type":"video","id":"v","url":"ramp.mov","durationMs":1000}]}});
    let mut ep = json!({"scenes":[{"script":[{"type":"action","duration":100}]},
        {"aaVideoInsert":true,"script":[],"setup":{"objects":[{"type":"prop","refId":"v","videoClip":{
            "audioEnabled":true,"sourceInMs":200,"sourceOutMs":600,"startMs":100,"playbackRate":2,
            "volume":1.5,"fadeInMs":50,"fadeOutMs":50,"endMode":"hold"}}]}}]});
    let preview = Mix::prepare_preview(dir.path(), &p, &ep, |_| Ok(()))?.mix;
    let export = Mix::episode(dir.path(), &p, &ep)?;
    for (t, expected) in [
        (0.19, 0.),
        (0.225, 0.1875),
        (0.3, 0.6),
        (0.375, 0.4125),
        (0.4, 0.),
    ] {
        assert_eq!(preview.sample(t), export.sample(t));
        assert!((export.sample(t)[0] - expected).abs() < 0.002);
    }
    ep["scenes"][1]["script"] = json!([{"type":"action","duration":600}]);
    assert_eq!(Mix::episode(dir.path(), &p, &ep)?.sample(0.5), [0.; 2]);
    ep["scenes"][1]["setup"]["objects"][0]["videoClip"]["endMode"] = json!("loop");
    let mix = Mix::episode(dir.path(), &p, &ep)?;
    assert!((mix.sample(0.5)[0] - 0.6).abs() < 0.002);
    assert_eq!(mix.sample(0.7), [0.; 2]);
    ep["scenes"][1]["setup"]["objects"][0]["videoClip"]["reverse"] = json!(true);
    let preview = Mix::prepare_preview(dir.path(), &p, &ep, |_| Ok(()))?.mix;
    let export = Mix::episode(dir.path(), &p, &ep)?;
    for (t, expected) in [(0.25, 0.75), (0.35, 0.45), (0.45, 0.75)] {
        assert_eq!(preview.sample(t), export.sample(t));
        assert!((export.sample(t)[0] - expected).abs() < 0.002);
    }
    ep["scenes"][1]["setup"]["objects"][0]["videoClip"]["audioEnabled"] = json!(false);
    assert_eq!(Mix::episode(dir.path(), &p, &ep)?.sample(0.25), [0.; 2]);
    Ok(())
}

#[test]
fn video_insert_aac_and_missing_track_through_audio_abi() -> Result<()> {
    let dir = tempfile::tempdir()?;
    fs::write(
        dir.path().join("tone.mp4"),
        include_bytes!("../../audio/fixtures/tone.mp4"),
    )?;
    fs::write(
        dir.path().join("silent.mp4"),
        include_bytes!("../../audio/fixtures/silent.mp4"),
    )?;
    let ep = json!({"scenes":[{"script":[],"aaVideoInsert":true,"setup":{"objects":[
        {"type":"prop","refId":"v","videoClip":{"sourceInMs":100,"sourceOutMs":300,"audioEnabled":true,"playbackRate":0.25}}
    ]}}]});
    let project = |url: &str| json!({"assets":{"props":[{"type":"video","id":"v","url":url,"durationMs":1000}]}});
    let mix = Mix::episode(dir.path(), &project("tone.mp4"), &ep)?;
    assert!((0..100).any(|i| mix.sample(0.7 + i as f64 / 48000.)[0].abs() > 0.02));
    assert_eq!(mix.sample(0.8), [0.; 2]);
    let silent = Mix::episode(dir.path(), &project("silent.mp4"), &ep)?;
    assert!(silent.0.is_empty());
    Ok(())
}

#[test]
fn ordinary_fades_follow_source_end_and_stop_action() -> Result<()> {
    let dir = tempfile::tempdir()?;
    test_wav(dir.path())?;
    let p = json!({"assets":{"sounds":[{"id":"snd","url":"test.wav"}]}});
    let mut ep = json!({"scenes":[{"setup":{"objects":[{"type":"audio","refId":"snd","id":"sound",
        "playbackState":"play","fadeIn":40,"fadeOut":40}]},"script":[{"type":"action","duration":500}]}]});
    let mix = Mix::episode(dir.path(), &p, &ep)?;
    for t in [0.02, 0.08] {
        assert!((mix.sample(t)[0] - 0.125).abs() < 0.001);
    }
    ep["scenes"][0]["setup"]["objects"][0]["loop"] = json!(true);
    ep["scenes"][0]["script"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type":"action","duration":100,"actions":[
        {"type":"set_audio","target":"sound","params":{"action":"stop","fadeOut":100}}]}));
    let mix = Mix::episode(dir.path(), &p, &ep)?;
    assert!((mix.sample(0.45)[0] - 0.125).abs() < 0.001);
    assert_eq!(mix.sample(0.51), [0.; 2]);
    Ok(())
}

#[test]
fn preserve_pitch_slow_motion_keeps_audio_past_source_duration() -> Result<()> {
    if encoder::executable().is_err() {
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    fs::write(
        dir.path().join("tone.mp4"),
        include_bytes!("../../audio/fixtures/tone.mp4"),
    )?;
    let p =
        json!({"assets":{"props":[{"type":"video","id":"v","url":"tone.mp4","durationMs":1000}]}});
    let ep = json!({"scenes":[{"script":[],"aaVideoInsert":true,"setup":{"objects":[
        {"type":"prop","refId":"v","aaPreservePitch":true,"videoClip":{
            "sourceInMs":100,"sourceOutMs":500,"audioEnabled":true,"playbackRate":0.25}}
    ]}}]});
    let mix = Mix::episode(dir.path(), &p, &ep)?;
    assert_eq!(mix.0[0].rate, 48000.);
    assert!((0..1000).any(|i| mix.sample(1.3 + i as f64 / 48000.)[0].abs() > 0.01));
    assert_eq!(mix.sample(1.6), [0.; 2]);
    Ok(())
}

#[test]
#[ignore = "needs offline FFmpeg and GPU"]
fn export_only_second_scene_window_with_sound() -> Result<()> {
    let dir = tempfile::tempdir()?;
    fs::write(
        dir.path().join("tone.mp4"),
        include_bytes!("../../audio/fixtures/tone.mp4"),
    )?;
    let p = json!({"meta":{"resolution":{"w":160,"h":90},"fps":25},
        "assets":{"props":[{"id":"v","url":"tone.mp4","type":"video","durationMs":1000}]},
        "episodes":[{"scenes":[{"id":"a","script":[{"type":"action","duration":1000}],"setup":{"objects":[]}},
        {"id":"b","script":[],"setup":{"objects":[{"id":"ad","refId":"v","type":"prop","width":160,"height":90,"videoClip":{"audioEnabled":true,"sourceOutMs":800}}]}}]}]});
    let out = dir.path().join("range.mp4");
    export_controlled(
        dir.path(),
        &p,
        &p["episodes"][0],
        &out,
        Arc::new(ExportControl::new(Default::default())),
        Settings {
            choice: Encoder::Cpu,
            ..Default::default()
        },
        Some((1100., 1500.)),
    )?;
    let info = video::probe(&out)?;
    assert!(
        (info.duration_ms - 400.).abs() < 40.,
        "{}",
        info.duration_ms
    );
    let mut peak = 0f32;
    video::audio_window(&video_audio_executable()?, &out, 0., None, |samples, _| {
        peak = samples.iter().fold(peak, |m, s| m.max(s.abs()));
        Ok(())
    })?;
    assert!(peak > 0.02, "wrong audio origin: {peak}");
    Ok(())
}

#[test]
fn independent_duck_tracks_seek_and_match_export() -> Result<()> {
    let dir = tempfile::tempdir()?;
    test_wav(dir.path())?;
    let p = json!({"assets":{"sounds":[{"id":"snd","url":"test.wav"},{"id":"empty","url":""}]}});
    let mut ep = json!({"aaAutoDuck":true,"aaDuckGain":0.4,"scenes":[{"id":"s","script":[
        {"type":"action","duration":200},
        {"type":"dialogue","text":"甲","ttsConfig":{"duration":100,"audioPath":"test.wav"}},
        {"type":"action","duration":500}
    ]}],"bgmTracks":[
        {"assetId":"empty","aaAutoDuck":false},
        {"assetId":"snd","volume":0.5,"loop":true},
        {"assetId":"missing"},
        {"assetId":"snd","volume":1,"loop":true,"aaAutoDuck":true,"aaDuckGain":0.2,
            "aaDuckAttackMs":100,"aaDuckReleaseMs":100},
        {"assetId":"snd","volume":0.25,"loop":true,"aaAutoDuck":false}
    ]});
    let preview = Mix::prepare_preview(dir.path(), &p, &ep, |_| Ok(()))?.mix;
    let export = Mix::episode(dir.path(), &p, &ep)?;
    // Same source on three tracks. Unchanged track contributes 0.0625 throughout.
    for (t, voice, inherited, custom) in [
        (0.7, 0., 1., 1.),
        (0.25, 0.25, 0.4, 0.2),
        (0.15, 0., 0.9, 0.6),
        (0.35, 0., 0.52, 0.6),
        (0.05, 0., 1., 1.),
        (0.25, 0.25, 0.4, 0.2),
    ] {
        let expected = voice + 0.125 * inherited + 0.25 * custom + 0.0625;
        assert_eq!(preview.sample(t), export.sample(t));
        assert!((export.sample(t)[0] - expected).abs() < 0.0001, "t={t}");
    }
    ep["aaAutoDuck"] = json!(false);
    let mix = Mix::episode(dir.path(), &p, &ep)?;
    assert!((mix.sample(0.25)[0] - (0.25 + 0.125 + 0.05 + 0.0625)).abs() < 0.0001);
    ep["scenes"][0]["script"][1]["ttsConfig"]["volume"] = json!(0);
    assert_eq!(Mix::episode(dir.path(), &p, &ep)?.sample(0.25), [0.4375; 2]);
    Ok(())
}

#[test]
fn duck_combines_with_insert_and_fades_without_touching_sfx_or_video() -> Result<()> {
    let dir = tempfile::tempdir()?;
    test_wav(dir.path())?;
    fs::write(
        dir.path().join("ramp.mov"),
        include_bytes!("../../audio/fixtures/ramp.mov"),
    )?;
    let p = json!({"assets":{"sounds":[{"id":"snd","url":"test.wav"}],
        "props":[{"type":"video","id":"v","url":"ramp.mov","durationMs":1000}]}});
    let mut ep = json!({"aaAutoDuck":true,"aaDuckGain":0.25,"scenes":[{
        "id":"s","aaVideoInsert":true,"aaBgmGain":0.5,
        "setup":{"objects":[{"type":"audio","refId":"snd","id":"sfx","playbackState":"play"},
            {"type":"prop","refId":"v","videoClip":{"audioEnabled":true,"sourceInMs":200,"sourceOutMs":300,"volume":0.5}}]},
        "script":[{"type":"narration","text":"旁白","ttsConfig":{"duration":100,"audioPath":"test.wav"}}]
    }],"bgmTracks":[{"assetId":"snd","volume":0.5,"fadeIn":0.1,"fadeOut":0.1}]});
    let with_music = Mix::episode(dir.path(), &p, &ep)?.sample(0.05);
    ep["bgmTracks"] = json!([]);
    let dry = Mix::episode(dir.path(), &p, &ep)?.sample(0.05);
    assert!(dry[0] > 0.5);
    let music = 0.25 * 0.5 * 0.5 * 0.5 * 0.5 * 0.25;
    assert!((with_music[0] - dry[0] - music).abs() < 0.0001);
    Ok(())
}
