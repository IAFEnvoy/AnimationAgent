use super::Profile;
use crate::{
    document::Document,
    editor::uid,
    media,
    project::cast::{bind, speaker_actor},
    timeline::{arr, duration, st},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value as V, json};
use std::path::PathBuf;

#[derive(Default)]
pub(super) struct Source {
    pub text: String,
    pub(super) marks: V,
    pcm: Vec<f32>,
    rate: u32,
    ms: u64,
}
#[derive(Default)]
pub(super) struct Editor {
    pub source: Option<Source>,
    preview: Option<Preview>,
    dialogue: bool,
    highlight: bool,
    page: usize,
}
struct Preview {
    text: String,
    lines: Vec<Line>,
    exact: bool,
    path: PathBuf,
    scene: V,
}
struct Line {
    text: String,
    marks: Vec<Mark>,
}
#[derive(Clone, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Mark {
    text: String,
    start_ms: u64,
    end_ms: u64,
}

pub(super) fn recognize(p: Profile, url: String, file: Option<PathBuf>) -> Result<Source> {
    // Use a single immutable snapshot for recognition and playback.
    let wav = if let Some(path) = file {
        ensure!(path.metadata()?.len() <= 7_000_000, "WAV 超过 7 MB");
        let tmp = tempfile::Builder::new().suffix(".wav").tempfile()?;
        std::fs::copy(path, tmp.path())?;
        Some(tmp)
    } else {
        None
    };
    let out = p.transcribe(url, wav.as_ref().map(|f| f.path().to_owned()))?;
    let mut src = Source {
        text: st(&out, "text").into(),
        marks: out["characters"].clone(),
        ms: out["durationMs"].as_u64().unwrap_or_default(),
        ..Default::default()
    };
    if let Some(file) = wav {
        let (samples, rate) = media::decode(file.path())?;
        src.ms = (samples.len() as f64 * 500. / rate).round() as u64;
        src.rate = rate as u32;
        src.pcm = samples;
    } else if src.ms == 0 {
        src.ms = arr(&out, "characters")
            .last()
            .and_then(|v| v["endMs"].as_u64())
            .unwrap_or(0);
    }
    Ok(src)
}
pub(super) fn local_source(pcm: Vec<f32>, rate: u32, out: V, reference: String) -> Result<Source> {
    ensure!(
        rate >= 8000 && !pcm.is_empty() && pcm.len() % 2 == 0,
        "本地录音格式无效"
    );
    let mut src = Source {
        text: if reference.is_empty() {
            st(&out, "text").into()
        } else {
            reference
        },
        marks: out["characters"].clone(),
        ms: (pcm.len() as u64 * 500) / rate as u64,
        pcm,
        rate,
    };
    ensure!(src.marks.is_array(), "缺少逐字结果");
    let mut marks: Vec<Mark> =
        serde_json::from_value(src.marks.clone()).context("逐字时间戳格式错误")?;
    validate_marks(&marks, src.ms)?;
    calibrate_local(&mut marks, &envelope(&src.pcm, rate));
    src.marks = json!(marks);
    split(&src, &src.text)?;
    Ok(src)
}
pub(super) fn spoken(c: char) -> bool {
    !crate::timeline::subtitles::separator(c)
        && !c.is_whitespace()
        && !"，,。.!！?？、；;：:…—“”‘’（）()《》\"".contains(c)
}
fn estimate(src: &Source, chars: &[char]) -> Result<Vec<Mark>> {
    let spans = if src.pcm.is_empty() {
        vec![(0, src.ms)]
    } else {
        let timing = media::timing(&src.pcm, src.rate as f64, "");
        arr(&timing, "speechSegments")
            .iter()
            .filter_map(|s| {
                let start = s["startMs"].as_u64()?;
                let end = s["endMs"].as_u64()?.min(src.ms);
                (start < end).then_some((start, end))
            })
            .collect()
    };
    let total: u64 = spans.iter().map(|(a, b)| b - a).sum();
    let n = chars.len() as u64;
    ensure!(total >= n, "有效语音不足，请检查录音或时间");
    let mut offset = 0;
    let mut j = 0;
    let mut marks = Vec::new();
    for (i, &c) in chars.iter().enumerate() {
        let a = total * i as u64 / n;
        let b = total * (i as u64 + 1) / n;
        let previous_span = j;
        while a >= offset + spans[j].1 - spans[j].0 {
            offset += spans[j].1 - spans[j].0;
            j += 1;
        }
        let (lo, hi) = spans[j];
        marks.push(Mark {
            text: c.to_string(),
            // A mark clipped at the previous pause leaves this span's onset free.
            start_ms: if j == previous_span {
                lo + a - offset
            } else {
                lo
            },
            end_ms: (lo + b - offset).min(hi),
        });
    }
    if src.rate > 0 && !src.pcm.is_empty() {
        refine(&mut marks, &envelope(&src.pcm, src.rate), 150);
    }
    Ok(marks)
}
const ENERGY_MS: u64 = 5;

