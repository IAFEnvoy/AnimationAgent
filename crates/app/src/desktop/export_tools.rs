use super::*;
use media::{
    ExportCancelled, ExportControl, ExportProgress, ExportReport, ExportStage, Fit, Settings,
};
use std::fs;
#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct Saved {
    name: String,
    base: Option<String>,
    settings: Settings,
}
impl Saved {
    fn restore(&self) -> Result<Settings> {
        let mut cfg = self.settings;
        ensure!(Encoder::ALL.contains(&cfg.choice), "无效的编码器");
        if let Some(id) = &self.base {
            cfg.preset = Some(
                media::Preset::ALL
                    .iter()
                    .find(|p| p.id == id)
                    .context("未知预设")?,
            );
        }
        ensure!(Settings::AUDIO.contains(&cfg.audio), "音频码率无效");
        match cfg.quality {
            Quality::Custom(k) => ensure!((100..=160000).contains(&k), "视频码率无效"),
            Quality::Cq(q) => ensure!((1..=51).contains(&q), "CQ 无效"),
            _ => {}
        }
        Ok(cfg)
    }
}
fn path() -> Result<PathBuf> {
    Ok(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("找不到用户目录")?)
            .join("AnimationAgent/export-presets.json"),
    )
}
fn read(path: &Path) -> Result<Vec<Saved>> {
    if !path.try_exists()? {
        return Ok(vec![]);
    }
    let items: Vec<Saved> = serde_json::from_slice(&fs::read(path)?)?;
    for item in &items {
        item.restore()?;
    }
    Ok(items)
}
fn write(path: &Path, items: &[Saved]) -> Result<()> {
    fs::create_dir_all(path.parent().context("无效路径")?)?;
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&temp, serde_json::to_vec_pretty(items)?)?;
    fs::rename(temp, path)?;
    Ok(())
}
pub(super) struct Job {
    ep: usize,
    cfg: Settings,
}
#[derive(Default)]
pub(super) struct Tools {
    saved: Vec<Saved>,
    name: String,
    message: String,
    locked: bool,
    source: Option<image::RgbaImage>,
    thumb: Option<(u32, u32, Fit, e::TextureHandle)>,
    pub(super) jobs: Vec<Job>,
}
impl Tools {
    pub(super) fn open(&mut self, stage: Option<&Stage>) {
        self.jobs.clear();
        self.message.clear();
        self.thumb = None;
        self.locked = false;
        // The preview target is capped independently of project and output resolution.
        self.source = stage
            .filter(|s| s.visible())
            .and_then(|stage| {
                let tex = stage.texture();
                image::RgbaImage::from_raw(
                    tex.width(),
                    tex.height(),
                    stage.renderer().pixels().ok()?,
                )
            })
            .map(|img| {
                let (w, h) = img.dimensions();
                let ratio = 540. / w.max(h) as f32;
                image::imageops::thumbnail(
                    &img,
                    ((w as f32 * ratio).round() as u32).max(1),
                    ((h as f32 * ratio).round() as u32).max(1),
                )
            });
        match path().and_then(|p| read(&p)) {
            Ok(items) => self.saved = items,
            Err(err) => {
                self.saved.clear();
                self.locked = true;
                self.message = format!("预设读取失败：{err}");
            }
        }
    }
    fn preview(&mut self, ui: &mut Ui, format: (u32, u32, f32), fit: Fit) {
        let (w, h, _) = format;
        let (area, _) = ui.allocate_exact_size(vec2(278., 150.), e::Sense::hover());
        ui.painter().rect_filled(area, 4., C::from_gray(22));
        let Some(src) = &self.source else {
            ui.painter().text(
                area.center(),
                e::Align2::CENTER_CENTER,
                "当前帧不可用",
                e::FontId::proportional(13.),
                appearance::MUTED,
            );
            return;
        };
        if w == 0 || h == 0 {
            return;
        }
        let scale = (270. / w as f32).min(142. / h as f32);
        let size = vec2(w as f32, h as f32) * scale;
        if !self
            .thumb
            .as_ref()
            .is_some_and(|t| (t.0, t.1, t.2) == (w, h, fit))
        {
            let out = (
                ((size.x * 2.).round() as u32).max(1),
                ((size.y * 2.).round() as u32).max(1),
            );
            if let Ok(data) = media::fit_frame(src.as_raw().clone(), src.dimensions(), out, fit) {
                let img =
                    e::ColorImage::from_rgba_unmultiplied([out.0 as usize, out.1 as usize], &data);
                self.thumb = Some((
                    w,
                    h,
                    fit,
                    ui.ctx()
                        .load_texture("output-frame", img, e::TextureOptions::LINEAR),
                ));
            }
        }
        if let Some((_, _, _, tex)) = &self.thumb {
            ui.painter().image(
                tex.id(),
                Rect::from_center_size(area.center(), size),
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                C::WHITE,
            );
        }
    }
    fn save(&mut self, items: Vec<Saved>) {
        match path().and_then(|p| write(&p, &items)) {
            Ok(()) => {
                self.saved = items;
                self.message.clear();
            }
            Err(err) => self.message = err.to_string(),
        }
    }
    pub(super) fn ui(
        &mut self,
        ui: &mut Ui,
        cfg: &mut Settings,
        format: (u32, u32, f32),
        detected: Option<Encoder>,
        ready: bool,
        ep: usize,
        count: usize,
    ) -> bool {
        ui.strong("画幅预览 · 当前舞台帧");
        self.preview(ui, format, cfg.fit);
        ui.horizontal(|ui| {
            for (v, label) in [
                (Fit::Pad, "等比补黑"),
                (Fit::Crop, "居中裁切"),
                (Fit::Blur, "模糊背景"),
            ] {
                ui.selectable_value(&mut cfg.fit, v, label);
            }
        });
        ui.separator();
        ui.strong("我的预设");
        let mut loaded = false;
        ui.add_enabled_ui(!self.locked, |ui| {
            ui.horizontal(|ui| {
                ui.add(
                    e::TextEdit::singleline(&mut self.name)
                        .desired_width(156.)
                        .char_limit(24)
                        .hint_text("输入预设名称"),
                );
                let name = self.name.trim().to_owned();
                let mut items = self.saved.clone();
                let exists = items.iter().any(|x| x.name == name);
                if ui
                    .add_enabled(
                        !name.is_empty(),
                        e::Button::new(if exists { "更新" } else { "保存" }),
                    )
                    .clicked()
                {
                    items.retain(|x| x.name != name);
                    items.push(Saved {
                        name,
                        settings: *cfg,
                        base: cfg.preset.map(|p| p.id.into()),
                    });
                    self.save(items);
                }
            });
            let mut remove = None;
            for (idx, item) in self.saved.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.small_button("×").on_hover_text("删除预设").clicked() {
                        remove = Some(idx);
                    }
                    if ui.link(&item.name).clicked()
                        && let Ok(c) = item.restore()
                    {
                        *cfg = c;
                        self.name = item.name.clone();
                        loaded = true;
                        ui.ctx().request_repaint();
                    }
                });
            }
            if let Some(i) = remove {
                let mut items = self.saved.clone();
                items.remove(i);
                self.save(items);
            }
        });
        if !self.message.is_empty() {
            ui.colored_label(C::LIGHT_RED, &self.message);
        }
        ui.separator();
        ui.strong(format!("批量导出 · {} 项", self.jobs.len()));
        ui.add_enabled_ui(ready && !loaded, |ui| {
            ui.horizontal(|ui| {
                let settings = Settings { detected, ..*cfg };
                if ui.button("加入本集").clicked() {
                    self.jobs.push(Job { ep, cfg: settings });
                }
                if ui.button("加入全部分集").clicked() {
                    self.jobs
                        .extend((0..count).map(|ep| Job { ep, cfg: settings }));
                }
            });
        });
        if self.jobs.is_empty() {
            ui.weak("可切换预设，将同一集加入多次。");
            return false;
        }
        let mut remove = None;
        for (i, item) in self.jobs.iter().enumerate() {
            ui.horizontal(|ui| {
                if ui.small_button("×").clicked() {
                    remove = Some(i);
                }
                ui.label(format!(
                    "{:02} · 第 {} 集 · {}",
                    i + 1,
                    item.ep + 1,
                    item.cfg.preset.map_or("跟随工程", |p| p.name)
                ))
                .on_hover_text(format!(
                    "{:?} · {:?} · {:?} · {} kbps",
                    item.cfg.fit, item.cfg.quality, item.cfg.speed, item.cfg.audio
                ));
            });
        }
        if let Some(i) = remove {
            self.jobs.remove(i);
        }
        ui.add_enabled(!self.jobs.is_empty(), e::Button::new("选择目录并开始队列…"))
            .clicked()
    }
}
#[derive(Clone)]
struct Output {
    episode: usize,
    dest: PathBuf,
    settings: Settings,
}

