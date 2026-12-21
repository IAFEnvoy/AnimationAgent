//! egui 0.38.1 benchmark front-end shared by the egui-wgpu and egui-glow adapters.
//!
//! The editor window is painted through egui's `Painter` from the shared draw list (the real
//! AnimationAgent editor is also largely custom painted).  The screenplay editor, the chat
//! input and scrolling use egui's native `TextEdit` / `ScrollArea` widgets, i.e. the real
//! egui text editing + IME path.  Hardware images go through `egui::TextureHandle`.
use std::sync::Arc;
use std::time::{Duration, Instant};

use aa_ui_bench::{theme, WIDTH, HEIGHT};
use bench_common::scene::{
    self, build_blank, build_editor, build_script, Node, Scene, ImgId, Align,
};
use bench_common::{Bench, Phase};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Id, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2,
};
use eframe::{App, Frame, NativeOptions};

const FONT_PATH: &str = "C:/Windows/Fonts/Deng.ttf";

struct Stage {
    frames: Vec<Vec<u8>>,
    handles: Vec<egui::TextureHandle>,
    upload: Option<egui::TextureHandle>,
    current: usize,
    last_upload: Option<usize>,
    for_upload: bool,
    for_play: bool,
}

impl Stage {
    fn new(ctx: &egui::Context, case: &str) -> Stage {
        let for_play = case == "play";
        let for_upload = case == "upload";
        let count = if for_play || for_upload { 4 } else { 1 };
        let mut frames = Vec::with_capacity(count);
        for i in 0..count {
            frames.push(aa_ui_bench::frame(i));
        }
        let mut handles = Vec::with_capacity(count);
        for (i, px) in frames.iter().enumerate() {
            let img = egui::ColorImage::from_rgba_unmultiplied([WIDTH, HEIGHT], px);
            handles.push(ctx.load_texture(format!("aa_stage_{i}"), img, egui::TextureOptions::LINEAR));
        }
        let upload = if for_upload {
            let img = egui::ColorImage::from_rgba_unmultiplied([WIDTH, HEIGHT], &frames[0]);
            Some(ctx.load_texture("aa_stage_upload", img, egui::TextureOptions::LINEAR))
        } else {
            None
        };
        Stage {
            frames,
            handles,
            upload,
            current: 0,
            last_upload: if for_upload { Some(0) } else { None },
            for_upload,
            for_play,
        }
    }

    fn before_frame(&mut self, ctx: &egui::Context, frame_index: usize) {
        if self.for_upload {
            if self.last_upload != Some(frame_index) {
                if let (Some(h), Some(px)) = (self.upload.as_mut(), self.frames.get(frame_index)) {
                    let img = egui::ColorImage::from_rgba_unmultiplied([WIDTH, HEIGHT], px);
                    h.set(img, egui::TextureOptions::LINEAR);
                }
                self.last_upload = Some(frame_index);
                self.current = frame_index;
            }
        } else if self.for_play {
            self.current = frame_index.min(self.handles.len() - 1);
        } else {
            self.current = 0;
        }
        let _ = ctx;
    }

    fn handle(&self) -> &egui::TextureHandle {
        if self.for_upload {
            self.upload.as_ref().unwrap()
        } else {
            &self.handles[self.current]
        }
    }
}

struct Textures {
    mascot: egui::TextureHandle,
    script: Option<egui::TextureHandle>,
}

pub struct EguiBenchApp {
    bench: Bench,
    script_text: String,
    stage: Option<Stage>,
    textures: Option<Textures>,
    adapter: &'static str,
    logged_geometry: bool,
    logged_renderer: bool,
    shot_requested: bool,
    shot_saved: bool,
    script_scroll_max: f32,
    script_cached_width: f32,
    last_pointer_none: bool,
}

