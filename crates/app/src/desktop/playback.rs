use super::*;
#[path = "playback/preview_audio.rs"]
mod preview_audio;
#[path = "playback/sequence.rs"]
mod sequence;
#[path = "export_tools.rs"]
mod tools;
use media::{Detection, Encoder, Quality, Speed};
use sequence::Sequence;
#[derive(Default)]
pub(super) struct ExportOptions {
    open: bool,
    marked_only: bool,
    tools: tools::Tools,
    monitor: tools::Monitor,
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
    pub(super) resume: Option<PreviewMode>,
    active: Option<Arc<AtomicU32>>,
    last: Option<Instant>,
    worker: Option<std::thread::JoinHandle<Result<()>>>,
    preparing: Option<preview_audio::Pending>,
    sequence: Option<Sequence>,
    mode: PreviewMode,
}
impl Scrub {
    pub(super) fn stop_playback(&mut self) {
        self.preparing = None;
        self.sequence = None;
        self.resume = None;
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum PreviewMode {
    #[default]
    Audio,
    Quick,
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
        if self.scrub.preparing.is_some() {
            return;
        }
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

    pub(super) fn export(&mut self) -> Result<()> {
        self.doc.save()?;
        self.export_options.open = true;
        self.export_options.marked_only = false;
        self.export_options
            .tools
            .open(self.view.as_ref().map(|v| &v.stage));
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
        let (active, retry) = self
            .export_options
            .monitor
            .dialog(ui, self.worker.is_some());
        if let Some(request) = retry {
            self.start_export_request(request);
        }
        if active || self.preview_audio_dialog(ui) {
            return Ok(true);
        }
        if !self.export_options.open {
            return Ok(false);
        }
        self.detect_encoders();
        let scenes = arr(&self.doc.p["episodes"][self.doc.ep], "scenes");
        let base = scenes.iter().take(self.doc.sc).map(length).sum::<f32>();
        let marked = self
            .tools
            .range
            .bounds(
                n(&self.doc.p["meta"], "fps", 25.).clamp(1., 120.),
                length(self.doc.scene()),
            )
            .map(|(a, b)| (base + a, base + b));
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
                        ui.add_enabled_ui(marked.is_some(), |ui| {
                            ui.checkbox(
                                &mut opts.marked_only,
                                "仅导出 I–O 区间（含出点，仅单次导出）",
                            );
                        })
                        .response
                        .on_hover_text("在时间轴按 I 和 O 标记当前场景的入点与出点");
                        let ms = if opts.marked_only {
                            marked.map_or(0., |(a, b)| b - a)
                        } else {
                            scenes.iter().map(length).sum::<f32>()
                        };
                        if prores {
                            ui.weak(format!(
                                "输出 {:.3} 秒 · HQ 母版，文件较大，大小随内容变化",
                                ms / 1000.
                            ));
                        } else if matches!(opts.settings.quality, Quality::Cq(_)) {
                            ui.colored_label(
                                appearance::ACCENT,
                                format!("输出 {:.3} 秒   ·   恒定质量，大小随内容变化", ms / 1000.),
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
                                format!("输出 {:.3} 秒   ·   预计大小 {size}", ms / 1000.),
                            );
                            ui.weak("按目标码率估算，实际大小取决于画面和声音复杂度。");
                        }
                        ui.add_space(6.);
                        ui.horizontal(|ui| {
                            can_queue = ready && !changed && !opts.marked_only;
                            start = ui
                                .add_enabled(
                                    ready && !changed && (!opts.marked_only || marked.is_some()),
                                    e::Button::new("选择保存位置…"),
                                )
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
            let request = tools::Request::batch(jobs, &dir, &self.doc.p, self.doc.root());
            self.start_export_request(request);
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
            let window = if opts.marked_only { marked } else { None };
            opts.open = false;
            let request = tools::Request::single(
                self.doc.ep,
                dest,
                settings,
                &self.doc.p,
                self.doc.root(),
                window,
            );
            self.start_export_request(request);
        }
        Ok(true)
    }
    pub(super) fn playback(&mut self) -> Result<()> {
        if self.preview_active() {
            let preparing = self.preview_preparing();
            self.stop();
            self.status = if preparing {
                "已取消预览准备"
            } else {
                "预览已暂停"
            }
            .into();
            return Ok(());
        }
        self.begin_playback(PreviewMode::Audio, true)
    }

    pub(super) fn quick_preview(&mut self) -> Result<()> {
        let was_quick = self.playing_mode() == Some(PreviewMode::Quick);
        self.stop();
        if was_quick {
            self.status = "预览已暂停".into();
        } else {
            self.begin_playback(PreviewMode::Quick, false)?;
        }
        Ok(())
    }

    pub(super) fn play_episode_from_start(&mut self) -> Result<()> {
        self.stop();
        self.tools.range.enabled = false;
        self.select_playback_scene(0);
        self.time = 0.;
        self.begin_playback(PreviewMode::Audio, true)
    }

    pub(super) fn preview_active(&self) -> bool {
        self.playing.is_some() || self.preview_preparing()
    }

    pub(super) fn preview_preparing(&self) -> bool {
        self.scrub.preparing.is_some()
    }

    pub(super) fn playing_mode(&self) -> Option<PreviewMode> {
        self.playing.map(|_| self.scrub.mode)
    }

    fn repeat_episode(&self) -> bool {
        self.player.looping && self.edit.once.is_none()
    }

    pub(super) fn begin_playback(&mut self, mode: PreviewMode, prompt: bool) -> Result<()> {
        if self.doc.scene().is_null() {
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
        if let Some(pos) = self.scrub.active.take() {
            pos.store(u32::MAX, Ordering::Relaxed);
        }
        let scenes = arr(&self.doc.p["episodes"][self.doc.ep], "scenes");
        let sequence = Sequence::new(scenes);
        let offset = sequence.start(self.doc.sc) + self.time;
        self.scrub.mode = mode;
        self.scrub.sequence = Some(sequence);
        match mode {
            PreviewMode::Audio => {
                if let Err(err) = self.prepare_audio(region, prompt) {
                    self.stop();
                    return Err(err);
                }
            }
            PreviewMode::Quick => {
                self.playing = Some((Instant::now(), offset));
                self.status = "正在快速预览 · 静音".into();
            }
        }
        Ok(())
    }

    fn select_playback_scene(&mut self, scene: usize) {
        if self.doc.sc == scene {
            return;
        }
        self.doc.select(self.doc.ep, scene);
        self.tools.reset_scene();
        self.edit.locked.clear();
        self.edit.passthrough.clear();
        self.edit.grouping = false;
        self.edit.record = None;
        self.group.clear();
        self.path_editor = None;
        self.drag = None;
        self.confirm = false;
        self.invalidate_stage();
    }

    fn update_playback_position(&mut self, elapsed: f32) {
        let Some(sequence) = &self.scrub.sequence else {
            return;
        };
        let scenes = arr(&self.doc.p["episodes"][self.doc.ep], "scenes");
        if !sequence.matches(scenes, self.doc.sc) {
            self.stop_changed_preview();
            return;
        }
        if let Some(bounds) = self.region() {
            self.time = loop_position(elapsed - sequence.start(self.doc.sc), bounds);
        } else if let Some((scene, time, finished)) =
            sequence.position(elapsed, self.repeat_episode())
        {
            if scene != self.doc.sc && !sequence.matches(scenes, scene) {
                self.stop_changed_preview();
                return;
            }
            self.select_playback_scene(scene);
            self.time = time;
            if finished {
                self.time = length(self.doc.scene());
                self.stop();
                self.status = "预览结束".into();
            }
        }
        let mut end = 0.;
        let blocks = arr(self.doc.scene(), "script");
        let block = blocks.iter().position(|block| {
            end += duration(block);
            self.time < end
        });
        self.doc.block = block.unwrap_or_else(|| blocks.len().saturating_sub(1));
    }

    fn stop_changed_preview(&mut self) {
        self.stop();
        self.status = "场景顺序或时长已更改，请重新预览".into();
    }

    pub(super) fn tick(&mut self, ui: &Ui) -> Result<()> {
        self.export_options.monitor.poll();
        self.tick_preview_audio(ui);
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
            if let Some(mode) = self.scrub.resume.take()
                && focused
                && !down
                && !self.timeline_script
                && !self.preview_active()
                && self.time < length(self.doc.scene())
            {
                self.begin_playback(mode, true)?;
            }
        }
        if let Some((start, offset)) = self.playing {
            let elapsed = start.elapsed().as_secs_f32() * 1000. * self.player.speed + offset;
            self.stop_at_boundary();
            if self.playing.is_some() {
                self.update_playback_position(elapsed);
            } else {
                self.status = "预览结束".into();
            }
            ui.ctx().request_repaint();
        }
        if let Some(rx) = &self.worker {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
            match rx.try_recv() {
                Ok(r) => {
                    self.finish_task();
                    if let Err(err) = &r {
                        self.models.finish_speech(Err(anyhow::anyhow!("{err:#}")));
                    }
                    match r? {
                        Finished::Mounted(path, picker) => self.mounted(path, picker)?,
                        Finished::Placed(item) => self.finish_placement(item)?,
                        Finished::MediaIndex(picker) => {
                            self.media_picker = Some(picker);
                            self.status = "请选择图片或序列范围".into();
                        }
                        Finished::Import(batch) => {
                            self.importing = Some(import::Dialog::new(batch, self.source));
                            self.status = "请确认导入的素材".into();
                        }
                        Finished::Edit(changes) => {
                            let applied = self.doc.accepted(&changes);
                            self.models.finish_speech(
                                applied
                                    .as_ref()
                                    .map(|_| ())
                                    .map_err(|e| anyhow::anyhow!("{e:#}")),
                            );
                            applied?;
                            self.status = format!("已更新 {} 个场景，可以撤销", changes.len());
                            self.invalidate_stage();
                        }
                        Finished::Shared(p) => self.status = format!("已打包 {}", p.display()),
                        Finished::Preview(plan, delta) => self.confirm_share(plan, delta),
                        Finished::Batch(report) => self.status = report,
                        Finished::Video(p, codec) => {
                            self.status = format!("已导出 · {} · {}", codec.label(), p.display())
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.finish_task();
                    self.models
                        .finish_speech(Err(anyhow::anyhow!("后台任务异常结束")));
                    self.status = "后台任务异常结束".into();
                }
                _ => {}
            }
        }
        Ok(())
    }
}

fn loop_position(local: f32, (start, end): (f32, f32)) -> f32 {
    start + (local - start).max(0.).rem_euclid(end - start)
}

#[test]
fn loop_stays_in_scene_and_preserves_overshoot() {
    let bounds = (120., 160.);
    assert_eq!(loop_position(0., bounds), 120.);
    assert_eq!(loop_position(159., bounds), 159.);
    assert_eq!(loop_position(160., bounds), 120.);
    assert_eq!(loop_position(247., bounds), 127.);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn studio() -> Studio {
        let mut studio = Studio::default();
        studio.doc.p = json!({"episodes": [
            {"scenes": [
                {"id": "a", "script": [{"type": "action", "duration": 100}]},
                {"id": "b", "script": [
                    {"type": "action", "duration": 40},
                    {"type": "action", "duration": 120}
                ]}
            ]},
            {"scenes": [{"id": "other"}]}
        ]});
        studio
    }

    #[test]
    fn quick_preview_skips_audio_and_moves_scene_and_block_without_editing_project() -> Result<()> {
        let mut studio = studio();
        let project = studio.doc.p.clone();
        studio.time = 50.;
        studio.zoom = 2.;
        studio.group.insert("old-selection".into());
        studio.doc.object = "old-selection".into();
        studio.quick_preview()?;
        let clock = studio.playing;
        assert_eq!(clock.map(|(_, offset)| offset), Some(50.));
        assert!(studio.audio.is_none());
        assert!(!studio.preview_preparing());

        studio.update_playback_position(150.);
        assert_eq!((studio.doc.ep, studio.doc.sc, studio.doc.block), (0, 1, 1));
        assert_eq!(studio.time, 50.);
        assert_eq!(studio.playing, clock);
        assert!(studio.group.is_empty() && studio.doc.object.is_empty());
        assert_eq!(studio.zoom, 2.);

        studio.update_playback_position(260.);
        assert!(studio.playing.is_none());
        assert_eq!((studio.doc.ep, studio.doc.sc), (0, 1));
        assert_eq!(studio.time, 160.);
        assert_eq!(studio.doc.p, project);
        assert!(studio.doc.undo.is_empty());
        Ok(())
    }

    #[test]
    fn episode_loop_reuses_clock_and_quick_toggle_pauses() -> Result<()> {
        let mut studio = studio();
        studio.doc.select(0, 1);
        studio.player.looping = true;
        studio.quick_preview()?;
        let clock = studio.playing;
        studio.update_playback_position(270.);
        assert_eq!((studio.doc.sc, studio.time), (0, 10.));
        assert_eq!(studio.playing, clock);
        studio.quick_preview()?;
        assert!(!studio.preview_active());
        assert_eq!(studio.time, 10.);
        Ok(())
    }

    #[test]
    fn marked_range_takes_precedence_over_episode_loop() -> Result<()> {
        let mut studio = studio();
        studio.doc.select(0, 1);
        studio.sync_range();
        studio.tools.range.start = Some(1);
        studio.tools.range.end = Some(2);
        studio.tools.range.enabled = true;
        studio.player.looping = true;
        studio.quick_preview()?;
        assert_eq!(studio.time, 40.);
        studio.update_playback_position(227.);
        assert_eq!((studio.doc.sc, studio.time), (1, 47.));
        Ok(())
    }

    #[test]
    fn once_boundary_stops_before_episode_scene_handoff() -> Result<()> {
        let mut studio = studio();
        studio.player.looping = true;
        studio.quick_preview()?;
        studio.edit.once = Some(("a".into(), 100.));
        studio.playing = Some((Instant::now(), 105.));
        let ctx = e::Context::default();
        let mut result = Ok(());
        ctx.run_ui(e::RawInput::default(), |ui| result = studio.tick(ui))
            .drop_without_applying_deltas();
        result?;
        assert!(!studio.preview_active());
        assert_eq!(studio.doc.sc, 0);
        assert!(studio.time > 99. && studio.time < 100.);
        Ok(())
    }

    #[test]
    fn playback_stops_when_the_next_scene_no_longer_matches_the_snapshot() -> Result<()> {
        let mut studio = studio();
        studio.quick_preview()?;
        studio.doc.p["episodes"][0]["scenes"][1]["script"][0]["duration"] = json!(20);
        studio.update_playback_position(150.);
        assert!(!studio.preview_active());
        assert_eq!(studio.doc.sc, 0);
        Ok(())
    }
}
