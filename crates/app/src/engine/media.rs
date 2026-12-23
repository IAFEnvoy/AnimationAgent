use crate::{
    editor::{commit_media, uid},
    render::{Renderer, resolve},
    timeline::*,
};
use anyhow::{Context, Result, bail, ensure};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use serde_json::{Value as V, json};
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
};
#[cfg(test)]
#[path = "media/audit_tests.rs"]
mod audit_tests;
#[path = "decoder.rs"]
mod decoder;
#[cfg(not(test))]
pub(crate) fn check_audio_module() -> Result<()> {
    decoder::preflight()
}
#[path = "media/animate_audio.rs"]
mod animate_audio;
#[path = "media/dynamics.rs"]
mod dynamics;
#[path = "media/video_audio.rs"]
mod video_audio;
pub(crate) use decoder::{decode, stream_decode};
pub(crate) use dynamics::DuckProfile;
struct Clip {
    samples: Arc<[f32]>,
    offset: f64,
    rate: f64,
    start: f64,
    end: f64,
    gain: f32,
    repeat: bool,
    video_period: Option<f64>,
    reverse_frames: Option<usize>,
    fade_in: f64,
    fade_out: f64,
}
pub(crate) fn timing(samples: &[f32], rate: f64, url: &str) -> V {
    let duration = (samples.len() as f64 * 500. / rate).round() as usize;
    let frame = (rate / 100.).floor().max(1.) as usize * 2;
    let mut pauses: Vec<(usize, usize)> = Vec::new();
    let mut start = None;
    for (index, slice) in samples
        .chunks(frame)
        .chain(std::iter::once(&[][..]))
        .enumerate()
    {
        let ms = (index * 10).min(duration);
        let power = slice
            .iter()
            .step_by(2)
            .map(|x| (*x as f64).powi(2))
            .sum::<f64>();
        let silent = !slice.is_empty()
            && 20. * ((power / (slice.len() / 2) as f64).sqrt() + 1e-8).log10() < -35.;
        if silent {
            start.get_or_insert(ms);
        } else if let Some(from) = start.take()
            && ms - from >= 100
        {
            if let Some(last) = pauses.last_mut()
                && from - last.1 <= 80
            {
                last.1 = ms;
            } else {
                pauses.push((from, ms));
            }
        }
    }
    let segment = |(a, b): (usize, usize)| json!({"startMs":a,"endMs":b,"durationMs":b-a});
    let speech = |min_pause| {
        let mut result = vec![];
        let mut cursor = 0;
        for &(a, b) in &pauses {
            if b - a < min_pause {
                continue;
            }
            if a >= cursor + 60 {
                result.push(segment((cursor, a)));
            }
            cursor = b;
        }
        if duration >= cursor + 60 {
            result.push(segment((cursor, duration)));
        }
        result
    };
    let created = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default();
    json!({"schemaVersion":1,"audioPath":url,"audioDurationMs":duration,"createdAt":created,
        "analyzer":{"method":"rms_silence_detect","frameMs":10,"thresholdDb":-35,"minPauseMs":100,"mergeGapMs":80,"minSpeechMs":60,"animationStopPauseMs":150},
        "pauseSegments":pauses.iter().copied().map(segment).collect::<Vec<_>>(),"speechSegments":speech(100),"animationSpeechSegments":speech(150)})
}
pub fn analyze(file: &Path, url: &str) -> Result<V> {
    let (samples, rate) = decode(file)?;
    Ok(timing(&samples, rate, url))
}
pub fn reanalyze_lips(root: &Path, url: &str, threshold: f32, hold: u32) -> Result<V> {
    let (samples, rate) = decode(&resolve(root, url)?)?;
    Ok(json!(aa_animate_core::lip_keys(
        samples,
        rate as u32,
        threshold,
        hold
    )?))
}
pub fn record_timing(root: &Path, url: &str) -> Result<(u64, V)> {
    let file = resolve(root, url)?;
    let (samples, rate) = decode(&file)?;
    let data = timing(&samples, rate, url);
    // Keep the recording usable even when it exceeds the analyzer's limits.
    let keys = aa_animate_core::lip_keys(samples, rate as u32, 0.08, 2).ok();
    File::create_new(file.with_extension("timing.json"))?.write_all(&serde_json::to_vec(&data)?)?;
    Ok((data["audioDurationMs"].as_u64().unwrap(), json!(keys)))
}
#[test]
fn pause_thresholds() {
    let mut pcm = vec![0.4; 2000];
    for (start, end) in [(100, 210), (300, 410), (460, 570), (800, 890)] {
        pcm[start * 2..end * 2].fill(0.);
    }
    let data = timing(&pcm, 1000., "voice.wav");
    assert_eq!(arr(&data, "pauseSegments").len(), 2);
    assert_eq!(data["pauseSegments"][1]["durationMs"], 270);
    assert_eq!(data["animationSpeechSegments"][0]["endMs"], 300);
    assert_eq!(data["speechSegments"][0]["endMs"], 100);
}
#[derive(Clone, Copy, Default)]
pub(crate) struct AudioProgress {
    pub scene: Option<usize>,
    pub done: usize,
    pub total: usize,
}