impl EguiBenchApp {
    fn new(cc: &eframe::CreationContext<'_>, bench: Bench, adapter: &'static str) -> Self {
        install_fonts_and_style(&cc.egui_ctx);
        let mut bench = bench;
        #[cfg(feature = "wgpu")]
        {
            bench.ui.renderer_label = "WGPU 30 · FIFO".into();
        }
        #[cfg(feature = "glow")]
        {
            bench.ui.renderer_label = "Glow · OpenGL".into();
        }
        let script_text = bench
            .fixture
            .as_ref()
            .map(|f| f.paragraphs.join("\n"))
            .unwrap_or_default();
        EguiBenchApp {
            bench,
            script_text,
            stage: None,
            textures: None,
            adapter,
            logged_geometry: false,
            logged_renderer: false,
            shot_requested: false,
            shot_saved: false,
            script_scroll_max: 0.0,
            script_cached_width: 0.0,
            last_pointer_none: true,
        }
    }

    fn ensure_assets(&mut self, ctx: &egui::Context) {
        let case = self.bench.args.case.clone();
        if case == "blank" {
            // Blank window: do not construct any workload data or textures.
            return;
        }
        if self.stage.is_none() {
            self.stage = Some(Stage::new(ctx, &case));
        }
        if self.textures.is_none() {
            let (mw, mh, mr) = bench_common::pngutil::decode_png(aa_ui_bench::MASCOT).expect("mascot png");
            let mascot = ctx.load_texture(
                "aa_mascot",
                egui::ColorImage::from_rgba_unmultiplied([mw as usize, mh as usize], &mr),
                egui::TextureOptions::LINEAR,
            );
            let script = bench_common::pngutil::decode_png(aa_ui_bench::SCRIPT)
                .ok()
                .map(|(sw, sh, sr)| {
                    ctx.load_texture(
                        "aa_script",
                        egui::ColorImage::from_rgba_unmultiplied([sw as usize, sh as usize], &sr),
                        egui::TextureOptions::LINEAR,
                    )
                });
            self.textures = Some(Textures { mascot, script });
        }
    }

    fn paint_scene(&self, ui: &egui::Ui, scene: &Scene) {
        let painter = ui.painter().clone();
        for node in &scene.nodes {
            match node {
                Node::Rect {
                    r,
                    fill,
                    radius,
                    stroke,
                } => {
                    let rect = to_rect(*r);
                    let radius = CornerRadius::same((*radius).clamp(0.0, 255.0) as u8);
                    let fill = to_color(*fill);
                    match stroke {
                        Some((sc, sw)) => {
                            painter.rect(
                                rect,
                                radius,
                                fill,
                                Stroke::new(*sw, to_color(*sc)),
                                StrokeKind::Inside,
                            );
                        }
                        None => {
                            painter.rect_filled(rect, radius, fill);
                        }
                    }
                }
                Node::Text {
                    r,
                    text,
                    size,
                    color,
                    bold,
                    align,
                    clip,
                } => {
                    let (anchor, x) = match align {
                        Align::Left => (Align2::LEFT_CENTER, r[0]),
                        Align::Center => (Align2::CENTER_CENTER, r[0] + r[2] / 2.0),
                        Align::Right => (Align2::RIGHT_CENTER, r[0] + r[2]),
                    };
                    let pos = Pos2::new(x, r[1] + r[3] / 2.0);
                    let font = FontId::proportional(*size);
                    let p = if let Some(c) = clip {
                        painter.with_clip_rect(to_rect(*c).intersect(painter.clip_rect()))
                    } else {
                        painter.clone()
                    };
                    p.text(pos, anchor, text, font.clone(), to_color(*color));
                    if *bold {
                        p.text(pos + Vec2::new(0.45, 0.0), anchor, text, font, to_color(*color));
                    }
                }
                Node::Line {
                    x1,
                    y1,
                    x2,
                    y2,
                    color,
                    width,
                } => {
                    painter.line_segment(
                        [Pos2::new(*x1, *y1), Pos2::new(*x2, *y2)],
                        Stroke::new(*width, to_color(*color)),
                    );
                }
                Node::Image { r, id } => {
                    let rect = to_rect(*r);
                    let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                    match id {
                        ImgId::Mascot => {
                            if let Some(t) = &self.textures {
                                painter.image(t.mascot.id(), rect, uv, Color32::WHITE);
                            }
                        }
                        ImgId::Script => {
                            if let Some(t) = &self.textures {
                                if let Some(s) = &t.script {
                                    painter.image(s.id(), rect, uv, Color32::WHITE);
                                }
                            }
                        }
                        ImgId::Stage => {
                            if let Some(st) = &self.stage {
                                painter.image(st.handle().id(), rect, uv, Color32::WHITE);
                            }
                        }
                    }
                }
                Node::Peaks {
                    x0,
                    x1,
                    base_y,
                    max_h,
                    peaks,
                    color,
                } => {
                    let n = 64.0_f32;
                    let bw = (((x1 - x0) / n) - 1.0).max(1.0);
                    let col = to_color(*color);
                    for (j, pk) in peaks.iter().enumerate() {
                        if *pk == 0 {
                            continue;
                        }
                        let x = x0 + (x1 - x0) * j as f32 / n;
                        let h = max_h * (*pk as f32) / 255.0;
                        painter.rect_filled(
                            Rect::from_min_size(Pos2::new(x, base_y - h), Vec2::new(bw, h)),
                            0.0,
                            col,
                        );
                    }
                }
            }
        }
    }