#[derive(Clone)]
pub(super) struct Request {
    outputs: Vec<Output>,
    project: Arc<V>,
    root: PathBuf,
    batch: bool,
    window: Option<(f32, f32)>,
}
impl Request {
    pub fn single(
        episode: usize,
        dest: PathBuf,
        settings: Settings,
        p: &V,
        root: &Path,
        window: Option<(f32, f32)>,
    ) -> Self {
        Self {
            outputs: vec![Output {
                episode,
                dest,
                settings,
            }],
            project: Arc::new(p.clone()),
            root: root.to_owned(),
            batch: false,
            window,
        }
    }
    pub fn batch(jobs: Vec<Job>, dir: &Path, p: &V, root: &Path) -> Self {
        let outputs = jobs
            .into_iter()
            .enumerate()
            .map(|(i, job)| {
                let name = format!(
                    "{:03}-第{:02}集-{}.{}",
                    i + 1,
                    job.ep + 1,
                    job.cfg.preset.map_or("project", |p| p.id),
                    job.cfg.extension()
                );
                Output {
                    episode: job.ep,
                    dest: dir.join(name),
                    settings: job.cfg,
                }
            })
            .collect();
        Self {
            outputs,
            project: Arc::new(p.clone()),
            root: root.to_owned(),
            batch: true,
            window: None,
        }
    }

