//! Detect percussive onsets from streaming stereo PCM, without retaining the audio.
use super::*;
use std::sync::Mutex;

const KEY: &str = "aaBeatMarkersMs";

pub(super) fn markers(scene: &V, total: f32) -> impl Iterator<Item = f32> + '_ {
    arr(scene, KEY)
        .iter()
        .filter_map(|v| v.as_f64().map(|t| t as f32))
        .filter(move |t| (0.0..=total).contains(t))
}

#[derive(Clone, Debug, PartialEq)]
struct Source {
    url: String,
    start: f32,
    from: f32,
    to: f32,
    speed: f32,
    reverse: bool,
    total: f32,
}

impl Source {
    fn selected(doc: &Document) -> Option<Self> {
        let total = length(doc.scene());
        if let Some(i) = doc.selected() {
            let obj = &doc.objs()[i];
            let a = asset(&doc.p, obj);
            if a["type"] == "video" {
                let c = VideoClip::read(obj, a);
                return Some(Self {
                    url: st(a, "url").into(),
                    start: c.start_ms,
                    from: c.source_in_ms,
                    to: c.source_out_ms,
                    speed: c.playback_rate,
                    reverse: c.reverse,
                    total,
                });
            }
        }
        let blocks = arr(doc.scene(), "script");
        let b = blocks.get(doc.block)?;
        let cfg = &b["ttsConfig"];
        let from = cfg["_offsetMs"]
            .as_f64()
            .or_else(|| b["_offsetMs"].as_f64())
            .unwrap_or_default() as f32;
        Some(Self {
            url: cfg["audioPath"].as_str()?.into(),
            start: blocks[..doc.block].iter().map(duration).sum(),
            from,
            to: from + duration(b),
            speed: 1.,
            reverse: false,
            total,
        })
    }

    fn map(&self, beats: &[f32]) -> Vec<f32> {
        let mut out = Vec::new();
        for &t in beats {
            if !(self.from..self.to).contains(&t) {
                continue;
            }
            let elapsed = if self.reverse {
                self.to - t
            } else {
                t - self.from
            };
            let ms = self.start + elapsed / self.speed;
            if (0.0..=self.total).contains(&ms) {
                out.push(ms);
            }
        }
        if self.reverse {
            out.reverse();
        }
        out
    }
}

#[derive(Default)]
struct Detector {
    rate: u32,
    frames: u64,
    count: u32,
    energy: f64,
    previous: f32,
    baseline: f32,
    beats: Vec<f32>,
}
impl Detector {
    fn push(&mut self, pcm: &[f32], rate: u32) -> Result<()> {
        ensure!(
            rate > 0 && (self.rate == 0 || rate == self.rate) && pcm.len() % 2 == 0,
            "音频格式或采样率异常"
        );
        self.rate = rate;
        let window = (rate / 100).max(1);
        for pair in pcm.chunks_exact(2) {
            let peak = pair[0].abs().max(pair[1].abs()).min(1.) as f64;
            self.energy += peak * peak;
            self.frames += 1;
            self.count += 1;
            if self.count == window {
                self.flush();
            }
        }
        Ok(())
    }
    fn flush(&mut self) {
        if self.count == 0 {
            return;
        }
        let rms = (self.energy / self.count as f64).sqrt() as f32;
        let ms = ((self.frames - self.count as u64) as f64 * 1000. / self.rate as f64) as f32;
        // Compare the attack with both the previous window and the slower local envelope.
        if rms > 0.015
            && rms > self.baseline * 1.45
            && rms - self.previous > 0.01f32.max(self.baseline * 0.3)
            && self.beats.last().is_none_or(|last| ms - last >= 160.)
        {
            self.beats.push(ms);
        }
        self.baseline += (rms - self.baseline) * 0.08;
        self.previous = rms;
        self.count = 0;
        self.energy = 0.;
    }
}

fn analyze(root: &Path, source: &Source) -> Result<Vec<f32>> {
    let path = crate::render::resolve(root, &source.url)?;
    let mut detector = Detector::default();
    crate::media::stream_decode(&path, &mut |pcm, rate| detector.push(pcm, rate))?;
    detector.flush();
    Ok(source.map(&detector.beats))
}

