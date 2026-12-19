mod assets;
mod canvas;
mod import;
pub(crate) mod inspector;
pub(crate) mod library;
pub(crate) mod motion;
mod nodes;
mod panels;
mod playback;
mod plugins;
mod sharing;
mod timeline_panel;
pub(crate) mod workbench;
use crate::{
    agent,
    document::*,
    editor::*,
    media::{self, Mix},
    render::{
        Renderer,
        preview::{Scene, Worker},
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
    time::Instant,
};
const MINT: C = C::from_rgb(98, 221, 187);
const LILAC: C = C::from_rgb(176, 156, 245);
const INK: C = C::from_rgb(16, 19, 26);
const PANEL: C = C::from_rgb(29, 33, 43);
fn button(ui: &mut Ui, label: &str) -> bool {
    ui.add(e::Button::new(R::new(label).color(INK).strong()).fill(MINT))
        .clicked()
}
fn save_dialog() -> rfd::FileDialog {
    rfd::FileDialog::new().add_filter("AnimationAgent", &["aaproj"])
}
fn anime_dialog() -> rfd::FileDialog {
    rfd::FileDialog::new().add_filter("AnimationAgent", &["aaproj", "aapack", "anime"])
}
enum Finished {
    Import(crate::project::imports::Batch),
    Edit(Vec<(V, V)>),
    Video(PathBuf),
    Preview(crate::project::share::Plan, bool),
    Shared(PathBuf),
}
struct View {
    gpu: Renderer,
    preview: Option<Worker>,
    node_image: Option<e::TextureHandle>,
    revision: String,
    feedback: bool,
    id: e::TextureId,
}
#[derive(Default)]
struct Studio {
    doc: Document,
    importing: Option<import::Dialog>,
    view: Option<View>,
    left: usize,
    right: usize,
    filter: String,
    status: String,
    targets: BTreeSet<String>,
    group: BTreeSet<String>,
    task: String,
    time: f32,
    playing: Option<(Instant, f32)>,
    audio: Option<cpal::Stream>,
    setup: bool,
    worker: Option<mpsc::Receiver<Result<Finished>>>,
    progress: Arc<AtomicU32>,
    voice: u32,
    endpoint: String,
    last_change: Option<Instant>,
    smoke: bool,
    zoom: f32,
    pan: e::Vec2,
    drag: Option<(u8, crate::render::Aff, f32, f32, f32)>,
    source: usize,
    confirm: bool,
    path_editor: Option<crate::workbench::PathEditor>,
    render_key: String,
}
impl Studio {
    fn open(&mut self, path: &Path, new: bool) -> Result<()> {
        self.doc.save()?;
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
        self.doc = Document::open_desktop(path)?;
        self.stop();
        self.reset();
        self.targets.clear();
        self.status = if self.doc.import_only {
            "已打开旧工程，首次保存将创建同目录 .aaproj 副本"
        } else {
            "已打开"
        }
        .into();
        self.left = 0;
        self.right = 0;
        if let Some(v) = &mut self.view {
            v.preview = None;
            v.gpu.clear();
        }
        Ok(())
    }
    fn reset(&mut self) {
        self.time = 0.;
        self.setup = true;
        self.group.clear();
        self.path_editor = None;
        self.zoom = 1.;
        self.pan = e::Vec2::ZERO;
        self.drag = None;
        self.render_key.clear();
    }
    fn stop(&mut self) {
        self.audio = None;
        self.playing = None;
    }
    fn job(&mut self, work: impl FnOnce() -> Result<Finished> + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        self.worker = Some(rx);
        self.progress.store(0, Ordering::Relaxed);
        std::thread::spawn(move || {
            let _ = tx.send(work());
        });
    }
    fn dispatch(&mut self) -> Result<()> {
        self.doc.convert()?;
        self.doc.save()?;
        let path = self.doc.path.clone();
        let mut ids = self.targets.clone();
        if ids.is_empty() {
            ids.insert(id(self.doc.scene())?.into());
        }
        let jobs = ids
            .into_iter()
            .map(|scene| agent::Job {
                scene,
                task: self.task.clone(),
            })
            .collect();
        self.job(move || Ok(Finished::Edit(agent::batch_with_history(&path, jobs)?)));
        Ok(())
    }
    fn right_side(&mut self, ui: &mut Ui) -> Result<()> {
        ui.horizontal(|ui| {
            for (i, name) in ["属性", "剧本", "动作", "Agent"].iter().enumerate() {
                ui.selectable_value(&mut self.right, i, *name);
            }
        });
        ui.separator();
        e::ScrollArea::vertical().id_salt("details").show(ui,|ui|->Result<()>{
            if self.doc.scene().is_null(){ui.label("请先新增场景");return Ok(())}
            match self.right{
                0=>inspector::object_panel(ui,&mut self.doc)?,
                1=>{if ui.button("为本场缺少配音的台词批量合成").clicked(){self.synth(true)?;}else if inspector::script_panel(ui,&mut self.doc,&mut self.voice,&mut self.endpoint)?{self.synth(false)?}},
                2=>crate::motion::panel(ui,&mut self.doc,&mut self.path_editor)?,
                _=>{
                    ui.heading("DeepSeek Flash");ui.label("在工程列表勾选场景，留空将处理当前场景。场景内容与指令会发送至官方 API。");
                    ui.add(e::TextEdit::multiline(&mut self.task).desired_rows(7).hint_text("请把这一段改成两句对话…"));
                    if button(ui,&format!("派发任务  × {}",self.targets.len().max(1))){self.dispatch()?}
                    if ui.button("清空勾选").clicked(){self.targets.clear();}
                }
            }Ok(())
        }).inner
    }
    fn welcome(&mut self, ui: &mut Ui) -> Result<()> {
        ui.add_space(ui.available_height() * 0.19);
        ui.vertical_centered(|ui| -> Result<()> {
            ui.label(R::new("A / A").size(54.).color(MINT));
            ui.label(R::new("AnimationAgent").strong().size(32.));
            ui.add_space(6.);
            ui.label("原生动画工作台    /    手动编排与 AI 分镜");
            ui.add_space(22.);
            if button(ui, "    新建动画工程    ")
                && let Some(p) = save_dialog().set_file_name("新工程.aaproj").save_file()
            {
                self.open(&p, true)?;
            }
            if button(ui, "    试用可编辑示例    ") {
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
                self.left = 1;
                self.status = "示例位于临时目录，长期保留请使用分享 → 完整打包。".into();
            }
            if ui
                .button("    打开 .aaproj / .aapack / .anime    ")
                .clicked()
                && let Some(p) = anime_dialog().pick_file()
            {
                self.open(&p, false)?;
            }
            ui.add_space(12.);
            ui.weak("也可以将工程文件拖到这里");
            Ok(())
        })
        .inner
    }
    fn work(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) -> Result<()> {
        self.tick(ui)?;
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
        if self.importing.is_some() {
            self.import_dialog(ui)?;
        }
        let busy = self.worker.is_some() || self.importing.is_some();
        if busy {
            ui.disable();
        }
        if !busy {
            let mut imports = vec![];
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
                        if import::advanced(path) {
                            imports.push(path.to_owned());
                            continue;
                        }
                        self.doc
                            .import(path, ["prop", "background", "expression"][self.source])?;
                        self.left = 1;
                        self.right = 0;
                        self.setup = true;
                    }
                }
            }
            if !imports.is_empty() {
                self.begin_import(imports, false);
            }
        }
        e::Panel::top("header")
            .exact_size(44.)
            .show(ui, |ui| self.top(ui))
            .inner?;
        e::Panel::bottom("status").exact_size(26.).show(ui, |ui| {
            ui.horizontal(|ui| {
                if busy {
                    ui.spinner();
                    ui.label(format!(
                        "处理中   {}%",
                        self.progress.load(Ordering::Relaxed)
                    ));
                }
                ui.label(R::new(&self.status).color(MINT).size(12.));
                ui.with_layout(e::Layout::right_to_left(e::Align::Center), |ui| {
                    ui.weak("Rust   /   wgpu");
                    if !self.doc.p.is_null() {
                        ui.weak(format!(
                            "{} fps   ·   {} 图层",
                            self.doc.p["meta"]["fps"],
                            self.doc.objs().len()
                        ));
                    }
                });
            });
        });
        if self.doc.p.is_null() {
            return e::CentralPanel::default()
                .show(ui, |ui| self.welcome(ui))
                .inner;
        }
        if !busy && !ui.ctx().egui_wants_keyboard_input() {
            if ui.input(|i| i.modifiers.command && i.key_pressed(e::Key::S)) {
                self.doc.convert()?;
                self.doc.save()?;
            }
            if ui.input(|i| i.modifiers.command && i.key_pressed(e::Key::Z)) {
                self.doc.history(ui.input(|i| i.modifiers.shift))?;
            }
            if ui.input(|i| i.key_pressed(e::Key::Space)) && !self.doc.scene().is_null() {
                self.playback()?;
            }
            if let Some(path) = &mut self.path_editor {
                let (dx, dy, delete, exit) = ui.input(|i| {
                    let amount = if i.modifiers.shift { 10. } else { 1. };
                    let axis = |plus, minus| {
                        amount * (i.key_pressed(plus) as i32 - i.key_pressed(minus) as i32) as f32
                    };
                    (
                        axis(e::Key::ArrowRight, e::Key::ArrowLeft),
                        axis(e::Key::ArrowDown, e::Key::ArrowUp),
                        i.key_pressed(e::Key::Delete),
                        i.key_pressed(e::Key::Escape),
                    )
                });
                if exit {
                    self.path_editor = None;
                } else if dx != 0. || dy != 0. || delete {
                    path.edit_selected(&mut self.doc, dx, dy, delete);
                }
            } else if let Some(i) = self.doc.selected() {
                if ui.input(|i| i.key_pressed(e::Key::Delete)) {
                    self.doc.remove_object(i)?;
                } else {
                    let (dx, dy) = ui.input(|i| {
                        let step = if i.modifiers.shift { 10. } else { 1. };
                        (
                            (i.key_pressed(e::Key::ArrowRight) as i32
                                - i.key_pressed(e::Key::ArrowLeft) as i32)
                                as f32
                                * step,
                            (i.key_pressed(e::Key::ArrowDown) as i32
                                - i.key_pressed(e::Key::ArrowUp) as i32)
                                as f32
                                * step,
                        )
                    });
                    if dx != 0. || dy != 0. {
                        let o = &mut self.doc.scene_mut()["setup"]["objects"][i];
                        o["x"] = json!(n(o, "x", 0.) + dx);
                        o["y"] = json!(n(o, "y", 0.) + dy);
                    }
                }
            }
        }
        if !self.doc.scene().is_null() {
            e::Panel::bottom("timeline")
                .default_size(160.)
                .min_size(143.)
                .show(ui, |ui| self.timeline(ui))
                .inner?;
        }
        e::Panel::left("library")
            .default_size(223.)
            .min_size(180.)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (i, label) in ["工程", "图层", "素材"].iter().enumerate() {
                        ui.selectable_value(&mut self.left, i, *label);
                    }
                });
                ui.separator();
                e::ScrollArea::vertical()
                    .id_salt("library-scroll")
                    .show(ui, |ui| {
                        if self.doc.scene().is_null() {
                            self.left = 0;
                        }
                        match self.left {
                            0 => self.project(ui),
                            1 => self.layers(ui),
                            _ => self.assets(ui),
                        }
                    })
                    .inner
            })
            .inner?;
        nodes::display(ui, self.view.as_mut());
        e::Panel::right("properties")
            .default_size(277.)
            .min_size(220.)
            .show(ui, |ui| self.right_side(ui))
            .inner?;
        e::CentralPanel::default()
            .show(ui, |ui| {
                self.canvas(ui, frame.wgpu_render_state().context("无法使用 wgpu")?)
            })
            .inner?;
        if self.doc.dirty() {
            let timer = self.last_change.get_or_insert_with(Instant::now);
            if ui.input(|i| i.pointer.any_down() || !i.events.is_empty()) {
                *timer = Instant::now();
            }
            if timer.elapsed().as_millis() > 450 {
                self.doc.save()?;
                self.last_change = None;
                self.status = format!("已自动保存 {}", self.doc.path.display());
            } else {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(480));
            }
        }
        Ok(())
    }
}
impl eframe::App for Studio {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        if let Err(e) = self.work(ui, frame) {
            assert!(!self.smoke, "桌面验证失败 {e:#}");
            self.status = format!("{e:#}");
            ui.colored_label(C::LIGHT_RED, &self.status);
        }
        if self.smoke {
            static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if ui.ctx().cumulative_frame_nr() == 3
                && let Some(path) = std::env::var_os("ANIMATION_AGENT_CAPTURE")
            {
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
                    assert!(self.view.as_ref().is_some_and(|v| v.gpu.warning.is_empty()));
                }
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
                    v.preview.as_ref().is_some_and(|w| {
                        let status = w.status();
                        !w.pending
                            && status.stats.0 > 0
                            && status.error.is_empty()
                            && v.gpu.warning.is_empty()
                    })
                });
                assert!(ready || frame < 1800, "feedback preview did not complete");
            }
            if ready
                && ui.ctx().cumulative_frame_nr() > 9
                && (DONE.load(Ordering::SeqCst)
                    || std::env::var_os("ANIMATION_AGENT_CAPTURE").is_none()
                    || ui.ctx().cumulative_frame_nr() > 4000)
            {
                ui.ctx().send_viewport_cmd(e::ViewportCommand::Close)
            }
            ui.ctx().request_repaint();
        }
        if ui.input(|i| i.viewport().close_requested())
            && (self.worker.is_some() || self.doc.save().is_err())
        {
            ui.ctx().send_viewport_cmd(e::ViewportCommand::CancelClose);
            self.status = "任务未完成或保存冲突，暂无法关闭".into();
        }
    }
}
pub fn start(path: Option<&String>) -> Result<()> {
    let mut app = Studio {
        zoom: 1.,
        voice: 101026,
        endpoint: "http://127.0.0.1:7860/synthesize".into(),
        smoke: std::env::var_os("ANIMATION_AGENT_SMOKE").is_some(),
        filter: String::new(),
        status: "就绪".into(),
        ..Default::default()
    };
    if let Some(path) = path {
        app.open(Path::new(path), false)?
    }
    let opts = eframe::NativeOptions {
        viewport: e::ViewportBuilder::default()
            .with_inner_size([1360., 850.])
            .with_min_inner_size([1000., 620.]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
        "AnimationAgent",
        opts,
        Box::new(|cc| {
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
            cc.egui_ctx.global_style_mut(|style| {
                style.visuals.panel_fill = PANEL;
                style.visuals.window_fill = PANEL;
                style.visuals.extreme_bg_color = INK;
                style.visuals.selection.bg_fill = C::from_rgb(44, 95, 91);
                style.visuals.selection.stroke = Stroke::new(1., MINT);
                style.visuals.widgets.inactive.bg_fill = C::from_rgb(42, 48, 61);
                style.spacing.item_spacing = vec2(7., 7.);
                style.spacing.button_padding = vec2(8., 5.);
            });
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!(e.to_string()))
}
