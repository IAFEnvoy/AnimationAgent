use super::*;
#[path = "export_tools.rs"]
mod tools;
use media::{Detection, Encoder, Quality, Speed};
#[derive(Default)]
pub(super) struct ExportOptions {
    open: bool,
    tools: tools::Tools,
    settings: media::Settings,
    detection: Option<Detection>,
    pending: Option<mpsc::Receiver<Detection>>,
    format: (u32, u32, f32),
}

impl ExportOptions {
    pub(super) fn ready_for_capture(&self) -> bool {
        self.open && self.detection.is_some()
    }
}
#[derive(Default)]
pub(super) struct Scrub {
    pub(super) enabled: bool,
    pub(super) resume: bool,
    active: Option<Arc<AtomicU32>>,
    last: Option<Instant>,
    worker: Option<std::thread::JoinHandle<Result<()>>>,
}
impl Drop for Scrub {
    fn drop(&mut self) {
        if let Some(pos) = self.active.take() {
            pos.store(u32::MAX, std::sync::atomic::Ordering::Relaxed);
        }
    }
}
impl Studio {
    pub(super) fn scrub_to(&mut self, ms: f32) {
        if self
            .scrub
            .last
            .is_some_and(|t| t.elapsed().as_millis() < 40)
        {
            return;
        }
        self.scrub.last = Some(Instant::now());
        if let Some(pos) = &self.scrub.active {
            pos.store(ms.to_bits(), std::sync::atomic::Ordering::Relaxed);
            return;
        }
        if self.scrub.worker.is_some() {
            return;
        }
        let pos = Arc::new(AtomicU32::new(ms.to_bits()));
        self.scrub.active = Some(pos.clone());
        let root = self.doc.root().to_owned();
        let p = self.doc.p.clone();
        let (ep, sc) = (self.doc.ep, self.doc.sc);
        let gain = self.player.audio_gain.clone();
        self.scrub.worker = Some(std::thread::spawn(move || {
            let _stream = Mix::audition(
                &root,
                &p,
                &p["episodes"][ep]["scenes"][sc],
                gain,
                pos.clone(),
            )?;
            while pos.load(std::sync::atomic::Ordering::Relaxed) != u32::MAX {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Ok(())
        }));
    }

    pub(super) fn synth(&mut self, batch: bool) -> Result<()> {
        let groups = media::plan_speech(
            self.doc.scene(),
            (!batch).then_some(self.doc.block),
            &self.doc.p["actors"],
            &self.doc.p["narrator"],
            self.voice,
            self.models.speaker,
            |cfg| self.models.resolve_voice(cfg),
        )?;
        if !self.models.confirm_groups(&groups, &self.endpoint) {
            return Ok(());
        }
        self.doc.convert()?;
        self.doc.save()?;
        let path = self.doc.path.clone();
        let root = self.doc.root().to_owned();
        let before = self.doc.scene().clone();
        let endpoint = self.endpoint.clone();
        self.job_as(TaskKind::Speech, move || {
            Ok(Finished::Edit(media::synthesize(
                (&path, &root),
                before,
                groups,
                endpoint,
            )?))
        });
        Ok(())
    }
    pub(super) fn export(&mut self) -> Result<()> {
        self.doc.save()?;
        self.export_options.open = true;
        let res = &self.doc.p["meta"]["resolution"];
        let size = (n(res, "w", 1920.) as u32, n(res, "h", 1080.) as u32);
        self.export_options
            .tools
            .open(self.view.as_ref().map(|v| v.stage.renderer()), size);
        self.detect_encoders();
        Ok(())
    }
    fn detect_encoders(&mut self) {
        let meta = &self.doc.p["meta"];
        let res = &meta["resolution"];
        let (w, h, fps) = (
            n(res, "w", 1920.) as u32,
            n(res, "h", 1080.) as u32,
            n(meta, "fps", 25.),
        );
        let opts = &mut self.export_options;
        let (w, h, fps) = opts.settings.preset.map_or((w, h, fps), |p| p.format);
        if opts.format == (w, h, fps) && (opts.pending.is_some() || opts.detection.is_some()) {
            return;
        }
        opts.format = (w, h, fps);
        opts.detection = None;
        let (tx, rx) = mpsc::channel();
        opts.pending = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(Detection::detect(w, h, fps));
        });
    }
    pub(super) fn export_dialog(&mut self, ui: &mut Ui) -> Result<bool> {
        if !self.export_options.open {
            return Ok(false);
        }
        self.detect_encoders();
        let opts = &mut self.export_options;
        if let Some(rx) = &opts.pending {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => ui
                    .ctx()
                    .request_repaint_after(std::time::Duration::from_millis(80)),
                result => {
                    opts.detection = Some(result.unwrap_or_default());
                    opts.pending = None;
                }
            }
        }
        let mut batch = false;
        let mut can_queue = false;
        let mut start = false;
        let mut cancel = false;
        let modal = e::Modal::new(e::Id::unique("export-video"))
            .frame(egui::Frame::window(&ui.ctx().global_style()))
            .show(ui.ctx(), |ui| {
                ui.set_width(754.);
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(440.);
                        let (w, h, fps) = opts.format;
                        ui.heading("导出视频");
                        ui.add_space(4.);
                        let cfg = &mut opts.settings;
                        let previous = cfg.preset.map(|p| p.id);
                        ui.horizontal(|ui| {
                            ui.label("导出预设");
                            e::ComboBox::from_id_salt("mp4-presets")
                                .width(275.)
                                .selected_text(cfg.preset.map_or("跟随工程".to_owned(), |p| {
                                    if p.quality == cfg.quality && p.audio == cfg.audio {
                                        p.name.to_owned()
                                    } else {
                                        format!("{} · 已修改", p.name)
                                    }
                                }))
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_label(previous.is_none(), "跟随工程")
                                        .clicked()
                                    {
                                        cfg.apply(None);
                                    }
                                    for p in media::Preset::ALL {
                                        if ui
                                            .selectable_label(previous == Some(p.id), p.name)
                                            .clicked()
                                        {
                                            cfg.apply(Some(p));
                                        }
                                    }
                                });
                        });
                        let changed = previous != cfg.preset.map(|p| p.id);
                        if changed {
                            ui.ctx().request_repaint();
                        }

                        let codec = cfg.encoder();
                        let prores = codec == Encoder::ProRes;
                        let advanced = prores || codec == Encoder::Hevc;
                        let label = if advanced { codec.label() } else { "H.264" };
                        ui.weak(format!("{w} × {h}   ·   {fps} fps   ·   {label} / AAC"));
                        if cfg.preset.is_some() {
                            ui.weak("仅调整输出画幅，不修改工程。");
                        }
                        ui.separator();
                        let mut ready = false;
                        e::ScrollArea::vertical()
                            .max_height((ui.ctx().content_rect().height() - 295.).max(120.))
                            .show(ui, |ui| {
                                if advanced {
                                    ready = true;
                                    ui.label(if prores {
                                        "CPU · prores_ks · 10 bit 4:2:2 · MOV"
                                    } else {
                                        "CPU · libx265 · 10 bit 4:2:0 · MP4"
                                    });
                                    ui.weak("源画面为 8 位 RGBA，10 位输出不会增加源精度。");
                                } else {
                                    ui.horizontal_wrapped(|ui| {
                                        if let Some(d) = &opts.detection {
                                            if d.names.is_empty() {
                                                ui.weak("未读取到显卡名称");
                                            } else {
                                                ui.label(d.names.join(" ・ "));
                                            }
                                            if ui.small_button("重新检测").clicked() {
                                                opts.detection = None;
                                                ui.ctx().request_repaint();
                                            }
                                        } else {
                                            ui.spinner();
                                            ui.label("正在检测显卡并试编码…");
                                        }
                                    });
                                    ui.add_space(6.);
                                    for codec in Encoder::ALL {
                                        let enabled = codec == Encoder::Cpu
                                            || opts.detection.as_ref().is_some_and(|d| {
                                                codec == Encoder::Auto
                                                    || d.available.contains(&codec)
                                            });
                                        ui.horizontal(|ui| {
                                            if ui
                                                .add_enabled(
                                                    enabled,
                                                    e::RadioButton::new(
                                                        opts.settings.choice == codec,
                                                        codec.label(),
                                                    ),
                                                )
                                                .clicked()
                                            {
                                                opts.settings.choice = codec;
                                            }
                                            if let Some(d) = &opts.detection {
                                                if codec == Encoder::Auto {
                                                    ui.colored_label(
                                                        appearance::ACCENT,
                                                        d.best().label(),
                                                    );
                                                } else if codec != Encoder::Cpu {
                                                    ui.weak(if enabled {
                                                        "基础试编码通过"
                                                    } else {
                                                        "不可用"
                                                    });
                                                }
                                            }
                                        });
                                        ready |= enabled && opts.settings.choice == codec;
                                    }
                                    ui.weak("自动模式下，硬件编码失败将用 CPU 重新导出。");
                                }
                                ui.separator();
                                let cfg = &mut opts.settings;
                                e::Grid::new("mp4-settings")
                                    .spacing([18., 8.])
                                    .show(ui, |ui| {
                                        if !prores {
                                            ui.label("画质等级");
                                            ui.horizontal(|ui| {
                                                for (q, name) in [
                                                    (Quality::Compact, "省空间"),
                                                    (Quality::Standard, "标准"),
                                                    (Quality::High, "高清"),
                                                    (Quality::Ultra, "极高"),
                                                ] {
                                                    ui.selectable_value(&mut cfg.quality, q, name);
                                                }
                                                if ui
                                                    .selectable_label(
                                                        matches!(cfg.quality, Quality::Custom(_)),
                                                        "自定义",
                                                    )
                                                    .clicked()
                                                {
                                                    cfg.quality = Quality::Custom(
                                                        cfg.quality.rate(opts.format),
                                                    );
                                                }
                                            });
                                            ui.end_row();
                                            if let Quality::Cq(q) = cfg.quality {
                                                ui.label("恒定质量");
                                                ui.label(format!("CQ {q} · 码率随画面变化"));
                                                ui.end_row();
                                            } else {
                                                ui.label("视频码率");
                                                ui.horizontal(|ui| {
                                                    let mut rate = cfg.quality.rate(opts.format);
                                                    if ui
                                                        .add(
                                                            e::DragValue::new(&mut rate)
                                                                .range(100..=160000)
                                                                .speed(50.)
                                                                .suffix(" kbps"),
                                                        )
                                                        .changed()
                                                    {
                                                        cfg.quality = Quality::Custom(rate);
                                                    }
                                                    ui.weak("拖动或点击输入");
                                                });
                                                ui.end_row();
                                            }
                                            ui.label("编码速度");
                                            ui.horizontal(|ui| {
                                                for (v, name) in [
                                                    (Speed::Fast, "快速"),
                                                    (Speed::Balanced, "均衡"),
                                                    (Speed::Slow, "质量优先"),
                                                ] {
                                                    ui.selectable_value(&mut cfg.speed, v, name);
                                                }
                                            });
                                            ui.end_row();
                                        }
                                        ui.label("音频码率");
                                        ui.horizontal(|ui| {
                                            for k in media::Settings::AUDIO {
                                                ui.selectable_value(
                                                    &mut cfg.audio,
                                                    k,
                                                    k.to_string(),
                                                );
                                            }
                                            ui.weak("kbps");
                                        });
                                        ui.end_row();
                                    });
                            });
                        ui.separator();
                        let ms = arr(&self.doc.p["episodes"][self.doc.ep], "scenes")
                            .iter()
                            .map(length)
                            .sum::<f32>();
                        if prores {
                            ui.weak(format!(
                                "本集 {:.1} 秒 · HQ 母版，文件较大，大小随内容变化",
                                ms / 1000.
                            ));
                        } else if matches!(opts.settings.quality, Quality::Cq(_)) {
                            ui.colored_label(
                                appearance::ACCENT,
                                format!("本集 {:.1} 秒   ·   恒定质量，大小随内容变化", ms / 1000.),
                            );
                        } else {
                            let mib = opts.settings.mib(opts.format, ms);
                            let size = if mib >= 1024. {
                                format!("{:.2} GiB", mib / 1024.)
                            } else {
                                format!("{mib:.2} MiB")
                            };
                            ui.colored_label(
                                appearance::ACCENT,
                                format!("本集 {:.1} 秒   ·   预计大小 {size}", ms / 1000.),
                            );
                            ui.weak("按目标码率估算，实际大小取决于画面和声音复杂度。");
                        }
                        ui.add_space(6.);
                        ui.horizontal(|ui| {
                            can_queue = ready && !changed;
                            start = ui
                                .add_enabled(ready && !changed, e::Button::new("选择保存位置…"))
                                .clicked();
                            cancel = ui.button("取消").clicked();
                        });
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        ui.set_width(286.);
                        e::ScrollArea::vertical()
                            .id_salt("export-tools")
                            .max_height(
                                (ui.ctx().content_rect().height() - 90.).min(550.).max(180.),
                            )
                            .show(ui, |ui| {
                                batch = opts.tools.ui(
                                    ui,
                                    &mut opts.settings,
                                    opts.format,
                                    opts.detection.as_ref().map(Detection::best),
                                    can_queue,
                                    self.doc.ep,
                                    arr(&self.doc.p, "episodes").len(),
                                );
                            });
                    });
                });
            });
        if cancel || modal.should_close() {
            opts.open = false;
            return Ok(true);
        }
        if batch && let Some(dir) = rfd::FileDialog::new().pick_folder() {
            opts.open = false;
            let jobs = std::mem::take(&mut opts.tools.jobs);
            let p = self.doc.p.clone();
            let root = self.doc.root().to_owned();
            let progress = self.progress.clone();
            let (tx, rx) = mpsc::channel();
            opts.tools.events = Some(rx);
            let index = Arc::new(AtomicU32::new(0));
            self.batch_progress = Some((index.clone(), jobs.len() as u32));
            self.job_as(TaskKind::Export, move || {
                Ok(Finished::Batch(tools::run(
                    jobs, &dir, &root, &p, progress, tx, index,
                )))
            });
            return Ok(true);
        }
        if !start {
            return Ok(true);
        }
        let settings = media::Settings {
            detected: opts.detection.as_ref().map(Detection::best),
            ..opts.settings
        };
        if let Some(dest) = rfd::FileDialog::new()
            .add_filter(settings.extension().to_uppercase(), &[settings.extension()])
            .set_file_name(format!("动画.{}", settings.extension()))
            .save_file()
        {
            self.export_options.open = false;
            let p = self.doc.p.clone();
            let i = self.doc.ep;
            let root = self.doc.root().to_owned();
            let progress = self.progress.clone();
            self.job_as(TaskKind::Export, move || {
                let used = media::export(&root, &p, &p["episodes"][i], &dest, progress, settings)?;
                Ok(Finished::Video(dest, used))
            });
        }
        Ok(true)
    }
    pub(super) fn playback(&mut self) -> Result<()> {
        if self.playing.is_some() {
            self.stop();
            return Ok(());
        }
        self.setup = false;
        self.sync_range();
        let region = self.region();
        if let Some((a, b)) = region {
            if self.time < a || self.time >= b {
                self.time = a;
            }
        } else if self.time >= length(self.doc.scene()) - 0.1 {
            self.time = 0.;
        }
        let ep = &self.doc.p["episodes"][self.doc.ep];
        let base = arr(ep, "scenes")
            .iter()
            .take(self.doc.sc)
            .map(length)
            .sum::<f32>();
        let offset = base + self.time;
        let bounds = region.map(|(a, b)| (base + a, base + b));
        match Mix::episode(self.doc.root(), &self.doc.p, ep).and_then(|m| {
            m.play(
                offset,
                self.player.speed,
                self.player.audio_gain.clone(),
                bounds,
            )
        }) {
            Ok(stream) => self.audio = stream,
            Err(e) => self.status = format!("静音预览 · {e}"),
        }
        self.playing = Some((Instant::now(), offset));
        Ok(())
    }
    pub(super) fn tick(&mut self, ui: &Ui) -> Result<()> {
        if let Some(rx) = &self.export_options.tools.events {
            for message in rx.try_iter() {
                self.status = message;
            }
        }
        if self.scrub.worker.as_ref().is_some_and(|w| w.is_finished()) {
            if let Ok(Err(err)) = self.scrub.worker.take().unwrap().join() {
                self.status = format!("试听不可用 · {err}");
            }
        }
        let (focused, down) = ui.input(|i| (i.focused, i.pointer.primary_down()));
        if !focused
            || !down
            || self.timeline_script
            || !self.scrub.enabled
            || self.playing.is_some()
        {
            if let Some(pos) = self.scrub.active.take() {
                pos.store(u32::MAX, std::sync::atomic::Ordering::Relaxed);
            }
            self.scrub.last = None;
            if std::mem::take(&mut self.scrub.resume)
                && focused
                && !down
                && self.playing.is_none()
                && self.time < length(self.doc.scene())
            {
                self.playback()?;
            }
        }
        if let Some((start, offset)) = self.playing {
            let mut t = start.elapsed().as_secs_f32() * 1000. * self.player.speed + offset;
            let list = arr(&self.doc.p["episodes"][self.doc.ep], "scenes");
            if let Some((a, b)) = self.region() {
                let base = list.iter().take(self.doc.sc).map(length).sum::<f32>();
                t = base + a + (t - base - a).max(0.).rem_euclid(b - a);
            }
            let mut i = 0;
            while i + 1 < list.len() && t >= length(&list[i]) {
                t -= length(&list[i]);
                i += 1;
            }
            if i != self.doc.sc {
                self.doc.select(self.doc.ep, i);
            }
            let end = length(self.doc.scene());
            self.time = t.min(end);
            if t >= end {
                self.stop();
                if self.player.looping {
                    self.doc.select(self.doc.ep, 0);
                    self.time = 0.;
                    self.playback()?;
                }
            }
            ui.ctx().request_repaint();
        }
        if let Some(rx) = &self.worker {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
            match rx.try_recv() {
                Ok(r) => {
                    self.finish_task();
                    match r? {
                        Finished::Import(batch) => {
                            self.importing = Some(import::Dialog::new(batch, self.source));
                            self.status = "请确认导入的素材".into();
                        }
                        Finished::Edit(changes) => {
                            self.doc.accepted(&changes)?;
                            self.status = format!("已更新 {} 个场景，可以撤销", changes.len());
                            self.invalidate_stage();
                        }
                        Finished::Shared(p) => self.status = format!("已打包 {}", p.display()),
                        Finished::Preview(plan, delta) => self.confirm_share(plan, delta),
                        Finished::Batch(report) => {
                            self.export_options.tools.events = None;
                            self.status = report;
                        }
                        Finished::Video(p, codec) => {
                            self.status = format!("已导出 · {} · {}", codec.label(), p.display())
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.finish_task();
                    self.status = "后台任务异常结束".into();
                }
                _ => {}
            }
        }
        Ok(())
    }
}