fn envelope(pcm: &[f32], rate: u32) -> Vec<f32> {
    let frames = (pcm.len() / 2) as u64;
    let sample_at = |i: u64| (i * u64::from(rate) / 200).min(frames) as usize * 2;
    (0..(frames * 200).div_ceil(u64::from(rate)))
        .map(|i| {
            let slice = &pcm[sample_at(i)..sample_at(i + 1)];
            slice.iter().map(|v| v * v).sum::<f32>() / slice.len() as f32
        })
        .collect()
}

// Keep the model's character order and centres when trimming padding into silence.
fn calibrate_local(marks: &mut [Mark], power: &[f32]) {
    let quiet = 0.0001_f32.min(power.iter().copied().fold(0.0, f32::max) * 0.0025);
    let mut pauses = Vec::new();
    let mut start = None;
    for (i, p) in power.iter().copied().chain([f32::INFINITY]).enumerate() {
        let ms = i as u64 * ENERGY_MS;
        if p < quiet {
            start.get_or_insert(ms);
        } else if let Some(from) = start.take()
            && ms - from >= 100
        {
            pauses.push((from, ms));
        }
    }
    let mut first = 0;
    for mark in &mut *marks {
        first += pauses[first..].partition_point(|&(_, end)| end <= mark.start_ms);
        let center = mark.start_ms + (mark.end_ms - mark.start_ms) / 2;
        for &(start, end) in &pauses[first..] {
            if start >= mark.end_ms {
                break;
            }
            if start <= mark.start_ms && end <= center && end - mark.start_ms <= 85 {
                mark.start_ms = end;
            }
            if start > center && mark.end_ms <= end && mark.end_ms - start <= 85 {
                mark.end_ms = start;
                break;
            }
        }
    }
    refine(marks, power, 30);
}