    fn run(&self, control: &Arc<ExportControl>, current: &AtomicU32) -> Report {
        self.run_with(control, current, |output| {
            media::export_controlled(
                &self.root,
                &self.project,
                &self.project["episodes"][output.episode],
                &output.dest,
                control.clone(),
                output.settings,
                self.window,
            )
        })
    }

    fn run_with(
        &self,
        control: &ExportControl,
        current: &AtomicU32,
        mut export: impl FnMut(&Output) -> Result<ExportReport>,
    ) -> Report {
        let started = Instant::now();
        let mut outcomes = Vec::with_capacity(self.outputs.len());
        for (i, output) in self.outputs.iter().enumerate() {
            if control.is_cancelled() {
                outcomes.push(Outcome::Skipped);
                continue;
            }
            current.store(i as u32, Ordering::Release);
            let start = Instant::now();
            outcomes.push(match export(output) {
                Ok(stats) => Outcome::Success(stats),
                Err(err) if err.is::<ExportCancelled>() || control.is_cancelled() => {
                    Outcome::Cancelled
                }
                Err(err) => Outcome::Failed(format!("{err:#}"), start.elapsed()),
            });
        }
        Report {
            outcomes,
            elapsed: started.elapsed(),
        }
    }

    fn retry(&self, report: &Report) -> Option<Self> {
        let outputs: Vec<_> = self
            .outputs
            .iter()
            .zip(&report.outcomes)
            .filter_map(|(job, outcome)| {
                (!matches!(outcome, Outcome::Success(_))).then(|| job.clone())
            })
            .collect();
        (!outputs.is_empty()).then(|| Self {
            outputs,
            ..self.clone()
        })
    }