    fn draw_native_overlays(&mut self, ui: &mut egui::Ui, w: f32, h: f32, scene: &Scene) {
        let case = self.bench.args.case.clone();
        let script_mode = case == "chat" || case == "script";
        let ctx = ui.ctx().clone();
        let dark = Color32::from_rgb(29, 32, 38);
        let text_col = Color32::from_rgb(216, 219, 225);

        if script_mode {
            if let Some(er) = scene.editor_rect {
                let rect = to_rect(er);
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(rect.shrink(2.0))
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                child.set_clip_rect(rect.shrink(1.0));
                let width = (rect.width() - 22.0).max(60.0);
                // Estimate height once per width via the shared wrap metric (used only for scroll range).
                if (self.script_cached_width - width).abs() > 0.5 {
                    let est = estimate_script_height(&self.script_text, width, 13.0);
                    self.script_cached_width = width;
                    self.script_scroll_max = (est - rect.height() + 8.0).max(0.0);
                }
                let forced_offset = if case == "script" {
                    Some(self.bench.last_scroll_for_scene() * self.script_scroll_max)
                } else {
                    None
                };
                let mut area = egui::ScrollArea::vertical()
                    .id_salt("aa_script_scroll")
                    .auto_shrink([false, false])
                    .max_height(rect.height() - 4.0);
                if let Some(off) = forced_offset {
                    area = area.vertical_scroll_offset(off).animated(false);
                }
                let out = area.show(&mut child, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut self.script_text)
                            .id(Id::new("aa_script_editor"))
                            .font(FontId::proportional(13.0))
                            .text_color(text_col)
                            .desired_width(f32::INFINITY)
                            .desired_rows(60)
                            .lock_focus(true)
                            .margin(egui::Margin::symmetric(8, 6))
                            .frame(egui::Frame::NONE.fill(dark)),
                    );
                });
                let content_h = out.content_size.y;
                if case != "script" {
                    self.script_scroll_max = (content_h - rect.height() + 8.0).max(0.0);
                } else if let Some(off) = forced_offset {
                    self.script_scroll_max = (content_h - rect.height() + 8.0).max(0.0);
                    let _ = off;
                }
                if case == "script" {
                    // Move the caret to the trace scroll position (character index).
                    let char_count = self.script_text.chars().count();
                    if let Some(mut state) = egui::TextEdit::load_state(&ctx, Id::new("aa_script_editor")) {
                        let idx = (self.bench.last_scroll_for_scene() * char_count as f32) as usize;
                        let idx = idx.min(char_count.saturating_sub(1));
                        state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(idx))));
                        state.store(&ctx, Id::new("aa_script_editor"));
                    }
                }
            }
        }

        // Chat input (both windows).  The scene paints its frame/placeholder underneath.
        if let Some(ir) = scene.chat_input_rect {
            let rect = to_rect(ir).shrink2(Vec2::new(4.0, 3.0));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            child.set_clip_rect(to_rect(ir));
            let pad = 5.0;
            let out = egui::TextEdit::singleline(&mut self.bench.ui.input_text)
                .id(Id::new("aa_chat_input"))
                .font(FontId::proportional(13.0))
                .text_color(text_col)
                .desired_width((rect.width() - pad * 2.0).max(20.0))
                .margin(egui::Margin::symmetric(4, 4))
                .frame(egui::Frame::NONE.fill(Color32::TRANSPARENT))
                .show(&mut child);
            let _ = out;
        }
        let _ = (w, h, &ctx);
    }

    fn handle_pointer(&mut self, ui: &mut egui::Ui, scene: &Scene, w: f32, h: f32) {
        let ctx = ui.ctx().clone();
        let resp = ui.interact(
            Rect::from_min_size(Pos2::ZERO, Vec2::new(w, h)),
            Id::new("aa_bench_canvas"),
            Sense::click_and_drag(),
        );
        let manual = self.bench.args.manual || self.bench.args.os_probe;
        if manual {
            let pos = ctx.input(|i| i.pointer.hover_pos()).map(|p| [p.x, p.y]);
            self.bench.ui.pointer = pos;
        }
        let over_native = |p: Pos2| -> bool {
            let mut hit = false;
            if let Some(er) = scene.editor_rect {
                if contains_rect(&er, p.x, p.y) {
                    hit = true;
                }
            }
            if let Some(ir) = scene.chat_input_rect {
                if contains_rect(&ir, p.x, p.y) {
                    hit = true;
                }
            }
            hit
        };
        if resp.clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                if !over_native(p) {
                    self.bench.ui.pointer_down(p.x, p.y, scene);
                }
            }
        }
        if resp.dragged() {
            if let Some(p) = resp.interact_pointer_pos() {
                self.bench.ui.pointer_move(p.x, p.y, w, h);
            }
        }
        if resp.drag_stopped() {
            self.bench.ui.pointer_up();
        }
        if manual {
            let (scroll, hover) = ctx.input(|i| (i.smooth_scroll_delta, i.pointer.hover_pos()));
            if let Some(p) = hover {
                if scroll.y != 0.0 {
                    self.bench.ui.scroll(p.x, p.y, scroll.y, scene);
                }
            }
            // OS pointer move timing for the optional input-latency probe.
            let any_move = ctx.input(|i| {
                i.events.iter().any(|e| matches!(e, egui::Event::PointerMoved(_)))
            });
            if any_move {
                self.bench.os_probe_input_ms = Some(now_ms());
            }
        }
        let _ = &mut self.last_pointer_none;
    }

    fn handle_screenshot(&mut self, ctx: &egui::Context, info: &bench_common::FrameInfo) {
        if let Some(shot) = self.bench.args.shot.clone() {
            if !self.shot_requested && info.measuring && info.ms >= self.bench.args.shot_ms as f64 {
                self.shot_requested = true;
                self.shot_saved = true;
                ctx.request_screenshot(move |img| {
                    let (w, h) = (img.width(), img.height());
                    let mut rgba = Vec::with_capacity(w * h * 4);
                    for p in img.pixels() {
                        let [r, g, b, a] = p.to_srgba_unmultiplied();
                        rgba.extend_from_slice(&[r, g, b, a]);
                    }
                    let _ = bench_common::pngutil::write_png(&shot, w as u32, h as u32, &rgba);
                });
                ctx.request_repaint_after(Duration::from_millis(150));
            }
        }
    }

    fn schedule_repaint(&mut self, ctx: &egui::Context, info: &bench_common::FrameInfo, now: Instant) {
        if self.bench.args.manual {
            return;
        }
        // R2: schedule the *next absolute grid deadline* (anchor + n*period),
        // not now + period.  A late frame skips missed beats in
        // Bench::next_tick_in; idle/blank only wake at warmup/finish boundaries.
        if let Some(d) = self.bench.next_tick_in(now) {
            ctx.request_repaint_after(d.max(Duration::from_millis(1)));
        } else if let Some(d) = self.bench.wakeup_in(now) {
            ctx.request_repaint_after(d.max(Duration::from_millis(1)));
        }
        let _ = info;
    }
}