#[derive(Debug)]
pub(crate) struct VoiceIssue {
    pub scene: usize,
    pub block: usize,
    pub reason: String,
}

pub(crate) struct PreparedAudio {
    pub mix: Mix,
    pub issues: Vec<VoiceIssue>,
}

fn audio_events(block: &V) -> Vec<(f32, &V)> {
    let actions = arr(block, "actions");
    let mut events = execution_order(actions)
        .into_iter()
        .map(|i| &actions[i])
        .filter(|a| a["type"] == "set_audio")
        .map(|a| (action_times(block, a).0, a))
        .collect::<Vec<_>>();
    // Character timing can override a slot's timestamp. Sort chronologically,
    // preserving the visual evaluator's compatibility/explicit order for ties.
    events.sort_by(|a, b| a.0.total_cmp(&b.0));
    events
}

#[derive(Default)]
struct BgmEnvelope {
    first_track: usize,
    duck: dynamics::Ducking,
    tracks: Vec<Option<DuckProfile>>,
    inserts: Vec<(f64, f64, f32)>,
}
#[derive(Default)]
pub struct Mix(
    Vec<Clip>,
    std::collections::HashMap<PathBuf, (Arc<[f32]>, f64)>,
    BgmEnvelope,
    Vec<animate_audio::Automation>,
);
impl Mix {
    fn add(
        &mut self,
        root: &Path,
        url: &str,
        start: f32,
        end: f32,
        o: &V,
        mut check: impl FnMut() -> Result<()>,
    ) -> Result<()> {
        if url.is_empty() || end <= start {
            return Ok(());
        }
        let file = resolve(root, url)?;
        let (samples, rate) = if let Some(decoded) = self.1.get(&file) {
            decoded.clone()
        } else {
            let mut pcm = Vec::new();
            let mut rate = 0;
            let mut interrupted = Ok(());
            let decoded = stream_decode(&file, &mut |samples, hz| {
                if let Err(err) = check() {
                    interrupted = Err(err);
                    bail!("音频准备已停止");
                }
                pcm.try_reserve(samples.len())?;
                pcm.extend_from_slice(samples);
                rate = hz;
                Ok(())
            });
            interrupted?;
            decoded?;
            ensure!(rate > 0 && !pcm.is_empty(), "解码器未返回音频数据");
            let pair = (Arc::<[f32]>::from(pcm), f64::from(rate));
            self.1.insert(file, pair.clone());
            pair
        };
        let offset = f64::from(n(o, "_offsetMs", 0.)) / 1000.;
        let start = f64::from(start) / 1000.;
        let mut end = f64::from(end) / 1000.;
        if o["loop"] != true {
            end = end.min(start + samples.len() as f64 / (2. * rate) - offset);
        }
        if end <= start {
            return Ok(());
        }
        self.0.push(Clip {
            samples,
            offset,
            rate,
            start,
            end,
            gain: n(o, "volume", 1.),
            repeat: o["loop"] == true,
            video_period: None,
            reverse_frames: None,
            fade_in: n(o, "fadeIn", 0.) as f64 / 1000.,
            fade_out: n(o, "fadeOut", 0.) as f64 / 1000.,
        });
        Ok(())
    }
    fn sample(&self, t: f64) -> [f32; 2] {
        let mut out = [0f32; 2];
        let inserts = &self.2.inserts;
        let insert_gain = inserts
            .get(inserts.partition_point(|&(_, end, _)| end <= t))
            .filter(|&&(start, _, _)| start <= t)
            .map_or(1., |&(_, _, gain)| gain);
        let gaps = self.2.duck.gaps_ms(t);
        for (index, clip) in self.0.iter().enumerate() {
            if t < clip.start || t >= clip.end {
                continue;
            }
            let x = t - clip.start + clip.offset;
            // Video loops follow the picture; Animate repeats its trimmed source window.
            let automation = self.3.get(index);
            let position = clip.video_period.map_or(x, |period| {
                (t - clip.start + automation.map_or(0., |a| a.phase)).rem_euclid(period)
                    + clip.offset
            });
            // Mirror stereo frame indices, not samples. A short audio track leaves
            // silence at the front of each reversed picture window, without padding PCM.
            let frame = (position * clip.rate) as usize;
            let frame = match clip.reverse_frames {
                Some(len) if frame < len => len - 1 - frame,
                Some(_) => continue,
                None => frame,
            };
            let Some(mut idx) = frame.checked_mul(2) else {
                continue;
            };
            if clip.repeat {
                idx %= clip.samples.len()
            } else if idx >= clip.samples.len() {
                continue;
            }
            let mut gain = clip.gain;
            if let Some(&profile) = index
                .checked_sub(self.2.first_track)
                .and_then(|i| self.2.tracks.get(i))
            {
                gain *= insert_gain * profile.map_or(1., |p| p.gain(gaps));
            }
            if clip.fade_in > 0. {
                let elapsed = if clip.video_period.is_some() {
                    t - clip.start
                } else {
                    x
                };
                gain *= (elapsed / clip.fade_in).min(1.) as f32
            }
            if clip.fade_out > 0. {
                gain *= ((clip.end - t) / clip.fade_out).min(1.) as f32
            }
            let stereo = automation.map_or([1.; 2], |a| a.gain(position));
            for (i, channel) in out.iter_mut().enumerate() {
                *channel += clip.samples[idx + i] * gain * stereo[i];
            }
        }
        out.map(|x| x.clamp(-1., 1.))
    }
    fn effects(
        &mut self,
        root: &Path,
        p: &V,
        s: &V,
        offset: f32,
        end: f32,
        mut check: impl FnMut() -> Result<()>,
    ) -> Result<()> {
        self.animate_audio(root, p, s, offset, end, &mut check)?;
        let blocks = arr(s, "script");
        let mut at = offset;
        let mut events = vec![];
        for b in blocks {
            check()?;
            events.extend(audio_events(b).into_iter().map(|(time, a)| (at + time, a)));
            at += duration(b);
        }
        for o in arr(&s["setup"], "objects")
            .iter()
            .filter(|o| o["type"] == "audio" && !o["aaAnimateCues"].is_array())
        {
            check()?;
            let url = st(asset(p, o), "url");
            let mut config = o.clone();
            let mut start = if o["playbackState"] == "play" {
                Some(offset)
            } else {
                None
            };
            let mut cursor = 0f32;
            let mut paused = false;
            for &(when, a) in &events {
                if a["target"] != o["id"] {
                    continue;
                }
                let action = st(&a["params"], "action");
                if (action == "resume" && !paused) || (action == "pause" && start.is_none()) {
                    continue;
                }
                if let Some(prev) = start.take() {
                    if matches!(action, "stop" | "pause") && a["params"]["fadeOut"].is_number() {
                        config["fadeOut"] = a["params"]["fadeOut"].clone();
                    }
                    config["_offsetMs"] = json!(cursor);
                    self.add(root, url, prev, when, &config, &mut check)?;
                    cursor += when - prev;
                }
                for k in ["loop", "volume", "fadeIn", "fadeOut"] {
                    if let Some(v) = a["params"].get(k) {
                        config[k] = v.clone()
                    }
                }
                match action {
                    "play" => {
                        cursor = 0.;
                        paused = false;
                        start = Some(when);
                    }
                    "resume" => {
                        paused = false;
                        start = Some(when);
                    }
                    "pause" => paused = true,
                    "stop" => {
                        paused = false;
                        cursor = 0.;
                    }
                    _ => {}
                }
            }
            if let Some(prev) = start {
                config["_offsetMs"] = json!(cursor);
                self.add(root, url, prev, end, &config, &mut check)?
            }
        }
        Ok(())
    }
    pub fn episode(root: &Path, p: &V, e: &V) -> Result<Self> {
        Ok(Self::build(root, p, e, false, |_| Ok(()))?.mix)
    }

