mod appearance;
pub(crate) mod assets;
mod assets_manager;
mod assist;
mod beats;
mod canvas;
mod capture_motion;
mod chat;
mod commands;
mod edit_tools;
mod import;
mod import_report;
mod import_screenplay;
pub(crate) mod inspector;
mod interpolate;
pub(crate) mod library;
mod local_state;
mod mcp_status;
mod menu;
mod menu_edit;
mod models;
pub(crate) mod motion;
mod nodes;
mod notices;
mod panels;
mod performance;
mod playback;
mod plugins;
mod production;
mod recovery;
mod safeguards;
mod settings;
mod sharing;
#[cfg(all(test, windows))]
pub(crate) use sharing::choose_conflict;
mod source_editor;
mod speaker_camera;
mod stage_smoke;
mod startup;
mod startup_view;
mod taskbar;
mod timeline_panel;
mod tool_column;
mod tool_icons;
mod transport;
mod tray;
mod video_overlay;
mod waveform;
pub(crate) mod workbench;
mod workspace;
mod workspace_layout;
use crate::{
    agent,
    document::*,
    editor::*,
    media::{self, Mix},
    render::{
        Renderer,
        stage::{Layout, Request as StageRequest, Stage},
    },
    timeline::*,
};
use anyhow::{Context, Result, ensure};
use egui::{self as e, Color32 as C, Pos2, Rect, RichText as R, Sense, Stroke, Ui, pos2, vec2};
use serde_json::{Value as V, json};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use workspace_layout::PanelId;
const MINT: C = C::from_rgb(98, 221, 187);
const LILAC: C = C::from_rgb(176, 156, 245);
const INK: C = C::from_rgb(25, 27, 32);
const PANEL: C = C::from_rgb(29, 33, 43);
const LIBRARY_MIN: f32 = 180.;

const INSPECTOR_DEFAULT: f32 = 332.;
const INSPECTOR_MIN: f32 = 230.;
const PLAYER_MIN_WIDTH: f32 = 384.;
const PLAYER_MIN_HEIGHT: f32 = 348.;
const TIMELINE_MIN: f32 = 175.;
const TASK_PROGRESS_DELAY: Duration = Duration::from_millis(180);
const TASK_TEXT_SIZE: f32 = 12.;
const TASK_ICON_SIZE: f32 = 14.;
const TASK_BAR_MAX_WIDTH: f32 = 160.;
const TASK_BAR_MIN_WIDTH: f32 = 48.;
const TASK_BAR_HEIGHT: f32 = 10.;
const TASK_STATUS_MIN_WIDTH: f32 = 80.;
const TASK_ENCODING_LABEL: &str = "等待编码完成…";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TaskKind {
    Generic,
    Speech,
    Export,
}