fn contains_rect(r: &[f32; 4], x: f32, y: f32) -> bool {
    x >= r[0] && y >= r[1] && x <= r[0] + r[2] && y <= r[1] + r[3]
}

fn to_rect(r: [f32; 4]) -> Rect {
    Rect::from_min_size(Pos2::new(r[0], r[1]), Vec2::new(r[2].max(0.0), r[3].max(0.0)))
}

fn to_color(c: scene::Col) -> Color32 {
    Color32::from_rgb(c.0, c.1, c.2)
}

fn estimate_script_height(text: &str, width: f32, size: f32) -> f32 {
    let mut lines = 0usize;
    for p in text.split('\n') {
        let w = bench_common::text_width(p, size);
        lines += (w / width.max(40.0)).ceil().max(1.0) as usize;
    }
    lines as f32 * (size * 1.42) + 12.0
}

fn now_ms() -> f64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let s = START.get_or_init(Instant::now);
    s.elapsed().as_secs_f64() * 1000.0
}

fn install_fonts_and_style(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let data = std::fs::read(FONT_PATH).unwrap_or_else(|e| panic!("read {FONT_PATH}: {e}"));
    fonts.font_data.insert("deng".into(), Arc::new(egui::FontData::from_owned(data)));
    for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts.families.entry(fam).or_default().insert(0, "deng".into());
    }
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.all_styles_mut(|style| {
        style.visuals = egui::Visuals::dark();
        style.visuals.override_text_color = Some(Color32::from_rgb(216, 219, 225));
        style.visuals.panel_fill = Color32::from_rgb(25, 27, 32);
        style.visuals.extreme_bg_color = Color32::from_rgb(27, 30, 35);
        style.visuals.selection.bg_fill = Color32::from_rgb(47, 78, 107);
        style.spacing.item_spacing = Vec2::new(0.0, 0.0);
        style.spacing.window_margin = egui::Margin::same(0);
        style.text_styles.insert(
            egui::TextStyle::Body,
            FontId::new(13.0, egui::FontFamily::Proportional),
        );
        style.text_styles.insert(
            egui::TextStyle::Button,
            FontId::new(13.0, egui::FontFamily::Proportional),
        );
        style.text_styles.insert(
            egui::TextStyle::Monospace,
            FontId::new(13.0, egui::FontFamily::Monospace),
        );
    });
    ctx.options_mut(|o| {
        o.max_passes = std::num::NonZeroUsize::new(2).unwrap();
    });
    let _ = theme::ACCENT;
}

