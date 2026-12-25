use super::*;

fn rgb(values: &[u8]) -> Vec<u8> {
    values.iter().flat_map(|&v| [v; 3]).collect()
}

#[test]
fn exact_fractional_rate_and_limits() {
    let rate = Rate::parse("30000/1001", 2).unwrap();
    assert_eq!(rate.dst, (60000, 1001));
    for bad in ["", "0", "1/0", "1/2", "-24", "61", "4294967295"] {
        assert!(Rate::parse(bad, 4).is_err());
    }
    assert!(Rate::parse("60", 4).is_ok());
    assert!(Rate::parse("24", 1).is_err());
}

#[test]
fn linear_rgb_blend_then_cut_then_tail_hold() {
    let input: &[u8] = &[0, 1, 20, 11, 20, 10, 255, 255, 255];
    let mut out = Vec::new();
    let job = Job::default();
    assert_eq!(
        interpolate(
            input,
            &mut out,
            [1, 1],
            Rate::parse("24", 2).unwrap(),
            18,
            &job
        )
        .unwrap(),
        1
    );
    assert_eq!(
        out,
        [
            0, 1, 20, 6, 11, 15, 11, 20, 10, 11, 20, 10, 255, 255, 255, 255, 255, 255
        ]
    );
    assert_eq!(job.frames.load(Relaxed), 6);
}

#[test]
fn exact_duration_for_all_multipliers() {
    for factor in 2..=4 {
        let rate = Rate::parse("24000/1001", factor).unwrap();
        let mut out = Vec::new();
        interpolate(
            &rgb(&[0, 12])[..],
            &mut out,
            [1, 1],
            rate,
            18,
            &Job::default(),
        )
        .unwrap();
        assert_eq!(out.len() as u32 / 3 * rate.src.0, 2 * rate.dst.0);
        assert_eq!(out[3], (12 / factor) as u8);
        assert!(out[factor as usize * 3..].iter().all(|&v| v == 12));
    }
}

#[test]
fn rejects_empty_partial_and_cancelled_streams() {
    let job = Job::default();
    for input in [&[][..], &[1u8, 2][..], &[1, 2, 3, 4][..]] {
        assert!(
            interpolate(
                input,
                std::io::sink(),
                [1, 1],
                Rate::parse("24", 2).unwrap(),
                18,
                &job
            )
            .is_err()
        );
    }
    job.cancel.store(true, Relaxed);
    assert!(
        interpolate(
            &[1u8, 2, 3][..],
            std::io::sink(),
            [1, 1],
            Rate::parse("24", 2).unwrap(),
            18,
            &job
        )
        .is_err()
    );
    assert_eq!(job.frames.load(Relaxed), 0);
}

#[test]
#[ignore = "requires configured FFmpeg with libx264"]
fn fixture_round_trip_preserves_duration_and_refuses_overwrite() -> Result<()> {
    let src =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/engine/media/video-fixtures/opaque.mp4");
    let dir = tempfile::tempdir()?;
    let dst = dir.path().join("补帧.mp4");
    let job = Job::default();
    assert_eq!(timing::detect(&src)?, "10");
    let rate = Rate::parse("10", 2)?;
    export(&src, &dst, rate, 18, &job)?;
    assert_eq!(job.frames.load(Relaxed), 42);
    assert_eq!(timing::detect(&dst)?, "20");
    let video = crate::media::video::probe(&dst)?;
    assert_eq!(video.size, [32, 16]);
    assert!((video.duration_ms - 2100.).abs() < 51.);
    let original = std::fs::read(&dst)?;
    assert!(export(&src, &dst, rate, 18, &Job::default()).is_err());
    assert_eq!(original, std::fs::read(dst)?);
    Ok(())
}