// Move shared boundaries toward low-energy transitions within each pair.
fn refine(marks: &mut [Mark], power: &[f32], max_radius: u64) {
    for i in 1..marks.len() {
        let at = marks[i].start_ms;
        if marks[i - 1].end_ms != at {
            continue;
        }
        let radius =
            ((at - marks[i - 1].start_ms).min(marks[i].end_ms - at) * 2 / 5).min(max_radius);
        if radius < 10 {
            continue;
        }
        let energy = |ms: u64| power.get((ms / ENERGY_MS) as usize).copied().unwrap_or(1.);
        let baseline = energy(at);
        let mut best = (at, baseline);
        let lo = (at - radius).next_multiple_of(ENERGY_MS);
        for t in (lo..=at + radius).step_by(ENERGY_MS as usize) {
            let cost =
                energy(t) + baseline * 0.25 * (t.abs_diff(at) as f32 / radius as f32).powi(2);
            if cost < best.1 {
                best = (t, cost);
            }
        }
        marks[i - 1].end_ms = best.0;
        marks[i].start_ms = best.0;
    }
}
fn split(src: &Source, text: &str) -> Result<(Vec<Line>, bool)> {
    ensure!(
        (1..=3_600_000).contains(&src.ms),
        "请填写有效录音时长（最多一小时）"
    );
    let chars: Vec<_> = text.chars().filter(|&c| spoken(c)).collect();
    ensure!(
        !chars.is_empty() && chars.len() <= 10000,
        "需要 1–10000 个有效字"
    );
    let exact = !src.marks.is_null();
    let marks: Vec<Mark> = if exact {
        serde_json::from_value(src.marks.clone()).context("逐字时间戳格式错误")?
    } else {
        estimate(src, &chars)?
    };
    ensure!(
        marks.len() == chars.len()
            && marks
                .iter()
                .zip(chars)
                .all(|(m, c)| m.text == c.to_string()),
        "逐字时间戳与台词不符，请重新导入或切换为估算"
    );
    let mut lines = vec![];
    let mut line = Line {
        text: String::new(),
        marks: vec![],
    };
    let mut it = marks.into_iter();
    let mut stop = false;
    let mut text = text.trim().chars().peekable();
    while let Some(c) = text.next() {
        if crate::timeline::subtitles::separator(c) {
            stop = true;
            continue;
        }
        if spoken(c) {
            let mark = it.next().unwrap();
            if !line.marks.is_empty()
                && (stop
                    || line.marks.len() >= 32
                    || line
                        .marks
                        .last()
                        .is_some_and(|m| mark.start_ms.saturating_sub(m.end_ms) >= 500))
            {
                lines.push(line);
                line = Line {
                    text: String::new(),
                    marks: vec![],
                };
            }
            line.marks.push(mark);
            stop = false;
        } else if "。.!！?？；;".contains(c) {
            let decimal = c == '.'
                && line.text.ends_with(|c: char| c.is_ascii_digit())
                && text.peek().is_some_and(char::is_ascii_digit);
            stop |= !decimal;
        }
        line.text.push(c);
    }
    lines.push(line);
    validate(&lines, src.ms)?;
    Ok((lines, exact))
}
fn validate(lines: &[Line], ms: u64) -> Result<()> {
    ensure!(
        !lines.is_empty() && lines.len() <= 500,
        "请分批导入，最多 500 句"
    );
    validate_marks(lines.iter().flat_map(|l| &l.marks), ms)
}
fn validate_marks<'a>(marks: impl IntoIterator<Item = &'a Mark>, ms: u64) -> Result<()> {
    let mut last = 0;
    for m in marks {
        ensure!(
            last <= m.start_ms && m.start_ms < m.end_ms && m.end_ms <= ms,
            "「{}」时间重叠、倒序或超出录音",
            m.text
        );
        last = m.end_ms;
    }
    Ok(())
}
pub(super) fn wave(samples: &[f32], rate: u32) -> Vec<u8> {
    let len = samples.len() as u32 * 2;
    let mut out = b"RIFF".to_vec();
    out.extend((36 + len).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend([1, 0, 2, 0]);
    out.extend(rate.to_le_bytes());
    out.extend((rate * 4).to_le_bytes());
    out.extend([4, 0, 16, 0]);
    out.extend(b"data");
    out.extend(len.to_le_bytes());
    for s in samples {
        out.extend(((s.clamp(-1., 1.) * 32767.).round() as i16).to_le_bytes());
    }
    out
}
fn append(
    doc: &mut Document,
    src: &Source,
    p: &Preview,
    dialogue: bool,
    highlight: bool,
) -> Result<()> {
    ensure!(
        doc.path == p.path && doc.scene()["id"] == p.scene,
        "场景已切换，请重新预览"
    );
    ensure!(!dialogue || doc.selected().is_some(), "请先选择说话对象");
    validate(&p.lines, src.ms)?;
    doc.save()?;
    let mut blocks = vec![];
    let mut from = 0;
    for (i, line) in p.lines.iter().enumerate() {
        let to = p.lines.get(i + 1).map_or(src.ms, |l| l.marks[0].start_ms);
        let mut marks = line.marks.clone();
        for m in &mut marks {
            m.start_ms -= from;
            m.end_ms -= from;
        }
        let mut config = json!({"duration":to-from,"aaCharacters":marks,"aaHighlight":highlight,"aaAlignment":if p.exact{"provided"}else{"estimated"}});
        if !src.pcm.is_empty() {
            let pos = |ms: u64| ((ms * src.rate as u64 + 500) / 1000) as usize * 2;
            let end = if to == src.ms { src.pcm.len() } else { pos(to) };
            let samples = src.pcm.get(pos(from)..end).context("录音分段越界")?;
            let url = media::write_asset(&doc.asset_path(), &wave(samples, src.rate), "wav")?;
            let (_, keys) = media::record_timing(doc.root(), &url)?;
            config["audioPath"] = json!(url);
            config["aaLipKeys"] = keys;
        }
        config["aaAlignedCues"] = json!([{"text":line.text,"startMs":marks[0].start_ms,"endMs":marks.last().unwrap().end_ms}]);
        let mut b = json!({"type":if dialogue{"dialogue"}else{"narration"},"id":uid(),"text":line.text,"actions":[],"ttsConfig":config});
        if dialogue {
            b["instanceId"] = json!(doc.object);
            let actor = speaker_actor(doc.scene(), &b).to_owned();
            bind(&mut b, &actor, &doc.object);
        }
        blocks.push(b);
        from = to;
    }
    let script = doc.scene_mut()["script"]
        .as_array_mut()
        .context("缺少剧本")?;
    let idx = script.len();
    script.extend(blocks);
    if let Err(e) = doc.save() {
        doc.scene_mut()["script"]
            .as_array_mut()
            .unwrap()
            .truncate(idx);
        return Err(e);
    }
    doc.block = idx;
    Ok(())
}
impl Editor {
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        doc: &mut Document,
        text: &mut String,
        msg: &mut String,
        idle: bool,
    ) {
        if !idle {
            return;
        }
        if self.source.is_some() && ui.button("清除本次录音与预览").clicked() {
            *self = Self::default();
            text.clear();
            return;
        }
        if ui.button("导入逐字时间戳 JSON…").clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("逐字时间戳", &["json"])
                .pick_file()
        {
            let read = || -> Result<V> {
                ensure!(path.metadata()?.len() < 4_000_000, "文件过大");
                let v: V = serde_json::from_slice(&std::fs::read(&path)?)?;
                ensure!(v["characters"].is_array(), "缺少 characters");
                Ok(v)
            };
            match read() {
                Err(e) => *msg = e.to_string(),
                Ok(v) => {
                    let src = self.source.get_or_insert_with(Default::default);
                    if src.pcm.is_empty() {
                        src.ms = v["durationMs"].as_u64().unwrap_or(0);
                        *text = st(&v, "text").into();
                    }
                    src.marks = v["characters"].clone();
                    self.preview = None;
                }
            }
        }
        let Some(src) = &mut self.source else {
            ui.weak("提交转写后可预览分句，或导入含 text、durationMs 和 characters 的 JSON。");
            return;
        };
        if src.pcm.is_empty() {
            ui.weak("仅追加文本和字幕，不下载音频");
            if ui
                .add(
                    egui::DragValue::new(&mut src.ms)
                        .prefix("时长 ")
                        .suffix(" ms")
                        .range(0..=3600000),
                )
                .changed()
            {
                self.preview = None;
            }
        } else {
            ui.label(format!("随台词导入录音 · {} ms", src.ms));
        }
        if !src.marks.is_null() && ui.button("移除时间戳，改为估算").clicked() {
            src.marks = V::Null;
            self.preview = None;
        }
        if ui.button("预览分句与逐字时间").clicked() {
            self.preview = None;
            match split(src, text) {
                Ok((lines, exact)) => {
                    self.page = 0;
                    self.preview = Some(Preview {
                        text: text.clone(),
                        lines,
                        exact,
                        path: doc.path.clone(),
                        scene: doc.scene()["id"].clone(),
                    });
                    msg.clear();
                }
                Err(e) => *msg = e.to_string(),
            }
        }
        if self.preview.as_ref().is_some_and(|p| p.text != *text) {
            self.preview = None;
        }
        let Some(p) = &mut self.preview else {
            return;
        };
        ui.weak(if p.exact {
            "外部逐字时间戳 · 可校正（毫秒）"
        } else {
            "估算时间 · 非精确识别，可手动校正（毫秒）"
        });
        ui.horizontal(|ui| {
            if ui
                .add_enabled(self.page > 0, egui::Button::new("上一句"))
                .clicked()
            {
                self.page -= 1;
            }
            ui.label(format!("{} / {}", self.page + 1, p.lines.len()));
            if ui
                .add_enabled(self.page + 1 < p.lines.len(), egui::Button::new("下一句"))
                .clicked()
            {
                self.page += 1;
            }
        });
        let line = &mut p.lines[self.page];
        ui.label(&line.text);
        ui.push_id(self.page, |ui| {
            for m in &mut line.marks {
                ui.horizontal(|ui| {
                    ui.label(&m.text);
                    ui.add(egui::DragValue::new(&mut m.start_ms).range(0..=src.ms));
                    ui.label("–");
                    ui.add(egui::DragValue::new(&mut m.end_ms).range(0..=src.ms));
                });
            }
        });
        ui.checkbox(&mut self.highlight, "逐字高亮");
        ui.checkbox(&mut self.dialogue, "作为选中对象对白（默认旁白）");
        let offset = arr(doc.scene(), "script").iter().map(duration).sum::<f32>();
        ui.label(format!(
            "{} · 从 {:.3} 秒追加",
            st(doc.scene(), "title"),
            offset / 1000.
        ));
        if ui.button("确认追加台词和字幕").clicked() {
            match append(doc, src, p, self.dialogue, self.highlight) {
                Ok(()) => {
                    *msg = format!("已追加 {} 句，可撤销", p.lines.len());
                    self.preview = None;
                }
                Err(e) => *msg = format!("{e:#}"),
            }
        }
    }
}
pub(in crate::desktop) fn align_block(
    b: &mut V,
    root: &std::path::Path,
    provided: Option<PathBuf>,
) -> Result<()> {
    ensure!(
        !b["aaSubtitleCues"].is_array(),
        "请先确认并清除手动字幕，避免覆盖"
    );
    let mut src = Source {
        ms: duration(b).round() as u64,
        ..Default::default()
    };
    if let Some(path) = provided {
        ensure!(path.metadata()?.len() < 4_000_000, "文件过大");
        let data: V = serde_json::from_slice(&std::fs::read(path)?)?;
        ensure!(data["characters"].is_array(), "缺少 characters");
        src.marks = data["characters"].clone();
    } else {
        let path = crate::render::resolve(root, st(&b["ttsConfig"], "audioPath"))?;
        ensure!(src.ms <= 300_000, "请将录音拆分到 5 分钟以内");
        let (pcm, rate) = media::decode(&path)?;
        src.pcm = pcm;
        src.rate = rate as u32;
    }
    let (lines, exact) = split(&src, st(b, "text"))?;
    let cues:Vec<_>=lines.iter().map(|l|json!({"text":l.text,"startMs":l.marks[0].start_ms,"endMs":l.marks.last().unwrap().end_ms})).collect();
    let marks: Vec<_> = lines.into_iter().flat_map(|l| l.marks).collect();
    b["ttsConfig"]["aaCharacters"] = json!(marks);
    b["ttsConfig"]["aaHighlight"] = json!(true);
    b["ttsConfig"]["aaAlignment"] = json!(if exact { "provided" } else { "estimated" });
    b["ttsConfig"]["aaAlignedCues"] = json!(cues);
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        editor,
        timeline::{action_times, subtitles},
    };
    #[test]
    fn recording_roundtrip() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("录音.aaproj");
        editor::create(&file)?;
        let mut doc = Document::open(&file)?;
        doc.scene_mut()["script"] =
            json!([{"type":"narration","id":"old","text":"原文","actions":[]}]);
        let mut pcm = vec![0.3; 32000];
        pcm[9600..19200].fill(0.);
        let src = Source {
            pcm,
            rate: 16000,
            ms: 1000,
            ..Default::default()
        };
        let text = "好好。好！";
        let (lines, exact) = split(&src, text)?;
        assert!(!exact);
        assert_eq!(lines.len(), 2);
        let p = Preview {
            text: text.into(),
            lines,
            exact,
            path: doc.path.clone(),
            scene: doc.scene()["id"].clone(),
        };
        append(&mut doc, &src, &p, false, true)?;
        let reopened = Document::open(&file)?;
        let scene = reopened.scene();
        let blocks = arr(scene, "script");
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0]["text"], "原文");
        assert_eq!(duration(&blocks[1]) + duration(&blocks[2]), 1000.);
        assert_eq!(duration(&blocks[1]), 600.);
        assert_eq!(blocks[2]["ttsConfig"]["aaCharacters"][0]["startMs"], 0);
        assert_eq!(subtitles::highlight(&blocks[2], "好！", 0.), Some(0));
        let first = &blocks[1]["ttsConfig"];
        let timing = crate::render::resolve(reopened.root(), st(first, "audioPath"))?
            .with_extension("timing.json");
        let timing: V = serde_json::from_slice(&std::fs::read(timing)?)?;
        assert_eq!(timing["audioDurationMs"], 600);
        assert_eq!(timing["speechSegments"][0]["endMs"], 300);
        let rest = arr(first, "aaLipKeys").last().unwrap();
        assert_eq!(rest[1], "rest");
        assert!(rest[0].as_u64().is_some_and(|ms| (300..=340).contains(&ms)));
        assert!(subtitles::srt(dir.path(), scene).contains("好好。"));
        doc.history(false)?;
        assert_eq!(arr(doc.scene(), "script").len(), 1);
        doc.history(true)?;
        assert_eq!(arr(doc.scene(), "script").len(), 3);
        Ok(())
    }
    #[test]
    fn repeated_lines_keep_independent_highlights() -> Result<()> {
        let mut b = json!({"type":"narration","text":"你。你。","ttsConfig":{"duration":1200,"audioPath":"assets/voice.wav"}});
        let f = tempfile::NamedTempFile::new()?;
        std::fs::write(
            f.path(),
            serde_json::to_vec(
                &json!({"characters":[{"text":"你","startMs":50,"endMs":200},{"text":"你","startMs":900,"endMs":1150}]}),
            )?,
        )?;
        align_block(&mut b, std::path::Path::new("."), Some(f.path().to_owned()))?;
        assert_eq!(subtitles::at(&b, &V::Null, 450.), "");
        assert_eq!(subtitles::highlight(&b, "你。", 950.), Some(0));
        b["aaSubtitleCues"] = json!([]);
        assert!(align_block(&mut b, std::path::Path::new("."), Some(f.path().to_owned())).is_err());
        assert_eq!(subtitles::at(&b, &V::Null, 950.), "");
        Ok(())
    }
    #[test]
    fn precise_marks() -> Result<()> {
        let mut src = Source {
            ms: 2000,
            marks: json!([{"text":"好","startMs":20,"endMs":160},{"text":"好","startMs":500,"endMs":880}]),
            ..Default::default()
        };
        let (lines, exact) = split(&src, "好好。")?;
        assert!(exact);
        assert_eq!(lines.len(), 1);
        let block = json!({"text":"好好。","ttsConfig":{"duration":2000,"aaCharacters":src.marks,"aaHighlight":true}});
        assert_eq!(subtitles::highlight(&block, "好好。", 160.), None);
        assert_eq!(subtitles::highlight(&block, "好好。", 500.), Some(3));
        assert_eq!(action_times(&block, &json!({"aaCharacter":1})).0, 500.);
        assert!(split(&src, "不好").is_err());
        src.marks[1]["startMs"] = json!(110);
        assert!(split(&src, "好好").is_err());
        Ok(())
    }
    #[test]
    fn long_line_and_pauses() -> Result<()> {
        let mut pcm = vec![0.25; 32000];
        pcm[8000..24000].fill(0.);
        let src = Source {
            ms: 1000,
            rate: 16000,
            pcm,
            ..Default::default()
        };
        let (lines, _) = split(&src, &"哈".repeat(100))?;
        assert_eq!(lines.iter().map(|l| l.marks.len()).sum::<usize>(), 100);
        assert!(
            lines.iter().all(|l| l.marks.len() <= 32
                && l.marks.iter().all(|m| m.end_ms <= 250 || m.start_ms >= 750))
        );
        Ok(())
    }

    #[test]
    fn mixed_exact_marks_keep_decimals_and_split_at_sentence_end() -> Result<()> {
        let text = "温度 3.14。OK！";
        let marks: Vec<_> = "温度314OK"
            .chars()
            .enumerate()
            .map(|(i, c)| json!({"text":c,"startMs":i*100,"endMs":i*100+80}))
            .collect();
        let src = Source {
            ms: 1000,
            marks: json!(marks),
            ..Default::default()
        };
        let (lines, exact) = split(&src, text)?;
        assert!(exact);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "温度 3.14。");
        assert_eq!(lines[0].marks.last().unwrap().end_ms, 480);
        assert_eq!(lines[1].text, "OK！");
        assert_eq!(lines[1].marks[0].start_ms, 500);
        Ok(())
    }

    #[test]
    fn local_marks_trim_pause_padding_and_calibrate_a_joined_boundary() -> Result<()> {
        let rate = 44_100;
        let mut pcm = vec![0.; rate as usize * 2];
        let mut set = |a: usize, b: usize, value: f32| {
            let i = |ms| ms * rate as usize / 1000 * 2;
            // Speech can be present in only one channel.
            for frame in pcm[i(a)..i(b)].chunks_exact_mut(2) {
                frame[1] = value;
            }
        };
        set(150, 395, 0.3);
        set(395, 405, 0.015);
        set(405, 560, 0.45);
        set(730, 890, 0.25);
        let text = "好好，A。";
        let out = json!({"characters":[
            {"text":"好","startMs":100,"endMs":420},
            {"text":"好","startMs":420,"endMs":610},
            {"text":"A","startMs":680,"endMs":940}
        ]});
        let src = local_source(pcm, rate, out.clone(), text.into())?;
        let (lines, exact) = split(&src, text)?;
        assert!(exact);
        let marks = &lines[0].marks;
        assert_eq!(marks[0].start_ms, 150);
        assert!((395..405).contains(&marks[0].end_ms));
        assert_eq!(marks[1].start_ms, marks[0].end_ms);
        assert_eq!(marks[1].end_ms, 560);
        assert_eq!((marks[2].start_ms, marks[2].end_ms), (730, 890));

        let external = Source {
            marks: out["characters"].clone(),
            ..src
        };
        let (lines, _) = split(&external, text)?;
        assert_eq!(
            (lines[0].marks[0].start_ms, lines[0].marks[0].end_ms),
            (100, 420)
        );
        Ok(())
    }

    #[test]
    fn calibration_keeps_model_intervals_inside_long_pauses_if_no_edge_is_near() -> Result<()> {
        let mut power = vec![0.; 2000];
        power[1500..].fill(0.2);
        let mut marks: Vec<_> = (0..100)
            .map(|i| Mark {
                text: "哈".into(),
                start_ms: i * 75,
                end_ms: i * 75 + 20,
            })
            .collect();
        calibrate_local(&mut marks, &power);
        validate_marks(&marks, 10_000)?;
        assert!(
            marks
                .iter()
                .enumerate()
                .all(|(i, m)| m.start_ms == i as u64 * 75)
        );
        Ok(())
    }

    #[test]
    fn estimate_respects_shortened_clip_duration() -> Result<()> {
        let mut pcm = vec![0.3; 32000];
        pcm[6400..12800].fill(0.);
        let src = Source {
            pcm,
            rate: 16000,
            ms: 500,
            ..Default::default()
        };
        let (lines, exact) = split(&src, "中国你好")?;
        assert!(!exact);
        let marks = &lines[0].marks;
        assert_eq!(marks.len(), 4);
        assert_eq!(marks[2].end_ms, 200);
        assert_eq!(marks[3].start_ms, 400);
        assert_eq!(marks[3].end_ms, 500);
        Ok(())
    }
}