impl App for EguiBenchApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut Frame) {
        let t_start = Instant::now();
        let info = self.bench.begin(t_start);
        // eframe calls App::ui once for every frame it paints.  This is the UI
        // callback boundary (start of the frame), not an OS present timestamp.
        self.bench.record_render(t_start, "egui_app_ui_callback");
        let ctx = ui.ctx().clone();
        let screen = ui.max_rect();
        let w = screen.width();
        let h = screen.height();

        self.ensure_assets(&ctx);
        if let Some(st) = self.stage.as_mut() {
            st.before_frame(&ctx, info.trace.frame);
        }

        if !self.logged_renderer {
            self.logged_renderer = true;
            self.record_renderer(frame, &ctx, w, h);
        }

        let case = self.bench.args.case.clone();
        let scene = {
            let ui_state = &self.bench.ui;
            match case.as_str() {
                "blank" => build_blank(w, h),
                "chat" | "script" => build_script(
                    self.bench.fixture.as_ref().unwrap(),
                    &info.trace,
                    &case,
                    ui_state,
                    w,
                    h,
                ),
                _ => build_editor(
                    self.bench.fixture.as_ref().unwrap(),
                    &info.trace,
                    &case,
                    ui_state,
                    w,
                    h,
                ),
            }
        };
        self.bench.record_scene(scene.stats);
        // Clear the whole window, then paint the draw list with egui's native painter.
        ui.painter().rect_filled(screen, 0.0, to_color(scene::BG));
        self.paint_scene(ui, &scene);
        self.draw_native_overlays(ui, w, h, &scene);
        self.handle_pointer(ui, &scene, w, h);
        self.handle_screenshot(&ctx, &info);
        self.schedule_repaint(&ctx, &info, t_start);