    pub(crate) fn prepare_preview(
        root: &Path,
        p: &V,
        e: &V,
        update: impl FnMut(AudioProgress) -> Result<()>,
    ) -> Result<PreparedAudio> {
        Self::build(root, p, e, true, update)
    }
    fn build(
        root: &Path,
        p: &V,
        e: &V,
        preview: bool,
        mut update: impl FnMut(AudioProgress) -> Result<()>,
    ) -> Result<PreparedAudio> {
        let mut mix = Self::default();
        mix.2.duck = dynamics::Ducking::new(e);
        let mut issues = vec![];
        let scenes = arr(e, "scenes");
        let mut progress = AudioProgress {
            total: scenes
                .iter()
                .map(|s| 1 + arr(s, "script").len())
                .sum::<usize>()
                + arr(e, "bgmTracks").len(),
            ..Default::default()
        };
        let mut t = 0.;
        for (scene, s) in scenes.iter().enumerate() {
            let mut at = t;
            progress.scene = Some(scene);
            for (block, b) in arr(s, "script").iter().enumerate() {
                update(progress)?;
                let cfg = &b["ttsConfig"];
                let url = st(cfg, "audioPath");
                let end = at + duration(b);
                let before = mix.0.len();
                let audio = mix.add(root, url, at, end, cfg, || update(progress));
                update(progress)?;
                if let Some(voice) = mix.0.get_mut(before) {
                    mix.2.duck.analyze(voice, e);
                }
                let expects_voice = matches!(st(b, "type"), "dialogue" | "narration")
                    && !st(b, "text").trim().is_empty();
                if preview && (expects_voice || !url.is_empty()) {
                    let reason = if url.is_empty() {
                        Some("尚未配音".to_owned())
                    } else {
                        audio.err().map(|err| format!("配音不可用：{err:#}"))
                    };
                    if let Some(reason) = reason {
                        issues.push(VoiceIssue {
                            scene,
                            block,
                            reason,
                        });
                    }
                } else {
                    audio?;
                }
                at = end;
                progress.done += 1;
            }
            update(progress)?;
            mix.video_audio(root, p, s, t, || update(progress))?;
            mix.effects(root, p, s, t, t + length(s), || update(progress))?;
            progress.done += 1;
            let end = t + length(s);
            if s["aaVideoInsert"] == true {
                mix.2.inserts.push((
                    f64::from(t) / 1000.,
                    f64::from(end) / 1000.,
                    n(s, "aaBgmGain", 0.).clamp(0., 1.),
                ));
            }
            t = end;
        }
        // All subsequent clips are BGM. Attenuate without restarting the track or its fades.
        mix.2.first_track = mix.0.len();
        progress.scene = None;
        for track in arr(e, "bgmTracks") {
            update(progress)?;
            let Some(a) = arr(&p["assets"], "sounds")
                .iter()
                .chain(arr(&p["assets"], "musics"))
                .find(|a| a["id"] == track["assetId"])
            else {
                progress.done += 1;
                continue;
            };
            let boundary = |mark: &V, end: bool| {
                let mut time = 0.;
                for s in arr(e, "scenes") {
                    if s["id"] == mark["sceneId"] {
                        if mark["blockId"].is_null() {
                            return time + if end { length(s) } else { 0. };
                        }
                        for b in arr(s, "script") {
                            if b["id"] == mark["blockId"] {
                                return time + if end { duration(b) } else { 0. };
                            }
                            time += duration(b);
                        }
                    } else {
                        time += length(s)
                    }
                }
                if end { t } else { 0. }
            };
            let mut options = track.clone();
            for key in ["fadeIn", "fadeOut"] {
                options[key] = json!(n(track, key, 0.) * 1000.);
            }
            let before = mix.0.len();
            mix.add(
                root,
                st(a, "url"),
                boundary(&track["start"], false),
                boundary(&track["end"], true),
                &options,
                || update(progress),
            )?;
            // A missing URL or empty range adds no clip and must not shift
            // the profiles of subsequent tracks.
            if mix.0.len() > before {
                mix.2.tracks.push(DuckProfile::track(e, track));
            }
            progress.done += 1;
        }
        update(progress)?;
        Ok(PreparedAudio { mix, issues })
    }
    pub fn play(
        self,
        t: f32,
        speed: f32,
        gain: std::sync::Arc<std::sync::atomic::AtomicU32>,
        bounds: Option<(f32, f32)>,
    ) -> Result<Option<cpal::Stream>> {
        self.output(t, speed, gain, None, bounds)
    }
    pub(crate) fn audition(
        root: &Path,
        p: &V,
        scene: &V,
        gain: Arc<std::sync::atomic::AtomicU32>,
        cursor: Arc<std::sync::atomic::AtomicU32>,
    ) -> Result<Option<cpal::Stream>> {
        let mix = Self::episode(root, p, &json!({"scenes":[scene]}))?;
        if cursor.load(std::sync::atomic::Ordering::Relaxed) == u32::MAX {
            return Ok(None);
        }
        mix.output(0., 1., gain, Some(cursor), None)
    }
    fn output(
        self,
        t: f32,
        speed: f32,
        gain: Arc<std::sync::atomic::AtomicU32>,
        cursor: Option<Arc<std::sync::atomic::AtomicU32>>,
        bounds: Option<(f32, f32)>,
    ) -> Result<Option<cpal::Stream>> {
        if self.0.is_empty() {
            return Ok(None);
        }
        let device = cpal::default_host()
            .default_output_device()
            .context("没有音频设备")?;
        let config = device.default_output_config()?;
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => {
                self.stream::<f32>(&device, &config.into(), t, speed, gain, cursor, bounds)?
            }
            cpal::SampleFormat::I16 => {
                self.stream::<i16>(&device, &config.into(), t, speed, gain, cursor, bounds)?
            }
            cpal::SampleFormat::U16 => {
                self.stream::<u16>(&device, &config.into(), t, speed, gain, cursor, bounds)?
            }
            _ => bail!("不支持当前音频设备格式"),
        };
        stream.play()?;
        Ok(Some(stream))
    }
    fn stream<T: cpal::SizedSample + cpal::FromSample<f32>>(
        self,
        dev: &cpal::Device,
        cfg: &cpal::StreamConfig,
        start: f32,
        speed: f32,
        gain: std::sync::Arc<std::sync::atomic::AtomicU32>,
        cursor: Option<Arc<std::sync::atomic::AtomicU32>>,
        bounds: Option<(f32, f32)>,
    ) -> Result<cpal::Stream> {
        let bounds = bounds
            .filter(|(a, b)| b > a)
            .map(|(a, b)| (a as f64 / 1000., b as f64 / 1000.));
        let mut last = u32::MAX;
        let mut age = 1.0_f64;
        let channels = cfg.channels as usize;
        let mut t = start as f64 / 1000.;
        let step = f64::from(speed) / f64::from(cfg.sample_rate);
        Ok(dev.build_output_stream(
            cfg,
            move |out: &mut [T], _| {
                let gain = f32::from_bits(gain.load(std::sync::atomic::Ordering::Relaxed));
                if let Some(pos) = &cursor {
                    let current = pos.load(std::sync::atomic::Ordering::Relaxed);
                    if current == u32::MAX {
                        age = 1.;
                    } else if last != current {
                        last = current;
                        t = f32::from_bits(current) as f64 / 1000.;
                        age = 0.;
                    }
                }
                for frame in out.chunks_mut(channels) {
                    if let Some((a, b)) = bounds
                        && t >= b
                    {
                        t = a + (t - a).rem_euclid(b - a);
                    }
                    let lr = if cursor.is_none() {
                        self.sample(t)
                    } else if age >= 0.040 {
                        [0.; 2]
                    } else {
                        let fade = (age.min(0.040 - age) / 0.003).clamp(0., 1.) as f32;
                        age += step;
                        self.sample(t).map(|x| x * fade)
                    };
                    for (i, c) in frame.iter_mut().enumerate() {
                        *c = T::from_sample(lr[i % 2] * gain);
                    }
                    t += step;
                }
            },
            |e| eprintln!("{e}"),
            None,
        )?)
    }
}
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
use super::video_overlay;
#[path = "encoder.rs"]
mod encoder;
pub(crate) fn video_audio_executable() -> Result<PathBuf> {
    encoder::executable()
}
pub(crate) mod video;
pub use encoder::{Detection, Encoder, Fit, Preset, Quality, Settings, Speed};
#[path = "media/export_control.rs"]
mod export_control;
use export_control::EncoderProcess;
pub(crate) use export_control::{
    ExportCancelled, ExportControl, ExportProgress, ExportReport, ExportStage,
};