    fn choose_retry_destination(&mut self) -> bool {
        if self.batch {
            let Some(dir) = rfd::FileDialog::new().pick_folder() else {
                return false;
            };
            for output in &mut self.outputs {
                output.dest = dir.join(output.dest.file_name().unwrap());
            }
        } else {
            let output = &mut self.outputs[0];
            let ext = output.settings.extension();
            let mut picker = rfd::FileDialog::new().add_filter(ext.to_uppercase(), &[ext]);
            if let Some(dir) = output.dest.parent() {
                picker = picker.set_directory(dir);
            }
            if let Some(name) = output.dest.file_name() {
                picker = picker.set_file_name(name.to_string_lossy());
            }
            let Some(dest) = picker.save_file() else {
                return false;
            };
            output.dest = dest;
        }
        true
    }
}

#[derive(Debug)]
enum Outcome {
    Success(ExportReport),
    Cancelled,
    Skipped,
    Failed(String, Duration),
}
#[derive(Debug)]
struct Report {
    outcomes: Vec<Outcome>,
    elapsed: Duration,
}
impl Report {
    fn summary(&self) -> String {
        let success = self
            .outcomes
            .iter()
            .filter(|x| matches!(x, Outcome::Success(_)))
            .count();
        let failed = self
            .outcomes
            .iter()
            .filter(|x| matches!(x, Outcome::Failed(..)))
            .count();
        let cancelled = self.outcomes.len() - success - failed;
        format!(
            "导出 · 成功 {success}/{} · 失败 {failed} · 取消或未执行 {cancelled}",
            self.outcomes.len()
        )
    }
}

#[derive(Default)]
pub(super) struct Monitor {
    active: Option<Running>,
    result: Option<(Request, Report)>,
}
struct Running {
    request: Request,
    control: Arc<ExportControl>,
    current: Arc<AtomicU32>,
    reports: mpsc::Receiver<Report>,
    started: Instant,
}
impl Drop for Running {
    fn drop(&mut self) {
        self.control.cancel();
    }
}
impl Monitor {
    fn start(
        &mut self,
        request: Request,
        percent: Arc<AtomicU32>,
    ) -> (
        Arc<AtomicU32>,
        impl FnOnce() -> Result<Finished> + Send + 'static + use<>,
    ) {
        let control = Arc::new(ExportControl::new(percent));
        let current = Arc::new(AtomicU32::new(0));
        let (tx, reports) = mpsc::channel();
        self.result = None;
        self.active = Some(Running {
            request: request.clone(),
            control: control.clone(),
            current: current.clone(),
            reports,
            started: Instant::now(),
        });
        (current.clone(), move || {
            let report = request.run(&control, &current);
            let result = match report.outcomes.as_slice() {
                [Outcome::Success(stats)] if !request.batch => {
                    Finished::Video(request.outputs[0].dest.clone(), stats.codec)
                }
                _ => Finished::Batch(report.summary()),
            };
            let _ = tx.send(report);
            Ok(result)
        })
    }

    pub fn poll(&mut self) {
        let Some(active) = &self.active else { return };
        let report = match active.reports.try_recv() {
            Ok(report) => report,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Report {
                outcomes: active
                    .request
                    .outputs
                    .iter()
                    .map(|_| {
                        Outcome::Failed(
                            "导出任务异常结束，未能确认结果；已有文件不会被覆盖。".into(),
                            active.started.elapsed(),
                        )
                    })
                    .collect(),
                elapsed: active.started.elapsed(),
            },
        };
        let active = self.active.take().unwrap();
        self.result = Some((active.request.clone(), report));
    }