        let ui_ms = t_start.elapsed().as_secs_f64() * 1000.0;
        let done = self.bench.should_exit(t_start);
        let end = Instant::now();
        let input_to_submit = self.bench.os_probe_input_ms.take().map(|t| (now_ms() - t).max(0.0));
        self.bench.end_full(end, Some(ui_ms), None, input_to_submit);
        if done {
            self.bench.finish("elapsed");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    #[cfg(feature = "glow")]
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.bench.finish("exit");
    }

    #[cfg(not(feature = "glow"))]
    fn on_exit(&mut self) {
        self.bench.finish("exit");
    }
}

impl EguiBenchApp {
    fn record_renderer(&mut self, frame: &Frame, ctx: &egui::Context, w: f32, h: f32) {
        let ppp = ctx.pixels_per_point();
        self.bench.note("pixels_per_point", format!("{ppp:.4}"));
        self.bench.note("frame_logical_w", format!("{w:.2}"));
        self.bench.note("frame_logical_h", format!("{h:.2}"));
        self.bench.note("physical_w", format!("{:.1}", w * ppp));
        self.bench.note("physical_h", format!("{:.1}", h * ppp));
        self.bench.note("font", FONT_PATH);
        self.bench.note("adapter", self.adapter);
        #[cfg(feature = "wgpu")]
        {
            if let Some(rs) = frame.wgpu_render_state() {
                let ai = rs.adapter.get_info();
                self.bench.note("wgpu_adapter", ai.name.clone());
                self.bench.note("wgpu_backend", format!("{:?}", ai.backend));
                self.bench.note("wgpu_driver", format!("{} {}", ai.driver, ai.driver_info));
                self.bench.note("wgpu_device_type", format!("{:?}", ai.device_type));
                self.bench.note("surface_format", format!("{:?}", rs.target_format));
                self.bench.note("present_mode", "Fifo".to_string());
            }
        }
        #[cfg(feature = "glow")]
        {
            if let Some(gl) = frame.gl() {
                unsafe {
                    use eframe::glow::HasContext;
                    self.bench.note("gl_renderer", gl.get_parameter_string(eframe::glow::RENDERER));
                    self.bench.note("gl_version", gl.get_parameter_string(eframe::glow::VERSION));
                    self.bench.note("gl_vendor", gl.get_parameter_string(eframe::glow::VENDOR));
                }
            }
            self.bench.note("present_mode", "Glow swap_interval vsync (eframe default)".to_string());
        }
        let _ = self.logged_geometry;
        self.logged_geometry = true;
    }
}

/// Entry point used by both adapters.  The active cargo feature picks eframe's renderer.
pub fn run(adapter: &'static str) {
    let bench = Bench::new(adapter);
    let width = bench.args.width;
    let height = bench.args.height;
    let viewport = egui::ViewportBuilder::default()
        .with_inner_size([width, height])
        .with_min_inner_size([800.0, 520.0])
        .with_position([60.0, 40.0])
        .with_title(format!("AnimationAgent UI Bench · {adapter}"));
    let mut options = NativeOptions {
        viewport,
        centered: false,
        run_and_return: true,
        persist_window: false,
        ..Default::default()
    };
    #[cfg(feature = "wgpu")]
    {
        options.renderer = eframe::Renderer::Wgpu;
        options.wgpu_options = eframe::egui_wgpu::WgpuConfiguration::default().with_surface_config(
            eframe::egui_wgpu::SurfaceConfig {
                present_mode: eframe::egui_wgpu::wgpu::PresentMode::Fifo,
                desired_maximum_frame_latency: Some(2),
            },
        );
    }
    #[cfg(feature = "glow")]
    {
        options.renderer = eframe::Renderer::Glow;
        options.glow_options.vsync = true;
    }
    let res = eframe::run_native(
        &format!("AnimationAgent UI Bench · {adapter}"),
        options,
        Box::new(move |cc| Ok(Box::new(EguiBenchApp::new(cc, bench, adapter)))),
    );
    if let Err(e) = res {
        eprintln!("eframe error: {e}");
        std::process::exit(1);
    }
}
