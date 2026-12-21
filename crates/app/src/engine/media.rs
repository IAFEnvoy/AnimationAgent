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
#[path = "decoder.rs"]
mod decoder;
pub(crate) use decoder::{decode, stream_decode};
struct Clip {
    samples: Arc<[f32]>,
    offset: f64,
    rate: f64,
    start: f64,
    end: f64,
    gain: f32,
    repeat: bool,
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
#[derive(Default)]
pub struct Mix(
    Vec<Clip>,
    std::collections::HashMap<PathBuf, (Arc<[f32]>, f64)>,
);
impl Mix {
    fn add(&mut self, root: &Path, url: &str, start: f32, end: f32, o: &V) -> Result<()> {
        if url.is_empty() || end <= start {
            return Ok(());
        }
        let file = resolve(root, url)?;
        let (samples, rate) = if let Some(decoded) = self.1.get(&file) {
            decoded.clone()
        } else {
            let (pcm, rate) = decode(&file)?;
            let pair = (Arc::<[f32]>::from(pcm), rate);
            self.1.insert(file, pair.clone());
            pair
        };
        self.0.push(Clip {
            samples,
            offset: n(o, "_offsetMs", 0.) as f64 / 1000.,
            rate,
            start: start as f64 / 1000.,
            end: end as f64 / 1000.,
            gain: n(o, "volume", 1.),
            repeat: o["loop"] == true,
            fade_in: n(o, "fadeIn", 0.) as f64 / 1000.,
            fade_out: n(o, "fadeOut", 0.) as f64 / 1000.,
        });
        Ok(())
    }
    fn sample(&self, t: f64) -> [f32; 2] {
        let mut out = [0f32; 2];
        for clip in &self.0 {
            if t < clip.start || t >= clip.end {
                continue;
            }
            let x = t - clip.start + clip.offset;
            let mut idx = (x * clip.rate) as usize * 2;
            if clip.repeat {
                idx %= clip.samples.len()
            } else if idx >= clip.samples.len() {
                continue;
            }
            let mut gain = clip.gain;
            if clip.fade_in > 0. {
                gain *= (x / clip.fade_in).min(1.) as f32
            }
            if clip.fade_out > 0. {
                gain *= ((clip.end - t) / clip.fade_out).min(1.) as f32
            }
            for (i, channel) in out.iter_mut().enumerate() {
                *channel += clip.samples[idx + i] * gain;
            }
        }
        out.map(|x| x.clamp(-1., 1.))
    }
    fn scene(&mut self, root: &Path, p: &V, s: &V, offset: f32) -> Result<()> {
        let mut t = offset;
        for b in arr(s, "script") {
            let end = t + duration(b);
            self.add(
                root,
                st(&b["ttsConfig"], "audioPath"),
                t,
                end,
                &b["ttsConfig"],
            )?;
            t = end;
        }
        for o in arr(&s["setup"], "objects")
            .iter()
            .filter(|o| o["type"] == "audio")
        {
            let url = st(asset(p, o), "url");
            let mut config = o.clone();
            let mut start = if o["playbackState"] == "play" {
                Some(offset)
            } else {
                None
            };
            let mut at = offset;
            let mut cursor = 0f32;
            let mut paused = false;
            for b in arr(s, "script") {
                let mut events = arr(b, "actions")
                    .iter()
                    .filter(|a| a["target"] == o["id"] && a["type"] == "set_audio")
                    .collect::<Vec<_>>();
                events.sort_by_key(|a| n(a, "slotIndex", 0.) as usize);
                for a in events {
                    let when = at + action_times(b, a).0;
                    let action = st(&a["params"], "action");
                    if (action == "resume" && !paused) || (action == "pause" && start.is_none()) {
                        continue;
                    }
                    if let Some(prev) = start.take() {
                        config["_offsetMs"] = json!(cursor);
                        self.add(root, url, prev, when, &config)?;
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
                at += duration(b);
            }
            if let Some(prev) = start {
                config["_offsetMs"] = json!(cursor);
                self.add(root, url, prev, t, &config)?
            }
        }
        Ok(())
    }
    pub fn episode(root: &Path, p: &V, e: &V) -> Result<Self> {
        let mut mix = Self::default();
        let mut t = 0.;
        for s in arr(e, "scenes") {
            mix.scene(root, p, s, t)?;
            t += length(s)
        }
        for track in arr(e, "bgmTracks") {
            let Some(a) = arr(&p["assets"], "sounds")
                .iter()
                .chain(arr(&p["assets"], "musics"))
                .find(|a| a["id"] == track["assetId"])
            else {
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
            mix.add(
                root,
                st(a, "url"),
                boundary(&track["start"], false),
                boundary(&track["end"], true),
                &options,
            )?;
        }
        Ok(mix)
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
        let mut mix = Self::default();
        mix.scene(root, p, scene, 0.)?;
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
#[path = "encoder.rs"]
mod encoder;
pub use encoder::{Detection, Encoder, Fit, Preset, Quality, Settings, Speed};
pub fn export(
    root: &Path,
    p: &V,
    ep: &V,
    dest: &Path,
    progress: Arc<AtomicU32>,
    settings: Settings,
) -> Result<Encoder> {
    let choice = settings.encoder();
    let detected = settings.detected;
    let ext = settings.extension();
    ensure!(
        dest.extension()
            .is_some_and(|s| s.eq_ignore_ascii_case(ext))
            && !dest.exists(),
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
    let mut r = Renderer::headless(source.0, source.1)?;
    r.sequential_export();
    r.check_plugins(ep)?;
    let total = scenes.iter().map(length).sum::<f32>();
    let frames = (total * fps / 1000.).ceil() as u64;
    let mix = Mix::episode(root, p, ep)?;
    let audio = Scratch(std::env::temp_dir().join(format!("{}.pcm", uid())));
    let mut file = std::io::BufWriter::new(File::create_new(&audio.0)?);
    for i in 0..(total * 48.) as u64 {
        file.write_all(bytemuck::bytes_of(&mix.sample(i as f64 / 48000.)))?
    }
    file.flush()?;
    drop(file);
    drop(mix);
    let selected = if choice == Encoder::Auto {
        detected.unwrap_or_else(|| Detection::detect(w, h, fps).best())
    } else {
        choice
    };
    let mut codec = selected;
    let out = loop {
        let out = Scratch(dest.with_file_name(format!("{}.{ext}", uid())));
        let same_ratio = source.0 * h == source.1 * w;
        let pipe = if same_ratio { source } else { (w, h) };
        if !same_ratio {
            r.deferred_subtitle = Some((String::new(), V::Null));
        }
        let mut overlay = SubtitleOverlay::default();
        let mut cmd = encoder::command(pipe.0, pipe.1, fps)?;
        cmd.args(["-f", "f32le", "-ar", "48000", "-ac", "2", "-i"])
            .arg(&audio.0);
        if pipe != (w, h) {
            cmd.args(["-s:v", &format!("{w}x{h}")]);
        }
        codec.configure(
            &mut cmd,
            settings.quality.rate((w, h, fps)),
            settings.speed,
            settings.quality,
        );
        let mut child = cmd
            .args([
                "-c:a",
                "aac",
                "-b:a",
                &format!("{}k", settings.audio),
                "-movflags",
                "+faststart",
            ])
            .arg(&out.0)
            .stdin(Stdio::piped())
            .spawn()
            .context("未能启动 FFmpeg，请检查 tools 目录或 PATH")?;
        let mut input = child.stdin.take().unwrap();
        let result = (|| -> Result<()> {
            let mut index = 0;
            let mut start = 0.;
            for i in 0..frames {
                let ms = i as f32 * 1000. / fps;
                while index + 1 < scenes.len() && ms - start >= length(&scenes[index]) {
                    start += length(&scenes[index]);
                    index += 1;
                }
                r.draw_scene(root, p, &scenes[index], ms - start, false);
                ensure!(r.warning.is_empty(), "{}", r.warning);
                let pixels = fit_frame(r.pixels()?, source, pipe, settings.fit)?;
                if let Some((text, style)) =
                    r.deferred_subtitle.as_ref().filter(|s| !s.0.is_empty())
                {
                    let mut frame =
                        image::RgbaImage::from_raw(w, h, pixels).context("字幕画幅尺寸异常")?;
                    overlay.paint(&mut frame, style, text);
                    input.write_all(frame.as_raw())?;
                } else {
                    input.write_all(&pixels)?;
                }
                progress.store(((i + 1) * 100 / frames) as u32, Ordering::Relaxed);
            }
            Ok(())
        })();
        drop(input);
        let status = child.wait()?;
        if !status.success()
            && choice == Encoder::Auto
            && codec != Encoder::Cpu
            && (result.is_ok()
                || result.as_ref().is_err_and(|e| {
                    e.downcast_ref::<std::io::Error>()
                        .is_some_and(|e| e.kind() == std::io::ErrorKind::BrokenPipe)
                }))
        {
            progress.store(0, Ordering::Relaxed);
            codec = Encoder::Cpu;
            r = Renderer::headless(source.0, source.1)?;
            r.sequential_export();
            r.check_plugins(ep)?;
            continue;
        }
        if !status.success()
            && matches!(codec, Encoder::ProRes | Encoder::Hevc)
            && r.warning.is_empty()
        {
            bail!(
                "{} 编码失败，请检查 FFmpeg 是否支持该编码器和容器",
                codec.label()
            );
        }
        if !status.success() && codec != Encoder::Cpu && r.warning.is_empty() {
            bail!("{} 编码失败，请检查显卡驱动或改用 CPU", codec.label());
        }
        result?;
        ensure!(status.success(), "FFmpeg 编码失败");
        break out;
    };
    fs::hard_link(&out.0, dest).or_else(|_| -> std::io::Result<()> {
        let mut dest = File::create_new(dest)?;
        std::io::copy(&mut File::open(&out.0)?, &mut dest)?;
        Ok(())
    })?;
    Ok(codec)
}
use crate::ai::Provider;
pub(crate) struct SpeechGroup {
    pub provider: Provider,
    pub lines: Vec<(usize, u32, V)>,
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
        let config = if b["type"] == "narration" {
            &narrator["voice"]
        } else {
            let actor = crate::project::cast::speaker_actor(&before, b);
            actors
                .as_array()
                .and_then(|list| list.iter().find(|a| !actor.is_empty() && a["id"] == actor))
                .map(|a| &a["voice"])
                .unwrap_or(&V::Null)
        };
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
    let mut mix = Mix::default();
    let result = mix.scene(&root, &p, &s, 0.);
    fs::remove_file(root.join(file))?;
    result?;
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
            ((w - self.bitmap.width()) / 2) as i64,
            ((0.5 + y) * h as f32 - self.bitmap.height() as f32 / 2.).round() as i64,
        );
    }
}