#[test]
#[ignore = "requires configured FFmpeg with libx264 and AAC"]
fn audio_beyond_last_video_frame_is_not_trimmed() -> Result<()> {
    let src =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/engine/media/video-fixtures/tail.mp4");
    let dir = tempfile::tempdir()?;
    let dst = dir.path().join("tail-2x.mp4");
    let job = Job::default();
    export(&src, &dst, Rate::parse("10", 2)?, 18, &job)?;
    assert_eq!(job.frames.load(Relaxed), 22);
    let mut samples = 0;
    crate::media::video::audio_window(
        &crate::media::video_audio_executable()?,
        &dst,
        3000.,
        Some(500.),
        |data, _| {
            samples += data.len();
            Ok(())
        },
    )?;
    assert!(samples > 0);
    Ok(())
}

#[test]
#[ignore = "requires configured FFmpeg with libx264 and lavfi"]
fn long_ffmpeg_export_keeps_video_grid_and_audio_tail() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("long-source.mp4");
    let dst = dir.path().join("long-output.mp4");
    let exe = crate::media::video_audio_executable()?;
    let log = tempfile::tempfile()?;
    let status = command(&exe, &log)?
        .args([
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=64x48:rate=2:duration=600",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=330:sample_rate=16000:duration=601",
            "-c:v",
            "libx264",
            "-c:a",
            "aac",
        ])
        .arg(&src)
        .status()?;
    ensure!(status.success(), "无法生成长视频测试源");

    let job = Job::default();
    export(&src, &dst, Rate::target("2", "5")?, 18, &job)?;
    assert_eq!(job.frames.load(Relaxed), 3000);
    assert_eq!(timing::detect(&dst)?, "5");
    let mut frames = 0;
    crate::media::video::audio_window(&exe, &dst, 600_250., Some(250.), |data, _| {
        frames += data.len() / 2;
        Ok(())
    })?;
    assert!(frames > 0);
    Ok(())
}

#[test]
fn custom_rate_uses_exact_phase_instead_of_rounded_multiplier() -> Result<()> {
    let rate = Rate::target("24", "60")?;
    let mut out = vec![];
    interpolate(
        &rgb(&[0, 10, 20, 30])[..],
        &mut out,
        [1, 1],
        rate,
        18,
        &Job::default(),
    )?;
    assert_eq!(out, rgb(&[0, 4, 8, 12, 16, 20, 24, 28, 30, 30]));
    let mut cut = vec![];
    interpolate(
        &rgb(&[0, 255])[..],
        &mut cut,
        [1, 1],
        rate,
        18,
        &Job::default(),
    )?;
    assert_eq!(cut, rgb(&[0, 0, 0, 255, 255]));
    assert_eq!(Rate::target("23.976", "59.94")?.fps(), 59.94);
    for bad in ["0", "24", "12", "240.1", "1/0", "60.0.0"] {
        assert!(Rate::target("24", bad).is_err());
    }
    Ok(())
}

#[test]
fn fractional_conversion_drift_is_at_most_half_a_frame() -> Result<()> {
    for (source, target) in [
        ("24000/1001", "60"),
        ("25", "30000/1001"),
        ("59.94", "60"),
        ("24", "60"),
    ] {
        let rate = Rate::target(source, target)?;
        for count in [1, 2, 7, 111, 24000] {
            let job = Job::default();
            interpolate(
                std::io::repeat(0).take(count * 3),
                std::io::sink(),
                [1, 1],
                rate,
                18,
                &job,
            )?;
            let (step, span) = rate.ticks();
            assert_eq!(job.frames.load(Relaxed), (count * span + step / 2) / step);
        }
    }
    Ok(())
}