    pub fn dialog(&mut self, ui: &Ui, busy: bool) -> (bool, Option<Request>) {
        if let Some(run) = &self.active {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            e::Modal::new(e::Id::unique("export-progress-audit")).show(ui.ctx(), |ui| {
                ui.set_min_width(390.);
                ui.heading("正在导出视频");
                let i = run.current.load(Ordering::Acquire) as usize;
                if let Some(output) = run.request.outputs.get(i) {
                    if run.request.batch {
                        ui.label(format!(
                            "队列 {}/{} · 第 {} 集",
                            i + 1,
                            run.request.outputs.len(),
                            output.episode + 1
                        ));
                    }
                    ui.add(e::Label::new(output.dest.display().to_string()).wrap());
                }
                export_progress(ui, &run.control.snapshot());
                if run.control.is_cancelled() {
                    ui.label("正在取消并清理临时文件…");
                } else if ui
                    .button(if run.request.batch {
                        "取消队列"
                    } else {
                        "取消导出"
                    })
                    .clicked()
                {
                    run.control.cancel();
                }
            });
            return (true, None);
        }
        let Some((request, report)) = &self.result else {
            return (false, None);
        };
        let mut close = false;
        let mut retry = false;
        let next = request.retry(report);
        let modal = e::Modal::new(e::Id::unique("export-result-audit")).show(ui.ctx(), |ui| {
            ui.set_width(455.);
            ui.heading("导出结果");
            ui.label(report.summary());
            ui.weak(format!("总耗时 {}", elapsed(report.elapsed)));
            e::ScrollArea::vertical()
                .max_height((ui.ctx().content_rect().height() - 200.).clamp(90., 345.))
                .show(ui, |ui| {
                    for (output, outcome) in request.outputs.iter().zip(&report.outcomes) {
                        ui.separator();
                        ui.strong(format!("第 {} 集", output.episode + 1));
                        ui.add(e::Label::new(output.dest.display().to_string()).wrap());
                        match outcome {
                            Outcome::Success(stats) => {
                                let seconds = stats.elapsed.as_secs_f64();
                                ui.label(format!(
                                    "{} · {} · {} 帧 · 用时 {}",
                                    stats.codec.label(),
                                    file_size(stats.bytes),
                                    stats.frames,
                                    elapsed(stats.elapsed)
                                ));
                                if seconds > 0. {
                                    ui.weak(format!(
                                        "平均 {:.1} 帧/秒 · {:.2}× 实时",
                                        stats.frames as f64 / seconds,
                                        stats.video_seconds / seconds
                                    ));
                                }
                            }
                            Outcome::Cancelled => {
                                ui.weak("已取消，未发布文件");
                            }
                            Outcome::Skipped => {
                                ui.weak("未执行");
                            }
                            Outcome::Failed(error, spent) => {
                                ui.add(
                                    e::Label::new(
                                        R::new(format!("失败（{}）：{error}", elapsed(*spent)))
                                            .color(C::LIGHT_RED),
                                    )
                                    .wrap(),
                                );
                            }
                        }
                    }
                });
            ui.horizontal(|ui| {
                if next.is_some() {
                    retry = ui
                        .add_enabled(
                            !busy,
                            e::Button::new(if request.batch {
                                "重试未完成项…"
                            } else {
                                "重试…"
                            }),
                        )
                        .clicked();
                }
                close = ui.button("关闭").clicked();
            });
        });
        if retry
            && let Some(mut next) = next
            && next.choose_retry_destination()
        {
            return (true, Some(next));
        }
        if close || modal.should_close() {
            self.result = None;
        }
        (true, None)
    }
}

impl Studio {
    pub(super) fn start_export_request(&mut self, request: Request) {
        if self.worker.is_some() {
            return;
        }
        let count = request.outputs.len() as u32;
        let (current, run) = self
            .export_options
            .monitor
            .start(request, self.progress.clone());
        self.batch_progress = (count > 1).then_some((current, count));
        self.job_as(TaskKind::Export, run);
    }
}

