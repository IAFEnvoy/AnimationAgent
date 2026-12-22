use super::*;

impl Mix {
    pub(super) fn video_audio(
        &mut self,
        root: &Path,
        project: &V,
        scene: &V,
        base: f32,
        mut check: impl FnMut() -> Result<()>,
    ) -> Result<()> {
        let scene_end = base + length(scene);
        for object in arr(&scene["setup"], "objects") {
            if !object["videoClip"].is_object() {
                continue;
            }
            let material = crate::render::material(project, object);
            if material["type"] != "video" {
                continue;
            }
            let v = VideoClip::read(object, material);
            let start = base + v.start_ms;
            if !v.audio_enabled || v.volume <= 0. || start >= scene_end {
                continue;
            }
            check()?;
            let path = resolve(root, st(material, "url"))?;
            let preserve = object["aaPreservePitch"] == true && v.playback_rate != 1.;
            let tempo = if preserve { v.playback_rate } else { 1. };
            let (pcm, rate) = extract(&path, &v, tempo, &mut check)
                .with_context(|| format!("无法读取视频原声：{}", path.display()))?;
            if pcm.is_empty() {
                continue;
            }
            let looping = v.end_mode == "loop";
            // Hold freezes only the picture. Fades use the audible scene interval.
            let end = if looping {
                scene_end
            } else {
                scene_end.min(start + v.duration_ms())
            };
            self.0.push(Clip {
                samples: pcm.into(),
                offset: 0.,
                rate: f64::from(rate) * f64::from(v.playback_rate / tempo),
                start: f64::from(start) / 1000.,
                end: f64::from(end) / 1000.,
                gain: v.volume,
                repeat: false,
                reverse_frames: v.reverse.then(|| {
                    (f64::from(v.source_out_ms - v.source_in_ms) * f64::from(rate)
                        / (1000. * f64::from(tempo)))
                    .round() as usize
                }),
                video_period: looping.then(|| f64::from(v.duration_ms()) / 1000.),
                fade_in: f64::from(v.fade_in_ms) / 1000.,
                fade_out: f64::from(v.fade_out_ms) / 1000.,
            });
        }
        Ok(())
    }
}

// The DLL streams stereo frames. Discard the prefix and stop decoding at the
// exclusive out point, keeping only the selected window in the mix.
fn extract(
    path: &Path,
    v: &VideoClip,
    tempo: f32,
    check: &mut impl FnMut() -> Result<()>,
) -> Result<(Vec<f32>, u32)> {
    const MAX_SAMPLES: usize = 128 * 1024 * 1024;
    let mut pcm = Vec::new();
    let exe = encoder::executable();
    if let Ok(exe) = &exe {
        let mut stopped = None;
        let result = video::audio_window_tempo(
            exe,
            path,
            v.source_in_ms,
            Some(v.source_out_ms - v.source_in_ms),
            tempo,
            |samples, _| {
                if let Err(err) = check() {
                    stopped = Some(err);
                    bail!("音频准备已取消");
                }
                ensure!(
                    samples.len() <= MAX_SAMPLES.saturating_sub(pcm.len()),
                    "视频原声片段过长，请缩短选区"
                );
                pcm.try_reserve(samples.len())?;
                pcm.extend_from_slice(samples);
                Ok(())
            },
        );
        if let Some(err) = stopped {
            return Err(err);
        }
        if result.is_ok() {
            return Ok((pcm, 48000));
        }
        if tempo != 1. || !pcm.is_empty() {
            result?;
        }
    }
    if tempo != 1. {
        exe.context("变速不变调需要支持 atempo 的 FFmpeg")?;
    }
    // Older custom FFmpeg builds do not have a PCM muxer.
    let mut rate = 0;
    let mut cursor = 0usize;
    let mut complete = false;
    let mut interrupted = Ok(());
    let result = stream_decode(path, &mut |data, hz| {
        if let Err(err) = check() {
            interrupted = Err(err);
            bail!("音频准备已停止");
        }
        ensure!(rate == 0 || rate == hz, "视频音轨采样率发生变化");
        rate = hz;
        let frame = |ms: f32| (f64::from(ms) * f64::from(hz) / 1000.).round() as usize;
        let out = frame(v.source_out_ms);
        let frames = data.len() / 2;
        let first = frame(v.source_in_ms).saturating_sub(cursor).min(frames);
        let last = out.saturating_sub(cursor).min(frames);
        let window = &data[first * 2..last * 2];
        ensure!(
            window.len() <= MAX_SAMPLES.saturating_sub(pcm.len()),
            "视频原声片段过长，请缩短选区"
        );
        pcm.try_reserve(window.len())?;
        pcm.extend_from_slice(window);
        cursor += frames;
        if cursor >= out {
            complete = true;
            bail!("已到视频原声裁剪终点");
        }
        Ok(())
    });
    interrupted?;
    if !complete {
        result?;
    }
    Ok((pcm, rate))
}

#[test]
fn reverse_stereo_short_track_loops_without_padding() {
    let mut mix = Mix::default();
    mix.0.push(Clip {
        samples: vec![0.1, 0.2, 0.3, 0.4].into(),
        offset: 0.,
        rate: 4.,
        start: 0.,
        end: 2.,
        gain: 1.,
        repeat: false,
        reverse_frames: Some(4),
        video_period: Some(1.),
        fade_in: 0.,
        fade_out: 0.,
    });
    for base in [0., 1.] {
        assert_eq!(mix.sample(base), [0.; 2]);
        assert_eq!(mix.sample(base + 0.5), [0.3, 0.4]);
        assert_eq!(mix.sample(base + 0.75), [0.1, 0.2]);
    }
    assert_eq!(mix.sample(2.), [0.; 2]);
    mix.0[0].reverse_frames = Some(usize::MAX);
    assert_eq!(mix.sample(0.), [0.; 2]);
}