impl TaskKind {
    fn label(self) -> &'static str {
        match self {
            Self::Generic => "正在处理…",
            Self::Speech => "正在合成语音…",
            Self::Export => "正在渲染视频",
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct ActiveTask {
    kind: TaskKind,
    started: Instant,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TaskDisplay {
    Hidden,
    Indeterminate(TaskKind),
    Export(u32),
    WaitingForEncoder,
}

fn task_display(kind: TaskKind, elapsed: Duration, progress: u32, running: bool) -> TaskDisplay {
    if !running || elapsed < TASK_PROGRESS_DELAY {
        return TaskDisplay::Hidden;
    }
    match kind {
        TaskKind::Generic | TaskKind::Speech => TaskDisplay::Indeterminate(kind),
        TaskKind::Export if progress >= 100 => TaskDisplay::WaitingForEncoder,
        TaskKind::Export => TaskDisplay::Export(progress),
    }
}

fn text_width(ui: &Ui, text: &str, font: e::FontId) -> f32 {
    ui.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap(text.to_owned(), font, C::WHITE)
            .size()
            .x
    })
}

fn bounded_panel_content<R>(ui: &mut Ui, show: impl FnOnce(&mut Ui) -> R) -> R {
    // Only the splitter determines the size. Long labels and expanded sections
    // can use a scroll area, but must never move the splitter by themselves.
    let bounds = ui.available_rect_before_wrap();
    ui.take_available_space();
    let mut content = ui.new_child(e::UiBuilder::new().id_salt("contents").max_rect(bounds));
    content.shrink_clip_rect(bounds);
    show(&mut content)
}
fn button(ui: &mut Ui, label: &str) -> bool {
    ui.add(elegance::Button::new(label)).clicked()
}
fn save_dialog() -> rfd::FileDialog {
    rfd::FileDialog::new().add_filter("AnimationAgent", &["aaproj"])
}
fn anime_dialog() -> rfd::FileDialog {
    rfd::FileDialog::new()
        .add_filter("AnimationAgent", &["aaproj", "aapack", "anime"])
        .add_filter("FAA工程文件", &["anime"])
}
enum Finished {
    MediaIndex(import::Picker),
    Mounted(PathBuf, import::Picker),
    Placed(import::Placement),
    Import(crate::project::imports::Batch),
    Edit(Vec<(V, V)>),
    Video(PathBuf, media::Encoder),
    Batch(String),
    Preview(crate::project::share::Plan, bool),
    Shared(PathBuf),
}
struct View {
    stage: Stage,
    node_image: Option<e::TextureHandle>,
    id: e::TextureId,
    owner: egui_wgpu::RenderState,
}
impl Drop for View {
    fn drop(&mut self) {
        self.owner.renderer.write().free_texture(&self.id);
    }
}
#[derive(Default)]
struct Studio {
    safeguards: safeguards::Guard,
    production: Option<production::Tool>,
    manager: assets_manager::Manager,
    motion_capture: capture_motion::Recorder,
    personal: assets::personal::Panel,
    edit: edit_tools::EditTools,
    tools: assist::Tools,
    performance: performance::Panel,
    notices: notices::Notices,
    recovery: recovery::Center,
    taskbar: taskbar::Taskbar,
    tray: tray::Tray,
    batch_progress: Option<(Arc<AtomicU32>, u32)>,
    pending_http: Option<(PathBuf, u16)>,
    mcp_status: mcp_status::Status,
    startup: Option<startup::Startup>,
    source_editor: source_editor::Source,
    startup_smoke_frame: Option<u64>,
    timings: startup::Timings,
    doc: Document,
    importing: Option<import::Dialog>,
    mounts: import::Mounts,
    media_picker: Option<import::Picker>,
    import_report: import_report::State,
    import_screenplay: Option<import_screenplay::State>,
    pending_screenplay_import: Option<PathBuf>,
    view: Option<View>,
    workspace: workspace::Workspace,
    filter: String,
    layer_filter: String,
    status: String,
    targets: BTreeSet<String>,
    clipboard: Option<V>,
    recent: Vec<PathBuf>,
    group: BTreeSet<String>,
    chat: chat::Chat,
    models: models::Center,
    preferences: settings::Preferences,
    keymap: commands::Keymap,
    about_open: bool,
    help: Option<aa_markdown_ui::HelpCenter>,
    markdown: Option<aa_markdown_ui::Reader>,
    video_overlay_draft: Option<V>,
    video_overlay: video_overlay::Preview,
    window_title: String,
    palette: commands::Palette,
    inspector_hidden: bool,
    player: transport::PreviewControls,
    timeline_script: bool,
    script_search: String,
    timeline_snap: bool,
    scrub: playback::Scrub,
    export_options: playback::ExportOptions,
    timeline_grid: bool,
    time: f32,
    playing: Option<(Instant, f32)>,
    audio: Option<cpal::Stream>,
    setup: bool,
    worker: Option<mpsc::Receiver<Result<Finished>>>,
    progress: Arc<AtomicU32>,
    task: Option<ActiveTask>,
    voice: u32,
    endpoint: String,
    last_change: Option<Instant>,
    smoke: bool,
    zoom: f32,
    pan: e::Vec2,
    drag: Option<canvas::Drag>,
    source: usize,
    confirm: bool,
    path_editor: Option<crate::workbench::PathEditor>,
    presence: Option<(PathBuf, std::fs::File)>,
    #[cfg(feature = "smoke-sp04")]
    sp04_capture_ready: bool,
    #[cfg(feature = "smoke-sp04")]
    sp04_applied: bool,
    #[cfg(feature = "smoke-sp04")]
    sp04_undo_done: bool,
}
impl Studio {
    fn open(&mut self, path: &Path, new: bool) -> Result<()> {
        self.save_with_recovery()?;
        if new {
            create(path)?
        }
        let unpacked;
        let path = if path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("aapack"))
        {
            if !self.doc.p.is_null() && crate::project::merge::embedded(path)? {
                match sharing::merge_or_extract() {
                    Some(true) => return self.merge_pack(path),
                    Some(false) => {}
                    None => return Ok(()),
                }
            }
            let Some(result) = sharing::extract(path)? else {
                return Ok(());
            };
            unpacked = result;
            &unpacked
        } else {
            path
        };
        let doc = Document::open_desktop(path)?;
        self.chat.init();
        self.install_document(doc);
        Ok(())
    }
    fn remember_project(&mut self, path: &Path) {
        if !path.as_os_str().is_empty() {
            self.recent.retain(|p| p != path);
            self.recent.insert(0, path.to_owned());
            self.recent.truncate(8);
            self.save_recent();
        }
    }
    fn install_document(&mut self, doc: Document) {
        self.remember_project(&doc.path);
        self.clipboard = None;
        self.chat.attach(&doc.path);
        self.import_screenplay = None;
        self.import_report = Default::default();
        self.last_change = None;
        self.doc = doc;
        self.script_search.clear();
        self.layer_filter.clear();
        self.stop();
        self.reset();
        self.targets.clear();
        self.status = if self.doc.import_only {
            "已打开FAA工程文件，首次保存将创建同目录 .aaproj 副本"
        } else {
            "已打开"
        }
        .into();
        self.workspace.hand = false;
        self.drag = None;
        self.path_editor = None;
        if let Some(v) = &mut self.view {
            v.stage.clear();
        }
        self.sync_presence();
    }
    fn sync_presence(&mut self) {
        let target = (!self.doc.path.as_os_str().is_empty()).then(|| self.doc.path.clone());
        if self.presence.as_ref().map(|(path, _)| path) == target.as_ref() {
            return;
        }
        self.presence = None;
        if let Some(path) = target {
            self.presence = screenplay_core::handoff::hold_project_presence(&path)
                .ok()
                .map(|file| (path, file));
        }
    }
    fn invalidate_stage(&mut self) {
        if let Some(v) = &mut self.view {
            v.stage.invalidate();
        }
    }
    fn reset(&mut self) {
        self.edit = Default::default();
        self.tools.reset_scene();
        self.time = 0.;
        self.setup = true;
        self.group.clear();
        self.path_editor = None;
        self.zoom = 1.;
        self.pan = e::Vec2::ZERO;
        self.drag = None;
        self.invalidate_stage();
    }
    fn stop(&mut self) {
        self.scrub.cancel_preparation();
        self.edit.once = None;
        self.audio = None;
        self.playing = None;
    }
    fn job(&mut self, work: impl FnOnce() -> Result<Finished> + Send + 'static) {
        if self.worker.is_some() {
            return;
        }
        let report = self.import_report.listen();
        self.job_as(TaskKind::Generic, move || {
            let result = work()?;
            if let Finished::Import(batch) = &result {
                let _ = report.send(import_report::snapshot(batch));
            }
            Ok(result)
        });
    }
    fn job_as(&mut self, kind: TaskKind, work: impl FnOnce() -> Result<Finished> + Send + 'static) {
        if self.worker.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.worker = Some(rx);
        self.begin_task(kind);
        let tray = self.tray.clone();
        std::thread::spawn(move || {
            let result = work();
            tray.finished(&result);
            let _ = tx.send(result);
        });
    }
    fn begin_task(&mut self, kind: TaskKind) {
        self.progress.store(0, Ordering::Relaxed);
        self.task = Some(ActiveTask {
            kind,
            started: Instant::now(),
        });
    }
    fn finish_task(&mut self) {
        self.worker = None;
        self.task = None;
        self.batch_progress = None;
        self.progress.store(0, Ordering::Relaxed);
    }
    fn task_view(&self) -> TaskDisplay {
        let Some(task) = self.task.as_ref() else {
            return TaskDisplay::Hidden;
        };
        task_display(
            task.kind,
            task.started.elapsed(),
            self.progress.load(Ordering::Relaxed),
            self.worker.is_some(),
        )
    }
    fn status_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.;
            let display = self.task_view();
            let chatting = self.chat.busy();
            let gap = ui.spacing().item_spacing.x;
            let task_font = e::FontId::proportional(TASK_TEXT_SIZE);
            let body_font = ui
                .style()
                .text_styles
                .get(&e::TextStyle::Body)
                .cloned()
                .unwrap_or_else(|| e::FontId::proportional(14.));
            let task_width = if chatting {
                TASK_ICON_SIZE + gap + text_width(ui, "Agent 回复中", body_font.clone())
            } else {
                match display {
                    TaskDisplay::Hidden => 0.,
                    TaskDisplay::Indeterminate(kind) => {
                        TASK_ICON_SIZE + gap + text_width(ui, kind.label(), task_font.clone())
                    }
                    TaskDisplay::WaitingForEncoder => {
                        TASK_ICON_SIZE
                            + gap
                            + text_width(ui, TASK_ENCODING_LABEL, task_font.clone())
                    }
                    TaskDisplay::Export(percent) => {
                        let percent = format!("{percent}%");
                        text_width(ui, TaskKind::Export.label(), task_font.clone())
                            + gap
                            + TASK_BAR_MIN_WIDTH
                            + gap
                            + text_width(ui, &percent, task_font.clone())
                    }
                }
            };
            let stats = (!self.doc.p.is_null()).then(|| {
                format!(
                    "{} fps   ·   {} 图层",
                    self.doc.p["meta"]["fps"],
                    self.doc.objs().len()
                )
            });
            let stats_width = stats
                .as_deref()
                .map_or(0., |text| text_width(ui, text, body_font.clone()));
            let full_width = (ui.available_width() - 200.).max(0.);
            let show_stats = stats.is_some()
                && full_width >= stats_width + gap + task_width + gap + TASK_STATUS_MIN_WIDTH;
            let left_width = if show_stats {
                (full_width - stats_width - gap).max(0.)
            } else {
                full_width
            };
            ui.allocate_ui_with_layout(
                vec2(left_width, ui.available_height()),
                e::Layout::left_to_right(e::Align::Center),
                |ui| {
                    if chatting {
                        ui.add(e::Spinner::new().size(TASK_ICON_SIZE));
                        if ui
                            .link("Agent 回复中")
                            .on_hover_text("显示 Agent 面板，查看进度或停止任务")
                            .clicked()
                        {
                            self.inspector_hidden = false;
                            self.workspace.request(PanelId::Agent);
                        }
                    } else {
                        match display {
                            TaskDisplay::Hidden => {}
                            TaskDisplay::Indeterminate(kind) => {
                                ui.add(e::Spinner::new().size(TASK_ICON_SIZE));
                                ui.label(R::new(kind.label()).size(TASK_TEXT_SIZE));
                            }
                            TaskDisplay::WaitingForEncoder => {
                                ui.add(e::Spinner::new().size(TASK_ICON_SIZE));
                                ui.label(R::new(TASK_ENCODING_LABEL).size(TASK_TEXT_SIZE));
                            }
                            TaskDisplay::Export(percent) => {
                                ui.label(R::new(TaskKind::Export.label()).size(TASK_TEXT_SIZE));
                                let percent_text = format!("{percent}%");
                                let available = ui.available_width();
                                let percent_width =
                                    text_width(ui, &percent_text, task_font.clone());
                                let bar_space =
                                    available - gap - percent_width - gap - TASK_STATUS_MIN_WIDTH;
                                if bar_space >= TASK_BAR_MIN_WIDTH {
                                    ui.add(
                                        e::ProgressBar::new(percent as f32 / 100.)
                                            .desired_width(bar_space.min(TASK_BAR_MAX_WIDTH))
                                            .desired_height(TASK_BAR_HEIGHT)
                                            .fill(appearance::ACCENT),
                                    );
                                }
                                ui.label(R::new(percent_text).size(TASK_TEXT_SIZE));
                            }
                        }
                    }
                    if !chatting && matches!(display, TaskDisplay::Hidden) {
                        self.import_report.button(ui);
                        ui.add(e::Label::new(R::new(&self.status).size(12.)).truncate())
                            .on_hover_text(&self.status);
                    }
                },
            );
            ui.with_layout(e::Layout::right_to_left(e::Align::Center), |ui| {
                if let Err(err) = self.mcp_status.project_button(ui, &self.doc) {
                    self.notices.error(&format!("{err:#}"));
                }
                self.models.queue_button(ui);
                if show_stats && let Some(stats) = stats {
                    ui.weak(stats);
                }
            });
        });
    }
    fn inspector_content(&mut self, ui: &mut Ui, panel: PanelId) -> Result<()> {
        if panel == PanelId::Agent {
            self.chat_ui(ui);
            return Ok(());
        }
        if self.doc.scene().is_null() {
            ui.weak("请先新增场景");
            return Ok(());
        }
        if panel == PanelId::Script {
            if self.edit.preview.is_some() {
                self.preview_panel(ui);
                return Ok(());
            }
            self.models.audio_button(ui, &self.doc);
            let can_speak = self.models.can_speak(&self.doc, None);
            let (selection, batch) = inspector::sidebar::script_list(
                ui,
                &mut self.doc,
                &mut self.script_search,
                can_speak,
            );
            if let Some(selection) = selection {
                self.stop();
                self.doc.block = selection.index;
                self.time = selection.start;
                self.setup = false;
            }
            if batch {
                self.synth(true)?;
            }
            ui.separator();
            let key = st(&self.doc.scene()["script"][self.doc.block], "id").to_owned();
            if !key.is_empty() && self.edit.preview.is_none() && ui.button("编排预览…").clicked()
            {
                self.stop();
                self.edit.original = self.doc.scene()["script"][self.doc.block].clone();
                self.edit.draft = self.edit.original.clone();
                self.edit.preview = Some((
                    st(self.doc.scene(), "id").into(),
                    self.doc.block,
                    self.time,
                    self.setup,
                ));
                self.setup = false;
                self.time = arr(self.doc.scene(), "script")
                    .iter()
                    .take(self.doc.block)
                    .map(duration)
                    .sum();
            }
            if e::ScrollArea::vertical()
                .id_salt(("script-detail", key))
                .show(ui, |ui| {
                    inspector::sidebar::script_detail(
                        ui,
                        &mut self.doc,
                        &mut self.models,
                        &mut self.voice,
                        &mut self.endpoint,
                    )
                })
                .inner?
            {
                self.synth(false)?;
            }
            return Ok(());
        }
        e::ScrollArea::vertical()
            .id_salt(("details", panel))
            .show(ui, |ui| match panel {
                PanelId::Properties | PanelId::Parameters => {
                    if self.edit.record.is_some() {
                        self.recorded_properties(ui)
                    } else {
                        inspector::object_panel(ui, &mut self.doc, self.time)
                    }
                }
                PanelId::Motion => crate::motion::panel(ui, &mut self.doc, &mut self.path_editor),
                _ => unreachable!(),
            })
            .inner
    }
    fn welcome(&mut self, ui: &mut Ui) -> Result<()> {
        const CARD_WIDTH: f32 = 642.;
        let bounds = ui.available_rect_before_wrap();
        let top_left = pos2(
            (bounds.center().x - CARD_WIDTH / 2.).max(bounds.left()),
            (bounds.center().y - 145.).max(bounds.top()),
        );
        ui.scope_builder(
            e::UiBuilder::new().max_rect(Rect::from_min_max(
                top_left,
                pos2(top_left.x + CARD_WIDTH, bounds.bottom()),
            )),
            |ui| {
                elegance::Card::new()
                    .padding(24)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| -> Result<()> {
                            ui.spacing_mut().item_spacing.x = 24.;
                            ui.vertical(|ui| -> Result<()> {
                                ui.set_width(292.);
                                ui.label(
                                    R::new("ANIMATIONAGENT  /  STUDIO")
                                        .size(12.)
                                        .strong()
                                        .color(appearance::ACCENT),
                                );
                                ui.add_space(7.);
                                ui.label(R::new("动画工作台").size(36.).strong());
                                ui.weak("编排场景、为角色配音，用 AI 辅助分镜。");
                                ui.add_space(18.);
                                if ui
                                    .add(
                                        elegance::Button::new("新建动画工程")
                                            .size(elegance::ButtonSize::Large)
                                            .full_width(),
                                    )
                                    .clicked()
                                    && let Some(p) =
                                        save_dialog().set_file_name("新工程.aaproj").save_file()
                                {
                                    self.open(&p, true)?;
                                }
                                if ui
                                    .add(
                                        elegance::Button::new("打开已有工程")
                                            .size(elegance::ButtonSize::Large)
                                            .outline()
                                            .full_width(),
                                    )
                                    .clicked()
                                    && let Some(p) = anime_dialog().pick_file()
                                {
                                    self.open(&p, false)?;
                                }
                                if ui
                                    .add(
                                        e::Button::new(
                                            R::new("体验示例：月亮也加班")
                                                .color(appearance::ACCENT),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    self.open_example()?;
                                }
                                if ui.button("从模板新建…").clicked() {
                                    self.personal.welcome = true;
                                }
                                ui.label(
                                    R::new("也可拖入 .aaproj / .aapack / .anime")
                                        .size(11.)
                                        .color(appearance::MUTED),
                                );
                                Ok(())
                            })
                            .inner?;
                            self.recent_ui(ui)?;
                            Ok(())
                        })
                        .inner
                    })
                    .inner
            },
        )
        .inner
    }
    fn open_example(&mut self) -> Result<()> {
        let dir = std::env::temp_dir().join(uid());
        std::fs::create_dir(&dir)?;
        std::fs::write(
            dir.join("chimes.wav"),
            include_bytes!("../../../../examples/chimes.wav"),
        )?;
        let path = dir.join("stage.aaproj");
        use std::io::Write;
        std::fs::File::create_new(&path)?
            .write_all(include_bytes!("../../../../examples/stage.aaproj"))?;
        self.open(&path, false)?;
        self.workspace.request(PanelId::Layers);
        self.status = "示例位于临时目录，长期保留请使用文件 → 打包与分享 → 完整打包。".into();
        Ok(())
    }
    fn work(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) -> Result<()> {
        self.sync_presence();
        if self.pending_screenplay_import.is_some()
            && self.startup.is_none()
            && !self.doc.p.is_null()
            && let Some(path) = self.pending_screenplay_import.take()
            && let Err(error) = self.begin_screenplay_import(path)
        {
            self.status = format!("{error:#}");
        }
        if let Some(state) = &mut self.import_screenplay {
            state.poll();
            if state.loading() {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(80));
            } else if matches!(
                self.status.as_str(),
                "正在读取剧本设计…" | "正在刷新剧本设计预览…"
            ) {
                self.status = if state.has_plan() {
                    "导入预览已生成".into()
                } else {
                    "导入预览生成失败".into()
                };
            }
        }
        #[cfg(feature = "smoke-sp04")]
        self.sp04_smoke();
        self.poll_http(ui);
        let title = if self.doc.p.is_null() {
            "AnimationAgent".to_owned()
        } else {
            format!(
                "{}{} — AnimationAgent",
                st(&self.doc.p["meta"], "name"),
                if self.doc.dirty() { " *" } else { "" }
            )
        };
        let title = if self.safeguards.safe {
            format!("[安全启动 · 已停用用户特效] {title}")
        } else {
            title
        };
        if self.window_title != title {
            ui.ctx()
                .send_viewport_cmd(e::ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }
        e::Panel::top("header")
            .exact_size(workspace_layout::TOP_BAR_HEIGHT)
            .frame(appearance::frame(appearance::CHROME, 12, 4))
            .show(ui, |ui| {
                if self.import_report.open
                    || self.worker.is_some()
                    || self.importing.is_some()
                    || self.import_screenplay.is_some()
                    || self.source_editor.active()
                {
                    ui.disable()
                }
                self.top(ui)
            })
            .inner?;
        if self.source_tabs(ui)? {
            return Ok(());
        }
        self.sync_range();
        if self
            .edit
            .record
            .as_ref()
            .is_some_and(|r| !r.current(&self.doc))
        {
            self.edit.record = None;
        }
        self.stop_at_boundary();
        self.tick(ui)?;
        self.poll_queue(ui);
        self.chat_tick(ui);
        self.preview_tick();
        if !self.doc.warnings.is_empty() {
            e::Panel::top("asset_changes").show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.colored_label(
                        C::YELLOW,
                        format!("注意，{} 个素材与上次确认不符", self.doc.warnings.len()),
                    );
                    if ui.button("查看详情").clicked() {
                        sharing::details(&self.doc.warnings);
                    }
                    ui.label(&self.doc.warnings[0]);
                });
            });
        }
        let reporting = self.import_report.show(ui, self.importing.is_some());
        if self.importing.is_some() && !reporting {
            self.import_dialog(ui)?;
        }
        self.screenplay_import_dialog(ui)?;
        let busy = reporting
            || self.worker.is_some()
            || self.importing.is_some()
            || self.import_screenplay.is_some();
        if busy {
            ui.disable();
        }
        let chatting = self.chat.busy();
        let busy = busy || chatting;
        if !busy && !self.palette.is_open() && !self.settings_active() {
            let mut imports = vec![];
            let mut sounds = vec![];
            for file in ui.input(|i| i.raw.dropped_files.clone()) {
                {
                    let path = file.path();
                    if path.extension().is_some_and(|e| {
                        e.eq_ignore_ascii_case("aapack")
                            || e.eq_ignore_ascii_case("anime")
                            || e.eq_ignore_ascii_case("aaproj")
                    }) {
                        self.open(path, false)?
                    } else if !self.doc.scene().is_null() {
                        if assets::batch::audio(path) {
                            sounds.push(path.to_owned());
                            continue;
                        }
                        if import::advanced(path) {
                            imports.push(path.to_owned());
                            continue;
                        }
                        self.doc
                            .import(path, ["prop", "background", "expression"][self.source])?;
                        self.workspace.request(PanelId::Layers);
                        self.workspace.request(PanelId::Properties);
                        self.setup = true;
                    }
                }
            }
            if !sounds.is_empty() {
                let scope = e::Id::unique(("asset-manager", self.doc.asset_path()));
                assets::batch::dropped(ui, scope, sounds)?;
                self.workspace.request(PanelId::Assets);
            }
            if !imports.is_empty() {
                self.begin_import(imports, false);
            }
        }
        if !self.doc.p.is_null() {
            let scope = e::Id::unique(("asset-manager", self.doc.asset_path()));
            assets::batch::preview(ui, scope, &mut self.doc, &mut self.status);
            inspector::poll_still(ui, &mut self.doc, &mut self.status)?;
        }
        self.production_window(ui);
        let overlay_active = reporting
            || self.import_screenplay.is_some()
            || self.settings_dialog(ui)
            || self.video_overlay_dialog(ui)
            || self.export_dialog(ui)?
            || self.models.queue_dialog(ui, &mut self.doc)
            || self.markdown_dialog(ui)
            || self.about_dialog(ui)
            || self.palette_ui(ui)?;
        e::Panel::bottom("status")
            .exact_size(workspace_layout::STATUS_BAR_HEIGHT)
            .frame(appearance::frame(appearance::CHROME, 12, 2))
            .show(ui, |ui| self.status_bar(ui));
        if !overlay_active
            && !self.recovery.open
            && !self.tools.jump_open
            && self.can_run_commands()
            && !self.safeguards.blocks_shortcuts(ui.ctx())
        {
            self.range_keys(ui);
            self.command_shortcuts(ui)?;
        }
        if self.doc.p.is_null() {
            return e::CentralPanel::default()
                .show(ui, |ui| self.welcome(ui))
                .inner;
        }
        if !overlay_active
            && !self.recovery.open
            && !self.tools.jump_open
            && self.can_run_commands()
            && !self.safeguards.blocks_shortcuts(ui.ctx())
        {
            use commands::{Action, Command};
            let delete = self.keymap.hit(ui, Action::Cmd(Command::Remove));
            let (dx, dy) = self.keymap.movement(ui);
            if let Some(path) = &mut self.path_editor {
                let exit = self.keymap.hit(ui, Action::Exit);
                if exit {
                    self.path_editor = None;
                } else if dx != 0. || dy != 0. || delete {
                    path.edit_selected(&mut self.doc, dx, dy, delete);
                }
            } else if let Some(i) = self.doc.selected() {
                if delete {
                    if self.edit.record.is_some() {
                        self.status = "请先结束录制再删除布景对象".into();
                    } else {
                        self.doc.remove_object(i)?;
                    }
                } else {
                    if dx != 0. || dy != 0. {
                        let old = self
                            .edit
                            .record
                            .as_ref()
                            .map_or_else(|| self.doc.objs()[i].clone(), |r| r.pose(&self.doc, i));
                        let mut staged = old.clone();
                        let o = if self.edit.record.is_some() {
                            &mut staged
                        } else {
                            &mut self.doc.scene_mut()["setup"]["objects"][i]
                        };
                        o["x"] = json!(n(o, "x", 0.) + dx);
                        o["y"] = json!(n(o, "y", 0.) + dy);
                        if let Some(r) = &self.edit.record {
                            r.transform(&mut self.doc, &old, &staged)?;
                        }
                    }
                }
            }
        }
        if !self.edit.focus {
            self.workspace_ui(ui)?;
        }
        nodes::display(ui, self.view.as_mut());
        e::CentralPanel::default()
            .frame(appearance::frame(INK, 12, 9))
            .show(ui, |ui| {
                if self.chat.busy() {
                    ui.disable()
                }
                self.canvas(ui, frame.wgpu_render_state().context("无法使用 wgpu")?)
            })
            .inner?;
        if !self.edit.focus {
            self.save_layout(ui);
        }
        if self.doc.dirty() {
            let timer = self.last_change.get_or_insert_with(Instant::now);
            if ui.input(|i| i.pointer.any_down() || !i.events.is_empty()) {
                *timer = Instant::now();
            }
            let remaining = self
                .preferences
                .autosave_delay()
                .saturating_sub(timer.elapsed());
            if remaining.is_zero() {
                *timer = Instant::now();
                self.save_with_recovery()?;
                self.last_change = None;
                self.status = format!("已自动保存 {}", self.doc.path.display());
            } else {
                self.checkpoint(false);
                ui.ctx()
                    .request_repaint_after(remaining.min(Duration::from_secs(1)));
            }
        }
        Ok(())
    }
}
impl eframe::App for Studio {
    fn raw_input_hook(&mut self, ctx: &e::Context, input: &mut e::RawInput) {
        if self.smoke && stage_smoke::enabled() {
            stage_smoke::inject(ctx, input);
        }
        self.safeguards
            .input(input, ctx.egui_wants_keyboard_input());
    }