#[test]
fn scene_detection_handles_dim_cuts_and_fast_motion() {
    let cols = CUT_GRID;
    let dark = vec![[18; 3]; cols * cols];
    let brighter = vec![[38; 3]; dark.len()];
    assert!(is_cut(&dark, &brighter, cols, 18));
    assert!(!is_cut(&dark, &brighter, cols, 100));
    let mut left = dark.clone();
    let mut right = dark.clone();
    for row in 0..cols {
        left[row * cols..row * cols + 7].fill([240; 3]);
        right[row * cols + 25..(row + 1) * cols].fill([240; 3]);
    }
    assert!(!is_cut(&left, &right, cols, 18));
    let texture: Vec<_> = (0..cols * cols)
        .map(|i| {
            [if (i / cols + i % cols) % 2 == 0 {
                20
            } else {
                200
            }; 3]
        })
        .collect();
    for (from, to) in texture.chunks_exact(cols).zip(right.chunks_exact_mut(cols)) {
        to[1..].copy_from_slice(&from[..cols - 1]);
    }
    assert!(!is_cut(&texture, &right, cols, 18));
}

#[test]
fn long_stream_keeps_exact_duration_and_only_prepares_changed_pairs() -> Result<()> {
    struct CountingPipeline {
        job: Job,
        pairs: std::cell::Cell<u64>,
    }
    impl Pipeline for CountingPipeline {
        fn cancelled(&self) -> bool {
            false
        }
        fn advance(&self) {
            self.job.advance();
        }
        fn prepare_pair(&self, _: &[u8], _: &[u8]) -> Result<()> {
            self.pairs.set(self.pairs.get() + 1);
            Ok(())
        }
        fn synthesize(
            &self,
            a: &[u8],
            b: &[u8],
            out: &mut [u8],
            phase: u64,
            span: u64,
        ) -> Result<()> {
            self.job.synthesize(a, b, out, phase, span)
        }
    }
    let job = CountingPipeline {
        job: Job::default(),
        pairs: Default::default(),
    };
    let count = 86_400;
    let rate = Rate::target("24000/1001", "60")?;
    let end = rgb(&[8, 240]);
    let input = std::io::repeat(0)
        .take((count - 2) * 3)
        .chain(end.as_slice());
    let cuts = interpolate(input, std::io::sink(), [1, 1], rate, 18, &job)?;
    let (step, span) = rate.ticks();
    assert_eq!(
        job.job.frames.load(Relaxed),
        (count * span + step / 2) / step
    );
    assert_eq!(job.pairs.get(), 1);
    assert_eq!(cuts, 1);
    Ok(())
}

#[test]
fn reads_video_fps_not_artwork_or_time_base() {
    let log = "  Stream #0:0: Video: mjpeg, 25 fps (attached pic)\n  Stream #0:1: Audio: aac\n  Stream #0:2(und): Video: h264, 1280x720, 29.97 fps, 60 tbr, 90000 tbn";
    assert_eq!(timing::summary(log).as_deref(), Some("30000/1001"));
    assert_eq!(
        timing::summary(&log.replace("29.97 fps", "12 fps")).as_deref(),
        Some("12")
    );
    assert_eq!(timing::summary(&log.replace("29.97 fps", "0 fps")), None);
    assert_eq!(timing::summary("Stream #0:1: Video: vp9, 90 tbr"), None);
}