pub fn export(
    root: &Path,
    p: &V,
    ep: &V,
    dest: &Path,
    progress: Arc<AtomicU32>,
    settings: Settings,
) -> Result<Encoder> {
    Ok(export_controlled(
        root,
        p,
        ep,
        dest,
        Arc::new(ExportControl::new(progress)),
        settings,
        None,
    )?
    .codec)
}

// Episode-relative milliseconds, with an exclusive end for both audio and video.
fn export_span(full: f32, window: Option<(f32, f32)>) -> Result<(f32, f32)> {
    let (start, end) = window.unwrap_or((0., full));
    ensure!(
        full.is_finite() && start >= 0. && start < end && end <= full,
        "导出区间无效"
    );
    Ok((start, end - start))
}

#[test]
fn export_span_validates_episode_bounds() {
    assert_eq!(export_span(900., None).unwrap(), (0., 900.));
    assert_eq!(export_span(900., Some((860., 900.))).unwrap(), (860., 40.));
    for bad in [
        (-1., 40.),
        (40., 40.),
        (30., 20.),
        (0., 901.),
        (f32::NAN, 10.),
    ] {
        assert!(export_span(900., Some(bad)).is_err());
    }
}

pub(crate) fn export_controlled(
    root: &Path,
    p: &V,
    ep: &V,
    dest: &Path,
    control: Arc<ExportControl>,
    settings: Settings,
    window: Option<(f32, f32)>,
) -> Result<ExportReport> {
    use std::time::Instant;
    let started = Instant::now();
    control.begin();
    control.check()?;
    let choice = settings.encoder();
    let ext = settings.extension();
    ensure!(
        dest.extension()
            .is_some_and(|s| s.eq_ignore_ascii_case(ext))
            && !dest.try_exists()?,
        "请指定尚不存在的 .{ext} 文件"
    );
    let res = &p["meta"]["resolution"];
    let w = n(res, "w", 1920.) as u32;
    let h = n(res, "h", 1080.) as u32;
    let fps = n(&p["meta"], "fps", 25.);
    ensure!(
        (2..=7680).contains(&w)
            && (2..=4320).contains(&h)
            && w.is_multiple_of(2)
            && h.is_multiple_of(2)
            && (1.0..=120.0).contains(&fps),
        "分辨率需为偶数，帧率 1–120"
    );
    let source = (w, h);
    let (w, h, fps) = settings.preset.map_or((w, h, fps), |p| p.format);
    let scenes = arr(ep, "scenes");
    ensure!(!scenes.is_empty(), "没有场景");
    let lengths = scenes.iter().map(length).collect::<Vec<_>>();
    let full = lengths.iter().sum::<f32>();
    let (origin, total) = export_span(full, window)?;
    let full_frames = (full * fps / 1000.).ceil() as u64;
    let frames = (total * fps / 1000.).ceil() as u64;
    control.totals(scenes.len(), frames);
    let ffmpeg = encoder::executable()?;
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let staging = tempfile::Builder::new()
        .prefix(".aa-export-")
        .tempdir_in(parent)?;
    let renderer = || -> Result<Renderer> {
        control.check()?;
        let mut r = Renderer::headless(source.0, source.1)?;
        r.sequential_export();
        r.check_plugins(ep)?;
        Ok(r)
    };
    let mut r = renderer()?;
    control.check()?;
    let art = video_overlay::Art::prepare(root, p, Some((r.device.clone(), r.queue.clone())))?;
    control.stage(ExportStage::Audio);
    let mix = Mix::build(root, p, ep, false, |progress| {
        control.check()?;
        control.scene(progress.scene);
        Ok(())
    })?
    .mix;
    control.scene(None);
    let audio = staging.path().join("audio.pcm");
    let mut file = std::io::BufWriter::new(File::create_new(&audio)?);
    for i in 0..(total * 48.) as u64 {
        if i % 4096 == 0 {
            control.check()?;
        }
        file.write_all(bytemuck::bytes_of(
            &mix.sample(f64::from(origin) / 1000. + i as f64 / 48000.),
        ))?;
    }
    file.flush()?;
    drop(file);
    drop(mix);
    control.stage(ExportStage::Encoder);
    control.check()?;
    let mut codec = if choice == Encoder::Auto {
        settings
            .detected
            .unwrap_or_else(|| Detection::detect(w, h, fps).best())
    } else {
        choice
    };
    let mut fallback = false;
    let out = loop {
        control.encode(codec, fallback);
        if fallback {
            r = renderer()?;
        }
        let out = staging
            .path()
            .join(format!("attempt-{}.{ext}", u8::from(fallback)));
        let same_ratio = source.0 * h == source.1 * w;
        let pipe = if same_ratio { source } else { (w, h) };
        if !same_ratio {
            r.deferred_subtitle = Some((String::new(), V::Null));
        }
        let mut overlay = SubtitleOverlay::default();
        let mut cmd = encoder::command_at(&ffmpeg, pipe.0, pipe.1, fps);
        cmd.args(["-f", "f32le", "-ar", "48000", "-ac", "2", "-i"])
            .arg(&audio);
        if pipe != (w, h) {
            cmd.args(["-s:v", &format!("{w}x{h}")]);
        }
        codec.configure(
            &mut cmd,
            settings.quality.rate((w, h, fps)),
            settings.speed,
            settings.quality,
        );
        cmd.args([
            "-c:a",
            "aac",
            "-b:a",
            &format!("{}k", settings.audio),
            "-movflags",
            "+faststart",
        ])
        .arg(&out);
        let mut process = EncoderProcess::spawn(&mut cmd, control.clone())
            .context("未能启动 FFmpeg，请检查 tools 目录或 PATH")?;
        control.stage(ExportStage::Frames);
        let mut input = process.input.take().context("编码器输入管道不可用")?;
        let result = (|| -> Result<()> {
            let mut index = 0;
            let mut start = 0.;
            for i in 0..frames {
                control.check()?;
                let ms = origin + i as f32 * 1000. / fps;
                while index + 1 < scenes.len() && ms - start >= lengths[index] {
                    start += lengths[index];
                    index += 1;
                }
                control.scene(Some(index));
                r.draw_scene(root, p, &scenes[index], ms - start, false);
                ensure!(r.warning.is_empty(), "{}", r.warning);
                let pixels = fit_frame(r.pixels()?, source, pipe, settings.fit)?;
                let caption = r.deferred_subtitle.as_ref().filter(|s| !s.0.is_empty());
                let clock =
                    video_overlay::Clock::sample(ms, full_frames, fps).for_scene(&scenes[index]);
                let layers = video_overlay::layout(p, &art, (pipe.0 as f32, pipe.1 as f32), &clock);
                if caption.is_none() && layers.is_empty() {
                    input.write_all(&pixels)?;
                } else {
                    let mut frame = image::RgbaImage::from_raw(pipe.0, pipe.1, pixels)
                        .context("叠加层画幅尺寸异常")?;
                    if let Some((text, style)) = caption {
                        overlay.paint(&mut frame, style, text);
                    }
                    video_overlay::composite(&mut frame, &art, &layers);
                    input.write_all(frame.as_raw())?;
                }
                control.frame(index, i + 1);
            }
            Ok(())
        })();
        drop(input);
        control.check()?;
        let broken = result.as_ref().is_err_and(|e| {
            e.downcast_ref::<std::io::Error>().is_some_and(|e| {
                matches!(
                    e.kind(),
                    std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
                )
            })
        });
        // Drop kills FFmpeg and reaps it before scratch cleanup on render failures.
        let result = match result {
            Err(err) if !broken => return Err(err),
            result => result,
        };
        control.stage(ExportStage::Finalize);
        let status = process.finish()?;
        control.check()?;
        if !status.success() && choice == Encoder::Auto && codec != Encoder::Cpu {
            codec = Encoder::Cpu;
            fallback = true;
            continue;
        }
        if !status.success() && matches!(codec, Encoder::ProRes | Encoder::Hevc) {
            bail!(
                "{} 编码失败，请检查 FFmpeg 是否支持该编码器和容器",
                codec.label()
            );
        }
        if !status.success() && codec != Encoder::Cpu {
            bail!("{} 编码失败，请检查显卡驱动或改用 CPU", codec.label());
        }
        result?;
        ensure!(status.success(), "FFmpeg 编码失败（{status}）");
        break out;
    };
    control.stage(ExportStage::Publish);
    let bytes = control.publish(&out, dest)?;
    Ok(ExportReport {
        codec,
        bytes,
        frames,
        elapsed: started.elapsed(),
        video_seconds: frames as f64 / f64::from(fps),
    })
}
use crate::ai::Provider;
#[derive(PartialEq)]
pub(crate) struct SpeechGroup {
    pub provider: Provider,
    pub lines: Vec<(usize, u32, V)>,
}
pub(crate) fn speech_config<'a>(before: &V, b: &V, actors: &'a V, narrator: &'a V) -> &'a V {
    if b["type"] == "narration" {
        &narrator["voice"]
    } else {
        let actor = crate::project::cast::speaker_actor(&before, b);
        actors
            .as_array()
            .and_then(|list| list.iter().find(|a| !actor.is_empty() && a["id"] == actor))
            .map(|a| &a["voice"])
            .unwrap_or(&V::Null)
    }
}
pub(crate) fn plan_speech(
    before: &V,
    index: Option<usize>,
    actors: &V,
    narrator: &V,
    http_voice: u32,
    local_voice: u32,
    mut resolve: impl FnMut(&V) -> Result<Provider>,
) -> Result<Vec<SpeechGroup>> {
    let mut groups: Vec<SpeechGroup> = vec![];
    for (i, b) in arr(&before, "script").iter().enumerate() {
        if let Some(idx) = index {
            if idx != i {
                continue;
            }
        } else if !matches!(st(b, "type"), "dialogue" | "narration")
            || !st(&b["ttsConfig"], "audioPath").is_empty()
            || st(b, "text").trim().is_empty()
        {
            continue;
        }
        let text = st(b, "text");
        ensure!(!text.trim().is_empty(), "请先输入台词");
        let config = speech_config(before, b, actors, narrator);
        let provider = resolve(config).with_context(|| format!("第 {} 段配音设置错误", i + 1))?;
        let voice = match &provider {
            Provider::LocalCpu(_) => config["aaSpeaker"]
                .as_u64()
                .filter(|n| *n <= 173)
                .map_or(local_voice, |v| v as u32),
            Provider::Http => st(config, "voiceId").parse().unwrap_or(http_voice),
            _ => 0,
        };
        let body = json!({"text":text,"voiceType":voice,"speed":n(b,"speed",n(config,"speed",1.)),"volume":n(config,"volume",0.),"codec":"mp3"});
        let line = (i, voice, body);
        if let Some(group) = groups.iter_mut().find(|g| g.provider == provider) {
            group.lines.push(line);
        } else {
            groups.push(SpeechGroup {
                provider,
                lines: vec![line],
            });
        }
    }
    ensure!(!groups.is_empty(), "没有需要合成的台词");
    Ok(groups)
}
pub(crate) fn synthesize(
    paths: (&Path, &Path),
    before: V,
    mut groups: Vec<SpeechGroup>,
    endpoint: String,
) -> Result<Vec<(V, V)>> {
    let (path, root) = paths;
    let mut after = before.clone();
    // Validate and finish local inference before any potentially billable requests.
    groups.sort_by_key(|g| !matches!(g.provider, Provider::LocalCpu(_)));
    for SpeechGroup {
        provider,
        lines: jobs,
    } in groups
    {
        let (lines, requests): (Vec<_>, Vec<_>) =
            jobs.into_iter().map(|(i, v, b)| ((i, v), b)).unzip();
        let mut lines = lines.into_iter();
        let api = if let Provider::Approved(p) = &provider {
            Some((p.voice.clone(), p.model.clone()))
        } else {
            None
        };
        let local = if let crate::ai::Provider::LocalCpu(repo) = &provider {
            Some(repo.clone())
        } else {
            None
        };
        crate::ai::synth(provider, endpoint.clone(), requests, |tag, bytes| {
            ensure!(tag == 1, "语音响应类型异常");
            let (i, voice) = lines.next().context("语音响应过多")?;
            let ext = if bytes.starts_with(b"RIFF") {
                "wav"
            } else {
                "mp3"
            };
            let url = write_asset(&root.join("project.aaproj"), bytes, ext)?;
            let (ms, keys) = record_timing(root, &url)?;
            let cfg = &mut after["script"][i]["ttsConfig"];
            if !cfg.is_object() {
                *cfg = json!({});
            }
            cfg["aaLipKeys"] = keys;
            cfg["aaLipThreshold"] = json!(0.08);
            cfg["aaLipHold"] = json!(2);
            cfg["audioPath"] = json!(url);
            cfg["duration"] = json!(ms);
            if let Some((id, model)) = &api {
                cfg["voiceId"] = json!(id);
                cfg["aaApiModel"] = json!(model);
            } else {
                cfg["voiceId"] = json!(voice.to_string());
                cfg.as_object_mut().unwrap().remove("aaApiModel");
            }
            if let Some(repo) = &local {
                cfg["aaLocalModel"] = json!(repo);
            } else {
                cfg.as_object_mut().unwrap().remove("aaLocalModel");
            }
            Ok(())
        })?;
        ensure!(lines.next().is_none(), "语音响应不完整");
    }
    ensure!(before != after, "没有需要合成的台词");
    let change = vec![(before, after)];
    commit_media(path, &change, Some(root))?;
    Ok(change)
}
pub fn write_asset(project: &Path, bytes: &[u8], ext: &str) -> Result<String> {
    ensure!(
        ext.chars().all(|v| v.is_ascii_alphanumeric()),
        "文件后缀无效"
    );
    let root = project.parent().context("缺少工程目录")?.canonicalize()?;
    let dir = root.join("assets");
    fs::create_dir_all(&dir)?;
    ensure!(dir.canonicalize()?.starts_with(&root), "素材目录越界");
    let url = format!("assets/{}.{ext}", uid());
    File::create_new(root.join(&url))?.write_all(bytes)?;
    Ok(url)
}