    fn clear_color(&self, _visuals: &e::Visuals) -> [f32; 4] {
        appearance::CHROME.to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ui_started = Instant::now();
        self.timings.first_ui();
        if !self.smoke {
            self.safeguards.check_window(ui, frame);
        }
        if !self.smoke {
            self.tray.attach(frame);
        }
        self.notices.init(ui.ctx());
        if self.tools.diagnostics.is_empty() {
            let gpu = frame
                .wgpu_render_state()
                .map(|state| {
                    let info = state.adapter.get_info();
                    format!(
                        "{} · {:?} · {} {}",
                        info.name, info.backend, info.driver, info.driver_info
                    )
                })
                .unwrap_or_else(|| "不可用".into());
            self.tools.diagnostics = format!(
                "AnimationAgent {} ({})\n平台：{} / {}\nCPU 逻辑线程：{}\n图形后端：egui / WGPU\n显卡：{gpu}",
                env!("CARGO_PKG_VERSION"),
                if cfg!(debug_assertions) {
                    "Debug"
                } else {
                    "Release"
                },
                std::env::consts::OS,
                std::env::consts::ARCH,
                std::thread::available_parallelism().map_or(0, usize::from)
            );
        }
        if let Some(error) = &self.recovery.fault {
            let open_recovery = e::CentralPanel::default()
                .show(ui, |ui| {
                    ui.heading("编辑器异常 · 已停止写回原工程");
                    ui.label("请在恢复中心生成副本后重启应用。");
                    let open = ui
                        .horizontal(|ui| {
                            if ui.button("复制详情").clicked() {
                                ui.ctx().copy_text(error.clone());
                            }
                            ui.button("恢复中心").clicked()
                        })
                        .inner;
                    e::ScrollArea::both().show(ui, |ui| {
                        ui.add(e::Label::new(error.as_str()).selectable(true));
                    });
                    open
                })
                .inner;
            if open_recovery {
                self.recovery.present();
            }
            self.recovery.show(ui.ctx());
            return;
        }
        self.models.poll_tasks(ui, &self.tray);
        if let Err(err) = self.personal_windows(ui) {
            self.status = format!("素材库：{err:#}");
            self.personal.error = self.status.clone();
        }
        let loading = self.poll_startup(ui);
        if !self.smoke && (!loading || self.startup.as_ref().is_some_and(|s| s.failed())) {
            self.recovery.show(ui.ctx());
        }
        if loading && !(self.smoke && self.startup.as_ref().is_some_and(|s| s.failed())) {
            return;
        }
        if loading {
            // A startup smoke test may also capture the recovery screen.
        } else if let Err(e) = self.guarded_work(ui, frame) {
            if self.recovery.fault.is_some() {
                ui.ctx().request_repaint();
                return;
            }
            assert!(!self.smoke, "桌面验证失败 {e:#}");
            self.status = format!("{e:#}");
            self.notices.error(&self.status);
        } else {
            self.timings.interactive();
            self.safeguards.ready();
        }
        self.tools.windows(ui.ctx(), &self.doc.path);
        self.performance.record(ui_started.elapsed());
        self.performance_window(ui.ctx());
        self.notices.show(ui.ctx(), &self.status);
        if std::mem::take(&mut self.notices.recovery_requested) {
            self.recovery.present();
            ui.ctx().request_repaint();
        }
        let progress = self
            .task
            .filter(|task| task.kind == TaskKind::Export)
            .map(|_| self.progress.load(Ordering::Relaxed));
        let progress = progress.map(|p| match &self.batch_progress {
            Some((index, total)) if *total > 0 => {
                ((index.load(Ordering::Acquire) as u64 * 100 + p as u64) / *total as u64) as u32
            }
            _ => p,
        });
        self.taskbar.update(frame, progress);
        if self.smoke && !self.source_editor.busy() {
            static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            let is_menu =
                std::env::var("ANIMATION_AGENT_SMOKE").is_ok_and(|s| s.starts_with("menu-"));
            let frame_nr = ui.ctx().cumulative_frame_nr();
            let frame_nr = if self.source_editor.active()
                || std::env::var("ANIMATION_AGENT_SMOKE").as_deref() == Ok("startup")
            {
                frame_nr - *self.startup_smoke_frame.get_or_insert(frame_nr)
            } else {
                frame_nr
            };
            let capture_export =
                std::env::var("ANIMATION_AGENT_SMOKE").as_deref() == Ok("export-dialog");
            if capture_export && frame_nr == 1 {
                self.export().expect("open export options");
            }
            let capture_now = if self.sp04_capture_now() {
                true
            } else if std::env::var("ANIMATION_AGENT_SMOKE").as_deref() == Ok("audit-preview") {
                frame_nr >= 3
                    && self
                        .view
                        .as_ref()
                        .is_some_and(|v| v.stage.visible() && !v.stage.pending())
                    && !DONE.load(Ordering::SeqCst)
            } else if capture_export {
                self.export_options.ready_for_capture() && !DONE.load(Ordering::SeqCst)
            } else {
                frame_nr == if is_menu { 30 } else { 3 }
            };
            if capture_now && let Some(path) = std::env::var_os("ANIMATION_AGENT_CAPTURE") {
                ui.ctx().request_screenshot(move |image| {
                    let data: Vec<u8> = image.pixels().iter().flat_map(|p| p.to_array()).collect();
                    image::save_buffer(
                        &path,
                        &data,
                        image.width() as u32,
                        image.height() as u32,
                        image::ColorType::Rgba8,
                    )
                    .expect("capture");
                    DONE.store(true, Ordering::SeqCst);
                });
            }
            let feedback_test = std::env::var("ANIMATION_AGENT_SMOKE").as_deref() == Ok("feedback");
            let mut ready = true;
            if std::env::var("ANIMATION_AGENT_SMOKE").as_deref() == Ok("canvas") {
                let frame = ui.ctx().cumulative_frame_nr();
                self.setup = false;
                self.time = frame as f32 * 40.;
                ready = frame >= 64;
                if ready {
                    assert!(
                        self.view
                            .as_ref()
                            .is_some_and(|v| v.stage.warning().is_empty())
                    );
                }
            }
            if stage_smoke::enabled() {
                ready = self.stress_stage(ui.ctx(), frame_nr);
            }
            if feedback_test {
                let frame = ui.ctx().cumulative_frame_nr();
                match frame {
                    2 => {
                        self.setup = false;
                        self.time = 5200.;
                    }
                    4 => ui
                        .ctx()
                        .send_viewport_cmd(e::ViewportCommand::InnerSize(vec2(1120., 720.))),
                    7 => ui
                        .ctx()
                        .send_viewport_cmd(e::ViewportCommand::InnerSize(vec2(1280., 800.))),
                    _ => {}
                }
                ready = self.view.as_ref().is_some_and(|v| {
                    v.stage.worker_status().is_some_and(|status| {
                        !v.stage.pending()
                            && status.stats.0 > 0
                            && status.error.is_empty()
                            && v.stage.warning().is_empty()
                    })
                });
                assert!(ready || frame < 1800, "feedback preview did not complete");
            }
            if ready
                && frame_nr > 9
                && (DONE.load(Ordering::SeqCst)
                    || std::env::var_os("ANIMATION_AGENT_CAPTURE").is_none()
                    || ui.ctx().cumulative_frame_nr() > 4000)
            {
                ui.ctx().send_viewport_cmd(e::ViewportCommand::Close)
            }
            ui.ctx().request_repaint();
        }
        if ui.input(|i| i.viewport().close_requested())
            && (self.source_editor.block_close()
                || self.worker.is_some()
                || self.chat.busy()
                || self.save_with_recovery().is_err())
        {
            ui.ctx().send_viewport_cmd(e::ViewportCommand::CancelClose);
            self.status = "任务未完成或保存冲突，暂无法关闭".into();
        }
    }
}
impl Studio {
    #[cfg(feature = "smoke-sp04")]
    fn sp04_capture_now(&self) -> bool {
        self.sp04_capture_ready
            && std::env::var("ANIMATION_AGENT_SMOKE")
                .as_deref()
                .is_ok_and(|mode| mode.starts_with("sp04-"))
    }