#[test]
fn replacement_is_scoped_to_selected_clip_and_undoable() -> Result<()> {
    use crate::document::{Document, push};
    use serde_json::json;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("interpolate.aaproj");
    crate::editor::create(&path)?;
    let mut doc = Document::open(&path)?;
    let bytes = include_bytes!("../../engine/media/video-fixtures/opaque.mp4");
    std::fs::write(dir.path().join("original.mp4"), bytes)?;
    let asset = json!({"type":"video","id":"src","name":"原视频","url":"original.mp4","durationMs":2100,"aaSize":[32,16]});
    push(&mut doc.p["assets"], "props", asset);
    for name in ["共享对象", "选中对象"] {
        let mut o = doc.make("prop", name);
        o["refId"] = json!("src");
        o["width"] = json!(256);
        o["height"] = json!(128);
        o["videoClip"] = json!({"sourceInMs":100,"sourceOutMs":1600,"playbackRate":1.5,"reverse":true,"startMs":200});
        doc.insert(o);
    }
    doc.save()?;
    let selected = project::Selection::current(&doc).unwrap();
    let index = doc.selected().unwrap();
    let before = doc.objs().to_vec();
    let original_id = doc.object.clone();
    doc.object = before.iter().find(|o| o["id"] != original_id).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(selected.rebind(&mut doc, "other.mp4").is_err());
    doc.object = original_id;
    let dst = dir.path().join("result.mp4");
    std::fs::write(&dst, bytes)?;
    let stamp = project::Stamp::read(&dst)?;
    let before_project = doc.p.clone();
    let undo_before = doc.undo.clone();
    let redo_before = doc.redo.clone();
    let staged = project::stage(doc.root(), &dst, &stamp)?;
    crate::editor::transact(&path, None, |disk| {
        disk["meta"]["name"] = json!("external edit");
        Ok(())
    })?;
    assert!(selected.install(&mut doc, staged).is_err());
    assert_eq!(std::fs::read_dir(dir.path().join("assets"))?.count(), 0);
    assert_eq!(doc.p, before_project);
    assert_eq!(doc.undo, undo_before);
    assert_eq!(doc.redo, redo_before);
    assert_eq!(crate::editor::load(&path)?["meta"]["name"], "external edit");
    crate::editor::transact(&path, None, |disk| {
        *disk = before_project.clone();
        Ok(())
    })?;
    let staged = project::stage(doc.root(), &dst, &stamp)?;
    selected.install(&mut doc, staged)?;
    let mut expected = before.clone();
    assert_ne!(doc.objs()[index]["refId"], "src");
    expected[index]["refId"] = doc.objs()[index]["refId"].clone();
    assert_eq!(doc.objs(), expected.as_slice());
    let replaced = crate::render::material(&doc.p, &doc.objs()[index]);
    assert_eq!(replaced["aaSize"], json!([32, 16]));
    assert!(crate::render::resolve(doc.root(), replaced["url"].as_str().unwrap())?.is_file());
    doc.history(false)?;
    assert_eq!(doc.objs(), before.as_slice());
    let redo_before = doc.redo.clone();
    std::fs::remove_file(&dst)?;
    assert!(project::stage(doc.root(), &dst, &stamp).is_err());
    assert_eq!(std::fs::read_dir(dir.path().join("assets"))?.count(), 1);
    assert_eq!(doc.redo, redo_before);
    doc.history(true)?;
    assert_eq!(doc.objs(), expected.as_slice());
    std::fs::write(&dst, b"changed")?;
    assert!(project::stage(doc.root(), &dst, &stamp).is_err());
    Ok(())
}

#[test]
fn background_rebind_rejects_changed_source_and_audio_only() -> Result<()> {
    use serde_json::json;
    let mut doc = crate::document::Document::default();
    doc.p = json!({"assets":{"backgrounds":[{"id":"bg","type":"video","url":"original.mp4"}]},"episodes":[{"scenes":[{"id":"scene","setup":{"objects":[{"id":"layer","type":"background","refId":"bg"}]}}]}]});
    doc.object = "layer".into();
    let selection = project::Selection::current(&doc).unwrap();
    doc.scene_mut()["setup"]["objects"][0]["aaVideoAudioOnly"] = json!(true);
    assert!(project::Selection::current(&doc).is_none());
    doc.scene_mut()["setup"]["objects"][0]["aaVideoAudioOnly"] = json!(false);
    doc.p["assets"]["backgrounds"][0]["url"] = json!("changed.mp4");
    assert!(selection.rebind(&mut doc, "new.mp4").is_err());
    doc.p["assets"]["backgrounds"][0]["url"] = json!("original.mp4");
    selection.rebind(&mut doc, "new.mp4")?;
    assert_eq!(doc.p["assets"]["backgrounds"][1]["url"], "new.mp4");
    assert_eq!(doc.p["assets"]["backgrounds"][0]["url"], "original.mp4");
    Ok(())
}