#[test]
fn resumed_audio_uses_original_position() -> Result<()> {
    let root = std::env::temp_dir();
    let file = format!("aa-{}.wav", uid());
    let mut wav = b"RIFF".to_vec();
    wav.extend(4836u32.to_le_bytes());
    wav.extend(b"WAVEfmt ");
    for n in [16u32, 65537, 8000, 16000, 1048578] {
        wav.extend(n.to_le_bytes());
    }
    wav.extend(b"data");
    wav.extend(4800u32.to_le_bytes());
    for i in 0..2400i16 {
        wav.extend((i * 10).to_le_bytes())
    }
    fs::write(root.join(&file), wav)?;
    let p = json!({"assets":{"sounds":[{"id":"snd","url":file}]}});
    let s = json!({"setup":{"objects":[{"type":"audio","refId":"snd","id":"sound","playbackState":"play"}]},"script":[
        {"type":"action","duration":100},
        {"type":"action","duration":100,"actions":[{"target":"sound","type":"set_audio","params":{"action":"pause"}}]},
        {"type":"action","duration":100,"actions":[{"target":"sound","type":"set_audio","params":{"action":"resume"}}]}
    ]});
    let result = Mix::episode(&root, &p, &json!({"scenes":[s]}));
    fs::remove_file(root.join(file))?;
    let mix = result?;
    assert_eq!(mix.sample(0.15), [0., 0.]);
    assert!((mix.sample(0.25)[0] - 12000. / 32768.).abs() < 0.002);
    assert_eq!(mix.1.len(), 1);
    Ok(())
}