fn export_progress(ui: &mut Ui, p: &ExportProgress) {
    ui.label(match p.stage {
        ExportStage::Prepare => "准备渲染器与素材",
        ExportStage::Audio => "准备音频与混音",
        ExportStage::Encoder => "准备编码器",
        ExportStage::Frames => "渲染帧并编码",
        ExportStage::Finalize => "等待编码器封装完成",
        ExportStage::Publish => "保存最终文件",
    });
    if let Some(codec) = p.codec {
        ui.weak(if p.fallback {
            format!("硬件编码失败，改用 {}", codec.label())
        } else {
            codec.label().to_owned()
        });
    }
    if let Some(scene) = p.scene {
        ui.label(format!("场景 {}/{}", scene + 1, p.scenes));
    }
    ui.add(e::ProgressBar::new(p.percent() as f32 / 100.).text(format!(
        "{}% · {} / {} 帧",
        p.percent(),
        p.done,
        p.frames
    )));
    ui.weak(format!(
        "已用 {} · {}",
        elapsed(p.elapsed),
        p.eta.map_or_else(
            || "预计剩余 —".to_owned(),
            |eta| format!("预计帧处理剩余 {}（不含封装）", elapsed(eta))
        )
    ));
}

fn elapsed(d: Duration) -> String {
    let s = d.as_secs();
    if s < 60 {
        return format!("{:.1} 秒", d.as_secs_f64());
    }
    if s < 3600 {
        return format!("{} 分 {:02} 秒", s / 60, s % 60);
    }
    format!("{} 小时 {:02} 分 {:02} 秒", s / 3600, s / 60 % 60, s % 60)
}

fn file_size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1048576 => format!("{:.2} KiB", bytes as f64 / 1024.),
        1048576..1073741824 => format!("{:.2} MiB", bytes as f64 / 1048576.),
        _ => format!("{:.2} GiB", bytes as f64 / 1073741824.),
    }
}

#[test]
fn preset_survives_process_restart() -> Result<()> {
    const PROBE: &str = "AA_PRESET_RESTART_PROBE";
    if std::env::var_os(PROBE).is_some() {
        let mut tools = Tools::default();
        tools.open(None);
        assert!(!tools.locked);
        assert_eq!(tools.saved.len(), 1);
        assert_eq!(tools.saved[0].name, "竖屏重启");
        let restored = tools.saved[0].restore()?;
        assert_eq!(restored.fit, Fit::Blur);
        assert_eq!(restored.preset.unwrap().id, "douyin");
        assert!(restored.detected.is_none());
        return Ok(());
    }
    let profile = tempfile::tempdir()?;
    let mut cfg = Settings::parse(&["auto".into(), "douyin".into()])?;
    cfg.fit = Fit::Blur;
    cfg.detected = Some(Encoder::Qsv);
    write(
        &profile.path().join("AnimationAgent/export-presets.json"),
        &[Saved {
            name: "竖屏重启".into(),
            base: Some("douyin".into()),
            settings: cfg,
        }],
    )?;
    let result = std::process::Command::new(std::env::current_exe()?)
        .arg("preset_survives_process_restart")
        .env(PROBE, "read")
        .env("LOCALAPPDATA", profile.path())
        .output()?;
    ensure!(
        result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
        "{result:?}"
    );
    Ok(())
}