#[derive(Clone)]
struct Job {
    source: Source,
    result: Arc<Mutex<Option<Result<Vec<f32>, String>>>>,
}

pub(super) fn show(ui: &mut egui::Ui, doc: &mut crate::document::Document) {
    let id = ui.make_persistent_id((
        "beat-analysis",
        &doc.path,
        doc.ep,
        doc.sc,
        st(doc.scene(), "id"),
    ));
    let job = ui.data(|d| d.get_temp::<Job>(id));
    let source = Source::selected(doc).filter(|s| !s.url.is_empty());
    let pending = job
        .as_ref()
        .is_some_and(|j| j.result.lock().unwrap().is_none());
    if ui
        .add_enabled(
            !pending && source.is_some(),
            egui::Button::new(if pending {
                "正在检测节拍…"
            } else {
                "检测节拍"
            }),
        )
        .on_hover_text("分析选中的视频/音频片段，否则分析当前台词配音")
        .clicked()
        && let Some(src) = source.clone()
    {
        let job = Job {
            source: src.clone(),
            result: Default::default(),
        };
        let result = job.result.clone();
        let root = doc.root().to_owned();
        let ctx = ui.ctx().clone();
        std::thread::spawn(move || {
            let data = analyze(&root, &src).map_err(|e| format!("{e:#}"));
            *result.lock().unwrap() = Some(data);
            ctx.request_repaint();
        });
        ui.data_mut(|d| d.insert_temp(id, job));
        return;
    }
    if let Some(j) = job
        && let Some(result) = j.result.lock().unwrap().as_ref()
    {
        match result {
            Err(e) => {
                ui.label(format!("节拍检测失败：{e}"));
            }
            Ok(_) if source.as_ref() != Some(&j.source) => {
                ui.label("片段已变更，请重新检测");
            }
            Ok(v) if v.is_empty() => {
                ui.label("未检测到明显节拍");
            }
            Ok(v) => {
                if ui
                    .button(format!("应用 {} 个节拍", v.len()))
                    .on_hover_text("替换本场景的节拍，保留手动标记")
                    .clicked()
                {
                    doc.scene_mut()[KEY] = json!(v);
                    ui.data_mut(|d| d.remove::<Job>(id));
                }
            }
        }
    }
    if doc.scene()[KEY].is_array() && ui.button("清除节拍").clicked() {
        if let Some(scene) = doc.scene_mut().as_object_mut() {
            scene.remove(KEY);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stereo_attacks_survive_chunk_boundaries_and_reject_echoes() {
        let mut pcm = vec![0.; 2010];
        for t in [0, 50, 500, 1000] {
            pcm[t * 2] = 1.;
            pcm[t * 2 + 1] = -1.;
        }
        let mut d = Detector::default();
        for chunk in pcm.chunks(14) {
            d.push(chunk, 1000).unwrap();
        }
        d.flush();
        assert_eq!(d.beats, [0., 500., 1000.]);
    }
    #[test]
    fn silence_and_invalid_input() {
        let mut d = Detector::default();
        d.push(&[0.; 2000], 1000).unwrap();
        assert!(d.beats.is_empty());
        assert!(d.push(&[0.], 1000).is_err());
        assert!(d.push(&[0.; 2], 2000).is_err());
    }
    #[test]
    fn trimmed_retimed_and_reversed_beats_stay_in_scene() {
        let mut src = Source {
            url: String::new(),
            start: 200.,
            from: 100.,
            to: 1100.,
            speed: 2.,
            reverse: false,
            total: 600.,
        };
        let hits = [0., 100., 300., 800., 1100.];
        assert_eq!(src.map(&hits), [200., 300., 550.]);
        src.reverse = true;
        assert_eq!(src.map(&hits), [350., 600.]);
    }
    #[test]
    fn manual_marks_are_independent() {
        let scene = json!({"aaBeatMarkersMs":[-1,100,null,301],"aaTimelineMarkersMs":[200]});
        assert_eq!(markers(&scene, 300.).collect::<Vec<_>>(), [100.]);
    }
}