// Keep project coordinates and temporal effects in their native space.
pub fn fit_frame(
    data: Vec<u8>,
    (sw, sh): (u32, u32),
    (w, h): (u32, u32),
    fit: Fit,
) -> Result<Vec<u8>> {
    if (sw, sh) == (w, h) {
        return Ok(data);
    }
    let src = image::RgbaImage::from_raw(sw, sh, data).context("渲染尺寸错误")?;
    let cover = |width, height| {
        let cw = sw.min(((sh as u64 * w as u64 / h as u64) as u32).max(1));
        let ch = sh.min(((sw as u64 * h as u64 / w as u64) as u32).max(1));
        let crop = image::imageops::crop_imm(&src, (sw - cw) / 2, (sh - ch) / 2, cw, ch);
        image::imageops::resize(&*crop, width, height, image::imageops::FilterType::Triangle)
    };
    if fit == Fit::Crop {
        return Ok(cover(w, h).into_raw());
    }
    let scale = (w as f64 / sw as f64).min(h as f64 / sh as f64);
    let dw = ((sw as f64 * scale).round() as u32).max(1);
    let dh = ((sh as f64 * scale).round() as u32).max(1);
    let resized = image::imageops::resize(&src, dw, dh, image::imageops::FilterType::Triangle);
    if (dw, dh) == (w, h) {
        return Ok(resized.into_raw());
    }
    let mut out = if fit == Fit::Blur {
        let ratio = 96. / w.max(h) as f32;
        let bg = cover(
            ((w as f32 * ratio) as u32).max(1),
            ((h as f32 * ratio) as u32).max(1),
        );
        image::imageops::resize(
            &image::imageops::blur(&bg, 4.),
            w,
            h,
            image::imageops::FilterType::Triangle,
        )
    } else {
        image::RgbaImage::from_pixel(w, h, image::Rgba([0, 0, 0, 255]))
    };
    image::imageops::replace(
        &mut out,
        &resized,
        ((w - dw) / 2).into(),
        ((h - dh) / 2).into(),
    );
    Ok(out.into_raw())
}
#[test]
fn portrait_padding() {
    let pixels = fit_frame(vec![255; 32], (4, 2), (4, 6), Fit::Pad).unwrap();
    assert_eq!(&pixels[..4], &[0, 0, 0, 255]);
    assert_eq!(&pixels[32..64], &[255; 32]);
}