#[test]
fn custom_roundtrip() -> Result<()> {
    let file = std::env::temp_dir().join(format!("export-{}.json", crate::editor::uid()));
    let mut cfg = Settings::parse(&["auto".into(), "douyin".into()])?;
    cfg.fit = Fit::Crop;
    cfg.detected = Some(Encoder::Qsv);
    let item = Saved {
        name: "竖屏".into(),
        base: Some("douyin".into()),
        settings: cfg,
    };
    write(&file, &[item])?;
    let loaded = read(&file)?[0].restore()?;
    assert_eq!(loaded.fit, Fit::Crop);
    assert_eq!(loaded.preset.unwrap().id, "douyin");
    assert!(loaded.detected.is_none());
    write(&file, &[])?;
    assert!(read(&file)?.is_empty());
    fs::remove_file(file)?;
    Ok(())
}
#[test]
fn queue_continues_after_existing_file() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let existing = dir.path().join("001-第01集-project.mp4");
    fs::write(&existing, b"keep")?;
    let jobs = (0..2)
        .map(|ep| Job {
            ep,
            cfg: Settings::default(),
        })
        .collect();
    let request = Request::batch(jobs, dir.path(), &json!({"episodes":[{},{}]}), dir.path());
    let report = request.run(
        &Arc::new(ExportControl::new(Default::default())),
        &AtomicU32::new(0),
    );
    assert!(matches!(&report.outcomes[0], Outcome::Failed(error, _) if error.contains("尚不存在")));
    assert!(matches!(&report.outcomes[1], Outcome::Failed(error, _) if error.contains("没有场景")));
    assert_eq!(fs::read(&existing)?, b"keep");
    Ok(())
}

#[test]
fn cancelled_queue_retries_only_unfinished_outputs() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let jobs = (0..3)
        .map(|ep| Job {
            ep,
            cfg: Settings::default(),
        })
        .collect();
    let request = Request::batch(jobs, dir.path(), &V::Null, dir.path());
    let control = ExportControl::new(Default::default());
    let index = AtomicU32::new(0);
    let report = request.run_with(&control, &index, |output| match output.episode {
        0 => Ok(ExportReport {
            codec: Encoder::Cpu,
            bytes: 1024,
            frames: 10,
            elapsed: Duration::from_secs(1),
            video_seconds: 0.4,
        }),
        1 => {
            control.cancel();
            Err(ExportCancelled.into())
        }
        _ => panic!("cancelled queue started another export"),
    });
    assert_eq!(index.load(Ordering::Acquire), 1);
    assert!(matches!(
        &report.outcomes[..],
        [Outcome::Success(_), Outcome::Cancelled, Outcome::Skipped]
    ));
    let next = request.retry(&report).unwrap();
    assert_eq!(
        next.outputs.iter().map(|o| o.episode).collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(next.outputs[0].dest, request.outputs[1].dest);
    Ok(())
}

#[test]
fn mixed_container_queue() -> Result<()> {
    let Some(path) = std::env::var_os("AA_TEST_EXPORT_PROJECT") else {
        return Ok(());
    };
    let doc = Document::open(Path::new(&path))?;
    let dir = std::env::current_dir()?
        .join("../../target")
        .join(format!("mixed-{}", crate::editor::uid()));
    fs::create_dir(&dir)?;
    let mut jobs = vec![];
    for (id, fit) in [
        ("prores422hq", Fit::Pad),
        ("h265_10bit", Fit::Pad),
        ("weibo", Fit::Blur),
        ("weibo", Fit::Crop),
    ] {
        let mut cfg = Settings::parse(&["cpu".into(), id.into()])?;
        cfg.fit = fit;
        jobs.push(Job { ep: 0, cfg });
    }
    let request = Request::batch(jobs, &dir, &doc.p, doc.root());
    let report = request.run(
        &Arc::new(ExportControl::new(Default::default())),
        &AtomicU32::new(0),
    );
    for (output, outcome) in request.outputs.iter().zip(&report.outcomes) {
        println!("{}: {outcome:?}", output.dest.display());
        let Outcome::Success(stats) = outcome else {
            panic!("export failed: {outcome:?}")
        };
        assert_eq!(fs::metadata(&output.dest)?.len(), stats.bytes);
        assert!(stats.bytes > 0 && stats.frames > 0 && stats.video_seconds > 0.);
    }
    assert!(request.retry(&report).is_none());
    Ok(())
}