    #[cfg(not(feature = "smoke-sp04"))]
    fn sp04_capture_now(&self) -> bool {
        false
    }
}

pub fn start(path: Option<&String>) -> Result<()> {
    launch(path, None, None)
}
pub fn start_http(path: &Path, port: u16) -> Result<()> {
    let target = path.canonicalize()?;
    let name = target.to_str().context("路径编码无效")?.to_owned();
    launch(Some(&name), Some((target, port)), None)
}
pub fn start_import(project: &Path, script: &Path) -> Result<()> {
    let target = project.canonicalize().context("无法打开动画工程")?;
    let source = script.canonicalize().context("无法打开剧本设计")?;
    ensure!(
        !screenplay_core::handoff::project_is_open(&target).unwrap_or(true),
        "目标工程正在动画编辑器中打开，未启动第二个写入进程"
    );
    let name = target.to_str().context("路径编码无效")?.to_owned();
    launch(Some(&name), None, Some(source))
}
fn launch(
    path: Option<&String>,
    pending_http: Option<(PathBuf, u16)>,
    pending_screenplay_import: Option<PathBuf>,
) -> Result<()> {
    #[cfg(not(test))]
    crate::bridge::check_desktop()?;
    let safeguards = safeguards::Guard::start();
    let safe = safeguards.safe;
    let mut app = Studio {
        recent: local_state::recent(),
        safeguards,
        models: models::Center::new(),
        keymap: commands::Keymap::load(),
        about_open: std::env::var("ANIMATION_AGENT_SMOKE").as_deref() == Ok("about"),
        pending_http,
        pending_screenplay_import,
        timings: startup::Timings::new(),
        workspace: workspace::Workspace::load(
            safe || std::env::var_os("ANIMATION_AGENT_SMOKE").is_some(),
        ),
        zoom: 1.,
        voice: 101026,
        endpoint: "http://127.0.0.1:7860/synthesize".into(),
        smoke: std::env::var_os("ANIMATION_AGENT_SMOKE").is_some(),
        filter: String::new(),
        status: "就绪".into(),
        ..Default::default()
    };
    app.restore_layout();
    if let Some(file) = path.filter(|p| {
        Path::new(p)
            .extension()
            .and_then(|x| x.to_str())
            .is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "fla" | "xfl" | "anicraft"))
    }) {
        app.source_editor.open(PathBuf::from(file))?;
        app.startup = Some(startup::Startup::new(None));
    } else if !app.smoke || std::env::var("ANIMATION_AGENT_SMOKE").as_deref() == Ok("startup") {
        app.startup = Some(startup::Startup::new(path.map(PathBuf::from)));
    } else if let Some(path) = path {
        app.open(Path::new(path), false)?
    } else {
        app.chat.init()
    }
    if std::env::var("ANIMATION_AGENT_SMOKE").as_deref() == Ok("command-palette") {
        app.open_palette();
    }
    if std::env::var("ANIMATION_AGENT_SMOKE").as_deref() == Ok("inspector-script") {
        app.workspace.request(PanelId::Script);
        app.doc.block = 1.min(arr(app.doc.scene(), "script").len().saturating_sub(1));
        app.setup = false;
        app.time = 500.;
    }
    if std::env::var("ANIMATION_AGENT_SMOKE").as_deref() == Ok("inspector-layer")
        && let Some(layer) = app.doc.objs().iter().find(|layer| layer["type"] == "text")
    {
        app.doc.object = st(layer, "id").to_owned();
    }
    match std::env::var("ANIMATION_AGENT_SMOKE").as_deref() {
        Ok("tool-assets") => app.production = Some(production::Tool::Assets),
        Ok("tool-beats") => app.production = Some(production::Tool::Beats),
        Ok("tool-frames") => app.production = Some(production::Tool::Frames),
        Ok("tool-record") => app.production = Some(production::Tool::Record),
        Ok("tool-camera") => app.production = Some(production::Tool::Camera),
        Ok("audit-assets") => {
            app.workspace.request(PanelId::Assets);
        }
        Ok("audit-motion") => {
            app.doc.object = app
                .doc
                .objs()
                .first()
                .map(|o| st(o, "id").to_owned())
                .unwrap_or_default();
            app.workspace.request(PanelId::Motion);
        }
        Ok("audit-character") => app.workspace.request(PanelId::Character),
        Ok("audit-preview") if !arr(app.doc.scene(), "script").is_empty() => {
            app.workspace.request(PanelId::Script);
            app.edit.original = app.doc.scene()["script"][0].clone();
            app.edit.draft = app.edit.original.clone();
            app.edit.preview = Some((st(app.doc.scene(), "id").to_owned(), 0, app.time, app.setup));
            app.setup = false;
        }
        _ => {}
    }
    if std::env::var("ANIMATION_AGENT_SMOKE").as_deref() == Ok("cast") {
        app.workspace.request(PanelId::Actors);
        app.workspace.request(PanelId::Script);
    }
    if std::env::var("ANIMATION_AGENT_SMOKE").as_deref() == Ok("layers") {
        app.workspace.request(PanelId::Layers);
    }
    if std::env::var("ANIMATION_AGENT_SMOKE").as_deref() == Ok("chat") {
        app.workspace.request(PanelId::Agent);
    }
    if std::env::var("ANIMATION_AGENT_SMOKE").as_deref() == Ok("ai-settings") {
        app.workspace.request(PanelId::Agent);
        app.chat.settings();
    }
    let size = if app.smoke && std::env::var_os("ANIMATION_AGENT_NARROW").is_some() {
        [1000., 620.]
    } else {
        [1360., 850.]
    };
    let mut wgpu_options = egui_wgpu::WgpuConfiguration::default();
    if cfg!(windows) {
        // Keep desktop presentation synchronized when mouse input arrives in bursts.
        wgpu_options.surface.present_mode = wgpu::PresentMode::Fifo;
    }
    // Release builds have no console. Opt-in diagnostics capture the graphics backend
    // and swapchain failures without recording project data or mouse input.
    let diagnostics = if let Some(path) = std::env::var_os("ANIMATION_AGENT_GPU_LOG") {
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .context("无法打开 GPU 诊断日志")?;
        let log = Arc::new(std::sync::Mutex::new(log));
        let surface_log = log.clone();
        let previous = wgpu_options.on_surface_status.clone();
        let start = Instant::now();
        wgpu_options.on_surface_status = Arc::new(move |status| {
            use std::io::Write;
            let action = previous(status);
            if !matches!(status, wgpu::CurrentSurfaceTexture::Occluded)
                && let Ok(mut log) = surface_log.lock()
            {
                let _ = writeln!(log, "[+{:?}] surface={status:?}", start.elapsed());
            }
            action
        });
        Some(log)
    } else {
        None
    };
    let present_mode = wgpu_options.surface.present_mode;
    let opts = eframe::NativeOptions {
        wgpu_options,
        persist_window: !safe,
        viewport: e::ViewportBuilder::default()
            .with_icon(appearance::icon())
            .with_inner_size(size)
            .with_min_inner_size([1000., 620.]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
        "AnimationAgent",
        opts,
        Box::new(move |cc| {
            app.timings.mark("window_created");
            if let Some(log) = diagnostics
                && let Some(render) = &cc.wgpu_render_state
                && let Ok(mut log) = log.lock()
            {
                use std::io::Write;
                let info = render.adapter.get_info();
                let _ = writeln!(
                    log,
                    "backend={:?} adapter={} driver={} present={present_mode:?}",
                    info.backend, info.name, info.driver_info,
                );
            }
            let mut fonts = e::FontDefinitions::default();
            if let Ok(data) = std::fs::read("C:/Windows/Fonts/msyh.ttc") {
                fonts
                    .font_data
                    .insert("YaHei".into(), e::FontData::from_owned(data).into());
                for names in fonts.families.values_mut() {
                    names.push("YaHei".into());
                }
                cc.egui_ctx.set_fonts(fonts);
            }
            appearance::install(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(kind: TaskKind, ms: u64, progress: u32, running: bool) -> TaskDisplay {
        task_display(kind, Duration::from_millis(ms), progress, running)
    }

    #[test]
    fn task_progress_waits_180ms() {
        assert_eq!(
            display(TaskKind::Generic, 179, 0, true),
            TaskDisplay::Hidden
        );
        assert_eq!(
            display(TaskKind::Export, 179, 50, true),
            TaskDisplay::Hidden
        );
        assert_eq!(
            display(TaskKind::Generic, 180, 0, true),
            TaskDisplay::Indeterminate(TaskKind::Generic)
        );
        assert_eq!(
            display(TaskKind::Export, 180, 0, true),
            TaskDisplay::Export(0)
        );
    }

    #[test]
    fn generic_and_speech_never_fake_percentages() {
        for kind in [TaskKind::Generic, TaskKind::Speech] {
            for progress in [0, 50, 99, 100] {
                assert_eq!(
                    display(kind, 180, progress, true),
                    TaskDisplay::Indeterminate(kind)
                );
            }
        }
    }

    #[test]
    fn export_reports_real_percentages_until_encode() {
        assert_eq!(
            display(TaskKind::Export, 180, 0, true),
            TaskDisplay::Export(0)
        );
        assert_eq!(
            display(TaskKind::Export, 180, 50, true),
            TaskDisplay::Export(50)
        );
        assert_eq!(
            display(TaskKind::Export, 180, 99, true),
            TaskDisplay::Export(99)
        );
        assert_eq!(
            display(TaskKind::Export, 180, 100, true),
            TaskDisplay::WaitingForEncoder
        );
        assert_eq!(
            display(TaskKind::Export, 180, 100, false),
            TaskDisplay::Hidden
        );
    }

    #[test]
    fn finished_worker_hides_progress() {
        assert_eq!(
            display(TaskKind::Export, 180, 50, false),
            TaskDisplay::Hidden
        );
        assert_eq!(
            display(TaskKind::Generic, 180, 0, false),
            TaskDisplay::Hidden
        );
        assert_eq!(
            display(TaskKind::Speech, 180, 100, false),
            TaskDisplay::Hidden
        );
    }

    #[test]
    fn failed_job_clears_task_before_returning() {
        let mut studio = Studio::default();
        let (tx, rx) = mpsc::channel();
        assert!(tx.send(Err(anyhow::anyhow!("boom"))).is_ok());
        studio.worker = Some(rx);
        studio.task = Some(ActiveTask {
            kind: TaskKind::Export,
            started: Instant::now(),
        });
        studio.progress.store(80, Ordering::Relaxed);
        let ctx = e::Context::default();
        let mut failed = false;
        ctx.run_ui(e::RawInput::default(), |ui| {
            failed = studio.tick(ui).is_err();
        })
        .drop_without_applying_deltas();
        assert!(failed);
        assert!(studio.worker.is_none());
        assert!(studio.task.is_none());
        assert_eq!(studio.progress.load(Ordering::Relaxed), 0);
        assert_eq!(studio.task_view(), TaskDisplay::Hidden);
    }

    #[test]
    fn disconnected_worker_clears_task() {
        let mut studio = Studio::default();
        let (tx, rx) = mpsc::channel();
        drop(tx);
        studio.worker = Some(rx);
        studio.task = Some(ActiveTask {
            kind: TaskKind::Generic,
            started: Instant::now(),
        });
        studio.progress.store(30, Ordering::Relaxed);
        let ctx = e::Context::default();
        let mut ok = false;
        ctx.run_ui(e::RawInput::default(), |ui| {
            ok = studio.tick(ui).is_ok();
        })
        .drop_without_applying_deltas();
        assert!(ok);
        assert!(studio.worker.is_none());
        assert!(studio.task.is_none());
        assert_eq!(studio.progress.load(Ordering::Relaxed), 0);
        assert_eq!(studio.status, "后台任务异常结束");
    }

    #[test]
    fn new_task_starts_without_previous_progress() {
        let mut studio = Studio::default();
        studio.progress.store(87, Ordering::Relaxed);
        studio.task = Some(ActiveTask {
            kind: TaskKind::Export,
            started: Instant::now(),
        });
        studio.begin_task(TaskKind::Speech);
        assert_eq!(studio.progress.load(Ordering::Relaxed), 0);
        assert_eq!(studio.task.map(|task| task.kind), Some(TaskKind::Speech));
        assert_eq!(studio.task_view(), TaskDisplay::Hidden);
    }

    #[test]
    fn running_task_is_not_replaced_by_another_start() {
        let mut studio = Studio::default();
        let (_tx, rx) = mpsc::channel();
        studio.worker = Some(rx);
        studio.task = Some(ActiveTask {
            kind: TaskKind::Export,
            started: Instant::now(),
        });
        studio.progress.store(42, Ordering::Relaxed);
        studio.job_as(TaskKind::Speech, || {
            Ok(Finished::Video(
                PathBuf::from("unexpected.mp4"),
                media::Encoder::Cpu,
            ))
        });
        assert_eq!(studio.task.map(|task| task.kind), Some(TaskKind::Export));
        assert_eq!(studio.progress.load(Ordering::Relaxed), 42);
        assert!(studio.worker.is_some());
    }
}
