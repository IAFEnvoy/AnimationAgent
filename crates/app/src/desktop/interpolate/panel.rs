use super::*;
use crate::desktop::models::Center;
use crate::document::Document;
use project::{Selection, Stamp};
use std::sync::mpsc;

type Pair = [egui::TextureHandle; 2];
#[derive(Clone, Copy, PartialEq, Eq)]
struct Sample {
    rate: Rate,
    threshold: u8,
    frame: u32,
}
impl Sample {
    fn preview(self, src: &Path, ctx: &egui::Context) -> Result<(Pair, String)> {
        let [w, h] = crate::media::video::probe(src)?.size;
        let (step, span) = self.rate.ticks();
        let ticks = u128::from(self.frame) * u128::from(step);
        let index = (ticks / u128::from(span)) as u64;
        let phase = (ticks % u128::from(span)) as u64;
        let (num, den) = self.rate.src;
        let time = index as f64 * den as f64 / num as f64;
        let log = tempfile::tempfile()?;
        let mut cmd = command(&crate::media::video_audio_executable()?, &log)?;
        source(&mut cmd, src);
        // Seek after the fps filter to use the same sampling grid as export.
        cmd.args([
            "-map",
            "0:V:0",
            "-vf",
            &format!("fps={num}/{den}:start_time=0,scale={w}:{h}"),
            "-ss",
            &format!("{time:.9}"),
            "-frames:v",
            "2",
            "-pix_fmt",
            "rgb24",
            "-c:v",
            "rawvideo",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdout(Stdio::piped());
        let mut child = Process(cmd.spawn()?);
        let mut pipe = child.0.stdout.take().unwrap();
        let mut a = vec![0; w as usize * h as usize * 3];
        let mut b = vec![0; a.len()];
        ensure!(read_frame(&mut pipe, &mut a)?, "没有此帧，请减小预览帧号");
        let next = read_frame(&mut pipe, &mut b)?;
        ensure!(child.0.wait()?.success(), "预览解码失败");
        ensure!(next || 2 * (span - phase) >= step, "该帧超出输出时长");
        let cut = if next {
            let size = [w as usize, h as usize];
            let (mut left, mut right) = (Vec::new(), Vec::new());
            scene_sample(&a, size, &mut left);
            scene_sample(&b, size, &mut right);
            is_cut(&left, &right, size[0].min(CUT_GRID), self.threshold)
        } else {
            false
        };
        let mut mixed = a.clone();
        let label = if !next {
            "尾帧保持"
        } else if phase == 0 {
            "原帧位置"
        } else if cut {
            "切镜保护"
        } else {
            blend(&a, &b, &mut mixed, phase, span);
            "帧混合"
        };
        let texture = |data| -> Result<egui::TextureHandle> {
            let img = image::RgbImage::from_raw(w, h, data).context("预览尺寸错误")?;
            let thumb = image::DynamicImage::ImageRgb8(img)
                .thumbnail(640, 400)
                .to_rgb8();
            Ok(ctx.load_texture(
                "ai10-preview",
                egui::ColorImage::from_rgb(
                    [thumb.width() as usize, thumb.height() as usize],
                    thumb.as_raw(),
                ),
                egui::TextureOptions::LINEAR,
            ))
        };
        Ok((
            [texture(a)?, texture(mixed)?],
            format!(
                "{:.3} 秒 · {label} · 编码前对比",
                self.frame as f64 / self.rate.fps()
            ),
        ))
    }
}

#[derive(Clone)]
struct Saved {
    path: PathBuf,
    stamp: Stamp,
    selection: Option<Selection>,
}
enum Done {
    Rate(String),
    Preview(Sample, Pair, String),
    Export(Saved, String),
    Copy(Selection, tempfile::NamedTempFile),
}
#[derive(Clone)]
struct Pending {
    rx: Arc<Mutex<mpsc::Receiver<Result<Done>>>>,
    label: &'static str,
    job: Option<Arc<Job>>,
}
#[derive(Default, Clone)]
struct Panel {
    src: Option<PathBuf>,
    selection: Option<Selection>,
    rate: String,
    target: String,
    factor: u32,
    threshold: u8,
    frame: u32,
    pending: Option<Pending>,
    preview: Option<(Sample, Pair, String)>,
    saved: Option<Saved>,
    confirm: bool,
    message: String,
}
impl Panel {
    fn run(
        &mut self,
        ctx: &egui::Context,
        label: &'static str,
        job: Option<Arc<Job>>,
        work: impl FnOnce(&egui::Context) -> Result<Done> + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        self.message.clear();
        self.confirm = false;
        match std::thread::Builder::new()
            .name("frame-blend".into())
            .spawn(move || {
                let _ = tx.send(work(&ctx));
                ctx.request_repaint();
            }) {
            Ok(_) => {
                self.pending = Some(Pending {
                    rx: Arc::new(Mutex::new(rx)),
                    label,
                    job,
                })
            }
            Err(e) => self.message = e.to_string(),
        }
    }
    fn select(&mut self, ctx: &egui::Context, path: PathBuf, selection: Option<Selection>) {
        self.src = Some(path.clone());
        self.selection = selection;
        self.saved = None;
        self.preview = None;
        self.rate.clear();
        self.frame = 1;
        self.run(ctx, "读取源帧率", None, move |_| {
            Ok(Done::Rate(timing::detect(&path)?))
        });
    }
    fn poll(&mut self, ui: &mut egui::Ui, doc: &mut Document) -> Result<()> {
        let Some(pending) = &self.pending else {
            return Ok(());
        };
        if !ui.is_enabled() {
            ui.label("等待当前编辑结束后再处理任务结果…");
            return Ok(());
        }
        let result = pending.rx.lock().unwrap().try_recv();
        if matches!(result, Err(mpsc::TryRecvError::Empty)) {
            ui.spinner();
            ui.label(pending.label);
            if let Some(job) = &pending.job {
                ui.label(format!("已送入编码器 {} 帧", job.frames.load(Relaxed)));
                if ui
                    .add_enabled(!job.cancel.load(Relaxed), egui::Button::new("取消导出"))
                    .clicked()
                {
                    job.cancel.store(true, Relaxed);
                }
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(250));
            return Ok(());
        }
        self.pending = None;
        match result.context("后台任务中断")?? {
            Done::Rate(rate) => {
                self.message = format!("自动估计：{rate} fps，可手动修正");
                self.rate = rate;
            }
            Done::Preview(sample, pair, label) => self.preview = Some((sample, pair, label)),
            Done::Export(saved, msg) => {
                self.saved = Some(saved);
                self.message = msg;
            }
            Done::Copy(selection, tmp) => {
                selection.install(doc, tmp)?;
                self.saved = None;
                self.message = "已替换选中视频，可撤销。原素材仍在工程中。".into();
            }
        }
        Ok(())
    }
    fn controls(&mut self, ui: &mut egui::Ui, doc: &Document, models: &mut Center) -> Result<()> {
        let current = Selection::current(doc);
        if ui
            .add_enabled(current.is_some(), egui::Button::new("使用工程中选中的视频"))
            .clicked()
            && let Some(sel) = current.clone()
        {
            self.select(ui.ctx(), sel.path(doc)?, Some(sel));
            return Ok(());
        }
        if current.is_none() {
            ui.small("在场景中选中视频道具或视频背景，导出后可替换该对象。");
        }
        if ui.button("选择外部视频…").clicked()
            && let Some(path) = rfd::FileDialog::new()
                .set_directory(doc.root())
                .add_filter("视频", &["mp4", "m4v", "mov", "mkv", "webm"])
                .pick_file()
        {
            self.select(ui.ctx(), path, None);
            return Ok(());
        }
        let Some(src) = self.src.clone() else {
            return Ok(());
        };
        ui.label(src.display().to_string());
        ui.horizontal_wrapped(|ui| {
            ui.label("源 fps");
            ui.add(egui::TextEdit::singleline(&mut self.rate).desired_width(100.));
            for n in 2..=4 {
                ui.selectable_value(&mut self.factor, n, format!("{n}×"));
            }
            ui.selectable_value(&mut self.factor, 0, "指定 fps");
            if self.factor == 0 {
                ui.add(egui::TextEdit::singleline(&mut self.target).desired_width(94.));
            }
        });
        ui.small("支持 23.976、30000/1001 等。变帧率先按源 fps 重采样，估计值过低会丢帧。");
        ui.add(egui::Slider::new(&mut self.threshold, 1..=100).text("切镜阈值 %"));
        ui.small("阈值越低越敏感。检测到切镜时保持前帧，相似镜头仍可能漏检。");
        let rate = if self.factor == 0 {
            Rate::target(&self.rate, &self.target)
        } else {
            Rate::parse(&self.rate, self.factor)
        };
        let Ok(rate) = rate else {
            ui.label("请填写有效帧率：1 ≤ 源 < 目标 ≤ 240 fps");
            return Ok(());
        };
        ui.label(format!(
            "输出 {:.3} fps · MP4 / H.264 · 原音轨转 AAC（如有）",
            rate.fps()
        ));
        ui.small("按原速导出完整源文件，不保留透明度。仅确认替换时修改工程。");
        let preview = ui
            .horizontal_wrapped(|ui| {
                ui.label("输出帧号（从 0 起）");
                ui.add(egui::DragValue::new(&mut self.frame).range(0..=20_736_000));
                ui.button("基础模式对比预览").clicked()
            })
            .inner;
        let sample = Sample {
            rate,
            threshold: self.threshold,
            frame: self.frame,
        };
        if preview {
            self.preview = None;
            self.run(ui.ctx(), "正在生成预览", None, move |ctx| {
                let (pair, label) = sample.preview(&src, ctx)?;
                Ok(Done::Preview(sample, pair, label))
            });
            return Ok(());
        }
        if let Some((key, pair, label)) = &self.preview
            && *key == sample
        {
            ui.label(label.as_str());
            ui.columns(2, |cols| {
                for ((col, tex), name) in cols.iter_mut().zip(pair).zip(["原图", "补帧结果"])
                {
                    col.label(name);
                    let size = tex.resolution_vec2();
                    col.image((tex.id(), size * (col.available_width() / size.x).min(1.)));
                }
            });
        }
        if models.rife_available() {
            if ui
                .button("AI 补帧 · 加入队列")
                .on_hover_text("RIFE CPU，可在 AI 队列启动和取消；这里的预览仅用于基础帧混合")
                .clicked()
            {
                let fraction = |r: (u32, u32)| format!("{}/{}", r.0, r.1);
                models.enqueue_rife(
                    src.clone(),
                    serde_json::to_string(&(
                        fraction(rate.src),
                        fraction(rate.dst),
                        self.threshold,
                    ))?,
                )?;
                self.message = "已加入 AI 队列，请在底栏开始处理".into();
            }
        } else {
            ui.weak("在模型中心安装并绑定 RIFE，启用 AI 补帧。下方导出不需要模型。");
        }
        if ui.button("导出基础补帧视频…").clicked() {
            let name = format!(
                "{}-{:.3}fps.mp4",
                src.file_stem().unwrap_or_default().to_string_lossy(),
                rate.fps()
            );
            let Some(mut dst) = rfd::FileDialog::new()
                .set_directory(doc.root())
                .set_file_name(name)
                .add_filter("MP4", &["mp4"])
                .save_file()
            else {
                return Ok(());
            };
            dst.set_extension("mp4");
            ensure!(!dst.exists(), "目标已存在，请选择新文件名");
            let job = Arc::new(Job::default());
            let selection = self.selection.clone();
            self.saved = None;
            self.run(ui.ctx(), "正在导出", Some(job.clone()), move |_| {
                let cuts = export(&src, &dst, rate, sample.threshold, job.as_ref())?;
                let msg = format!("已导出 {} 帧，保护 {cuts} 处切镜", job.frames.load(Relaxed));
                Ok(Done::Export(
                    Saved {
                        stamp: Stamp::read(&dst)?,
                        path: dst,
                        selection,
                    },
                    msg,
                ))
            });
            return Ok(());
        }
        if let Some(saved) = self.saved.clone() {
            ui.label(format!("上次导出：{}", saved.path.display()));
            if let Some(sel) = saved.selection {
                if current.as_ref() != Some(&sel)
                    || doc.import_only
                    || !crate::package::native(&doc.path)
                {
                    self.confirm = false;
                    ui.label("请回到原工程选中原视频对象，并确保工程已转换为本地格式。");
                } else if !self.confirm {
                    self.confirm = ui.button("替换选中视频…").clicked();
                } else {
                    ui.label("将保存当前编辑，把上次导出复制进素材库，只替换此对象。保留剪辑、尺寸及原素材，可撤销。");
                    if ui.button("确认替换并保存").clicked() {
                        let root = doc.root().to_owned();
                        self.run(ui.ctx(), "正在复制到工程", None, move |_| {
                            Ok(Done::Copy(
                                sel,
                                project::stage(&root, &saved.path, &saved.stamp)?,
                            ))
                        });
                    } else if ui.button("取消替换").clicked() {
                        self.confirm = false;
                    }
                }
            }
        }
        Ok(())
    }
}

pub(in crate::desktop) fn show(ui: &mut egui::Ui, doc: &mut Document, models: &mut Center) {
    let key = egui::Id::unique("ai10-interpolate");
    let mut p = ui
        .data(|d| d.get_temp::<Panel>(key))
        .unwrap_or_else(|| Panel {
            target: "60".into(),
            factor: 2,
            threshold: 18,
            ..Panel::default()
        });
    ui.heading("视频补帧 · 帧率与切镜");
    ui.small("基础模式使用帧混合，快速运动可能重影；AI 模式需绑定 RIFE。");
    if let Err(e) = p.poll(ui, doc) {
        p.message = format!("{e:#}");
    }
    if p.pending.is_none()
        && let Err(e) = p.controls(ui, doc, models)
    {
        p.message = format!("{e:#}");
    }
    if !p.message.is_empty() {
        ui.label(&p.message);
    }
    ui.data_mut(|d| d.insert_temp(key, p));
}

#[cfg(test)]
#[test]
#[ignore = "requires configured FFmpeg"]
fn preview_reports_blend_original_and_end() -> Result<()> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/engine/media/video-fixtures/opaque.mp4");
    let ctx = egui::Context::default();
    let mut sample = Sample {
        rate: Rate::target("10", "60")?,
        threshold: 100,
        frame: 1,
    };
    let (pair, label) = sample.preview(&path, &ctx)?;
    assert!(label.contains("帧混合"));
    assert_eq!(pair[0].resolution_vec2(), pair[1].resolution_vec2());
    sample.frame = 6;
    assert!(sample.preview(&path, &ctx)?.1.contains("原帧位置"));
    sample.frame = 125;
    assert!(sample.preview(&path, &ctx)?.1.contains("尾帧保持"));
    sample.frame = 126;
    assert!(sample.preview(&path, &ctx).is_err());
    Ok(())
}

#[derive(Clone, Default)]
struct Review {
    ms: u32,
    compare: Option<Arc<Mutex<mpsc::Receiver<Result<Pair>>>>>,
    pair: Option<(u32, Pair)>,
    pending: Option<(
        Selection,
        Arc<Mutex<mpsc::Receiver<Result<tempfile::NamedTempFile>>>>,
    )>,
    message: String,
}
pub(in crate::desktop) fn review_ai(
    ui: &mut egui::Ui,
    doc: &mut Document,
    src: &Path,
    dst: &Path,
) -> Result<()> {
    let key = ui.scope_id().with(("rife-review", dst));
    let mut state = ui.data(|d| d.get_temp::<Review>(key)).unwrap_or_default();
    if let Some(rx) = state.compare.clone() {
        match rx.lock().unwrap().try_recv() {
            Ok(result) => {
                state.compare = None;
                match result {
                    Ok(pair) => state.pair = Some((state.ms, pair)),
                    Err(e) => state.message = format!("对比失败：{e:#}"),
                }
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                state.compare = None;
                state.message = "预览中断".into();
            }
            Err(mpsc::TryRecvError::Empty) => {
                ui.spinner();
            }
        }
    }
    if state.compare.is_none()
        && ui
            .horizontal_wrapped(|ui| {
                ui.add(
                    egui::DragValue::new(&mut state.ms)
                        .suffix(" ms")
                        .range(0..=86400000),
                );
                ui.button("对比原片与 AI 输出").clicked()
            })
            .inner
    {
        let paths = [src.to_owned(), dst.to_owned()];
        let ms = state.ms;
        let ctx = ui.ctx().clone();
        let (tx, rx) = mpsc::sync_channel(1);
        state.compare = Some(Arc::new(Mutex::new(rx)));
        state.pair = None;
        state.message.clear();
        std::thread::spawn(move || {
            let frame = |path: &Path| -> Result<egui::TextureHandle> {
                let (clip, _) = crate::media::video::Clip::open(path)?;
                let index = clip.index(f64::from(ms), false);
                let img = clip.stream(index)?.read(index)?;
                let thumb = image::DynamicImage::ImageRgba8(img)
                    .thumbnail(640, 400)
                    .to_rgb8();
                Ok(ctx.load_texture(
                    "rife-review",
                    egui::ColorImage::from_rgb(
                        [thumb.width() as usize, thumb.height() as usize],
                        thumb.as_raw(),
                    ),
                    egui::TextureOptions::LINEAR,
                ))
            };
            let _ = tx.send(frame(&paths[0]).and_then(|a| Ok([a, frame(&paths[1])?])));
            ctx.request_repaint();
        });
    }
    if let Some((ms, pair)) = &state.pair
        && *ms == state.ms
    {
        ui.columns(2, |cols| {
            for ((col, tex), label) in cols.iter_mut().zip(pair).zip(["原片", "AI 输出"]) {
                col.label(label);
                let size = tex.resolution_vec2();
                col.image((tex.id(), size * (col.available_width() / size.x).min(1.)));
            }
        });
    }
    if let Some((selection, rx)) = state.pending.clone() {
        match rx.lock().unwrap().try_recv() {
            Ok(result) => {
                state.pending = None;
                state.message = match result.and_then(|f| selection.install(doc, f)) {
                    Ok(()) => "已替换选中视频，可撤销".into(),
                    Err(e) => format!("替换未完成：{e:#}"),
                };
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                state.pending = None;
                state.message = "复制中断".into();
            }
            Err(mpsc::TryRecvError::Empty) => {
                ui.spinner();
                ui.label("正在复制视频…");
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
    }
    if !state.message.is_empty() {
        ui.label(&state.message);
    }
    if state.pending.is_none() {
        let matching = Selection::current(doc).filter(|s| {
            s.path(doc)
                .ok()
                .and_then(|p| p.canonicalize().ok())
                .zip(src.canonicalize().ok())
                .is_some_and(|(l, r)| l == r)
        });
        if let Some(selection) = matching {
            if ui.button("替换选中视频 · 保留剪辑和尺寸").clicked()
                && crate::dialog::confirm(
                    "替换视频",
                    "将结果复制进工程，仅更换选中对象的素材引用，可撤销。",
                )
            {
                let (tx, rx) = mpsc::sync_channel(1);
                let root = doc.root().to_owned();
                let path = dst.to_owned();
                std::thread::spawn(move || {
                    let _ =
                        tx.send(Stamp::read(&path).and_then(|s| project::stage(&root, &path, &s)));
                });
                state.pending = Some((selection, Arc::new(Mutex::new(rx))));
                ui.ctx().request_repaint();
            }
        } else {
            ui.weak("选中使用同一源文件的视频对象后可替换");
        }
    }
    ui.data_mut(|d| d.insert_temp(key, state));
    Ok(())
}
