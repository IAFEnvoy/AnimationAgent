use super::*;
use std::{sync::mpsc, time::Duration};

fn test_wav(root: &Path) -> Result<()> {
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