#[test]
fn framing_modes() {
    for mode in [Fit::Crop, Fit::Blur] {
        let pixels = fit_frame(vec![255; 32], (4, 2), (4, 6), mode).unwrap();
        assert_eq!(pixels.len(), 96);
        assert!(pixels.iter().all(|v| *v > 250));
    }
}

// Recompose after cropping/padding to avoid including captions in blurred backgrounds.
#[derive(Default)]
struct SubtitleOverlay {
    key: V,
    bitmap: image::RgbaImage,
}
impl SubtitleOverlay {
    fn paint(&mut self, frame: &mut image::RgbaImage, raw: &V, text: &str) {
        let (w, h) = frame.dimensions();
        let (style, dw, dh, y) = subtitles::layout(raw, text, w, h);
        let x = n(&style, "_center", 0.);
        if self.key != style {
            let img = crate::render::text_image(&style, text);
            self.bitmap = image::imageops::resize(
                &img,
                (img.width() as f32 * w as f32 / dw).round() as u32,
                (img.height() as f32 * h as f32 / dh).round() as u32,
                image::imageops::FilterType::Triangle,
            );
            self.key = style;
        }
        image::imageops::overlay(
            frame,
            &self.bitmap,
            ((0.5 + x) * w as f32 - self.bitmap.width() as f32 / 2.).round() as i64,
            ((0.5 + y) * h as f32 - self.bitmap.height() as f32 / 2.).round() as i64,
        );
    }
}
