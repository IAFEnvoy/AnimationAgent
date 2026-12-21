//! cpui 0.4.3 (DEEIX-AI/cpui) CPU-rendered adapter.
//!
//! The whole window is one cpui `custom_area` painted by our own `App::paint` through
//! `cpui_render::Frame` (the framework's full drawing API).  The screenplay editor uses
//! cpui's native `textarea` widget (its own IME / clipboard / undo path) in a floating overlay;
//! the chat input uses cpui's native `text_input`.  There is no GPU use at all.
use std::path::PathBuf;
use std::time::{Duration, Instant};

use aa_ui_bench::{WIDTH, HEIGHT};
use bench_common::scene::{self, build_blank, build_editor, build_script, Align, ImgId, Node, Scene};
use bench_common::{Bench, Phase};
use cpui::{App, Color, Font, FontSet, FontSpec, Frame, Options, Place, Rect, Sizing, Ui};

const FONT_PATH: &str = "C:/Windows/Fonts/Deng.ttf";

struct Stage {
    frames: Vec<Vec<u8>>,
    for_upload: bool,
    for_play: bool,
    current: usize,
    staged: Vec<u8>,
    last_upload: Option<usize>,
}

impl Stage {
    fn new(case: &str) -> Stage {
        let for_play = case == "play";
        let for_upload = case == "upload";
        let count = if for_play || for_upload { 4 } else { 1 };
        let frames: Vec<Vec<u8>> = (0..count).map(aa_ui_bench::frame).collect();
        Stage {
            staged: frames[0].clone(),
            frames,
            for_upload,
            for_play,
            current: 0,
            last_upload: if for_upload { Some(0) } else { None },
        }
    }

    fn before_frame(&mut self, frame_index: usize) {
        if self.for_upload {
            if self.last_upload != Some(frame_index) {
                if let Some(px) = self.frames.get(frame_index) {
                    // CPU path: the same full 1920x1080 RGBA8 refresh a GPU upload would cost.
                    self.staged.copy_from_slice(px);
                    self.current = frame_index;
                }
                self.last_upload = Some(frame_index);
            }
        } else if self.for_play {
            self.current = frame_index.min(self.frames.len() - 1);
        }
    }

    fn current(&self) -> &[u8] {
        if self.for_upload {
            &self.staged
        } else {
            &self.frames[self.current]
        }
    }
}

struct Images {
    mascot: (u32, u32, Vec<u8>),
    script: Option<(u32, u32, Vec<u8>)>,
}

struct CpuiBench {
    bench: Bench,
    script_text: String,
    stage: Option<Stage>,
    images: Option<Images>,
    scene: Option<Scene>,
    logged: bool,
    frame_pending: bool,
    cur_ui_ms: f64,
    cur_paint_ms: f64,
    last_paint_end: Option<Instant>,
    quit_after_paint: bool,
    paint_calls: u64,
}

fn to_color(c: scene::Col) -> Color {
    Color::hex(((c.0 as u32) << 16) | ((c.1 as u32) << 8) | c.2 as u32)
}

fn draw_rect(frame: &mut Frame<'_>, r: [f32; 4], fill: Color, radius: f32, stroke: Option<(Color, f32)>, clip: Rect) {
    let rect = Rect::new(r[0], r[1], r[2], r[3]);
    if radius > 0.0 {
        frame.rounded(rect, radius, fill);
    } else {
        frame.rect(rect, fill);
    }
    if let Some((sc, sw)) = stroke {
        let x = r[0];
        let y = r[1];
        let w = r[2];
        let h = r[3];
        let _ = clip;
        frame.rect(Rect::new(x, y, w, sw), sc);
        frame.rect(Rect::new(x, y + h - sw, w, sw), sc);
        frame.rect(Rect::new(x, y, sw, h), sc);
        frame.rect(Rect::new(x + w - sw, y, sw, h), sc);
    }
}

fn paint_scene(frame: &mut Frame<'_>, scene: &Scene, images: &Images, stage: &Stage) {
    let bounds = frame.bounds();
    let clip = bounds;
    for node in &scene.nodes {
        match node {
            Node::Rect { r, fill, radius, stroke } => {
                draw_rect(
                    frame,
                    *r,
                    to_color(*fill),
                    *radius,
                    stroke.map(|(c, w)| (to_color(c), w)),
                    clip,
                );
            }
            Node::Text { r, text, size, color, bold, align, clip: tclip } => {
                let font = if *bold {
                    Font::ui(*size).weight(cpui::FontWeight(700))
                } else {
                    Font::ui(*size)
                };
                let text_clip = match tclip {
                    Some(c) => Rect::new(c[0], c[1], c[2], c[3]).intersect(clip),
                    None => clip,
                };
                let mut x = r[0];
                if !matches!(align, Align::Left) {
                    let w = frame.measure(font, text);
                    x = match align {
                        Align::Center => r[0] + (r[2] - w) / 2.0,
                        Align::Right => r[0] + r[2] - w,
                        Align::Left => r[0],
                    };
                }
                let baseline = r[1] + r[3] / 2.0 + *size * 0.36;
                frame.text(font, (x, baseline), text, to_color(*color), text_clip);
            }
            Node::Line { x1, y1, x2, y2, color, width } => {
                let c = to_color(*color);
                if (y1 - y2).abs() <= 0.01 {
                    frame.rect(
                        Rect::new(x1.min(*x2), y1 - width / 2.0, (x2 - x1).abs(), *width),
                        c,
                    );
                } else if (x1 - x2).abs() <= 0.01 {
                    frame.rect(
                        Rect::new(x1 - width / 2.0, y1.min(*y2), *width, (y2 - y1).abs()),
                        c,
                    );
                } else {
                    let mut steps = ((x2 - x1).abs().max((y2 - y1).abs()) / 2.0).ceil() as i32;
                    steps = steps.clamp(1, 2000);
                    for i in 0..steps {
                        let t = i as f32 / steps as f32;
                        let px = x1 + (x2 - x1) * t;
                        let py = y1 + (y2 - y1) * t;
                        frame.rect(Rect::new(px, py, *width, *width), c);
                    }
                }
            }
            Node::Image { r, id } => {
                let rect = Rect::new(r[0], r[1], r[2], r[3]);
                match id {
                    ImgId::Mascot => {
                        let (w, h, px) = &images.mascot;
                        frame.pixels_scaled(rect, *w, *h, px, clip);
                    }
                    ImgId::Script => {
                        if let Some((w, h, px)) = &images.script {
                            frame.pixels_scaled(rect, *w, *h, px, clip);
                        }
                    }
                    ImgId::Stage => {
                        frame.pixels_scaled(rect, WIDTH as u32, HEIGHT as u32, stage.current(), clip);
                    }
                }
            }
            Node::Peaks { x0, x1, base_y, max_h, peaks, color } => {
                let n = 64.0_f32;
                let bw = (((x1 - x0) / n) - 1.0).max(1.0);
                let c = to_color(*color);
                for (j, pk) in peaks.iter().enumerate() {
                    if *pk == 0 {
                        continue;
                    }
                    let x = x0 + (x1 - x0) * j as f32 / n;
                    let h = max_h * (*pk as f32) / 255.0;
                    frame.rect(Rect::new(x, base_y - h, bw, h), c);
                }
            }
        }
    }
}

impl CpuiBench {
    fn new(bench: Bench) -> Self {
        let mut bench = bench;
        bench.ui.renderer_label = "cpui · CPU".into();
        let script_text = bench
            .fixture
            .as_ref()
            .map(|f| f.paragraphs.join("\n"))
            .unwrap_or_default();
        CpuiBench {
            bench,
            script_text,
            stage: None,
            images: None,
            scene: None,
            logged: false,
            frame_pending: false,
            cur_ui_ms: 0.0,
            cur_paint_ms: 0.0,
            last_paint_end: None,
            quit_after_paint: false,
            paint_calls: 0,
        }
    }

    fn ensure_assets(&mut self) {
        let case = self.bench.args.case.clone();
        if case == "blank" {
            return;
        }
        if self.stage.is_none() {
            self.stage = Some(Stage::new(&case));
        }
        if self.images.is_none() {
            let mascot = bench_common::pngutil::decode_png(aa_ui_bench::MASCOT).expect("mascot");
            let script = bench_common::pngutil::decode_png(aa_ui_bench::SCRIPT).ok();
            self.images = Some(Images { mascot, script });
        }
    }

    fn finalize_pending(&mut self, fallback: Instant) {
        if !self.frame_pending {
            return;
        }
        let end = self.last_paint_end.unwrap_or(fallback);
        let ui_ms = self.cur_ui_ms + self.cur_paint_ms;
        self.frame_pending = false;
        self.bench.end_full(end, Some(ui_ms), None, None);
    }
}

impl App for CpuiBench {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let now0 = Instant::now();
        if self.quit_after_paint {
            self.finalize_pending(now0);
            self.bench.finish("elapsed");
            ui.quit();
            return;
        }
        if self.frame_pending && self.last_paint_end.is_some() {
            self.finalize_pending(now0);
            if self.bench.should_exit(now0) {
                self.bench.finish("elapsed");
                ui.quit();
                return;
            }
        }

        let t_start = Instant::now();
        let info = self.bench.begin(t_start);
        self.ensure_assets();
        let case = self.bench.args.case.clone();
        if let Some(st) = self.stage.as_mut() {
            st.before_frame(info.trace.frame);
        }

        let (w, h) = ui.window_size();
        if !self.logged {
            self.logged = true;
            self.bench.note("frame_logical_w", format!("{w:.2}"));
            self.bench.note("frame_logical_h", format!("{h:.2}"));
            self.bench.note("scale_factor", format!("{:.3}", ui.scale_factor()));
            self.bench.note("physical_w", format!("{:.1}", w * ui.scale_factor()));
            self.bench.note("physical_h", format!("{:.1}", h * ui.scale_factor()));
            self.bench.note("font", FONT_PATH);
            self.bench.note("renderer", "cpui software CPU rasterizer (softbuffer window)");
            self.bench.note("gpu", "none");
        }

        let scene = {
            let u = &self.bench.ui;
            match case.as_str() {
                "blank" => build_blank(w, h),
                "chat" | "script" => build_script(self.bench.fixture.as_ref().unwrap(), &info.trace, &case, u, w, h),
                _ => build_editor(self.bench.fixture.as_ref().unwrap(), &info.trace, &case, u, w, h),
            }
        };

        // Full-window custom painted area; this is the only heavy widget.
        let resp = ui
            .custom_area(0, Sizing::FILL, Sizing::FILL)
            .opaque()
            .track_pointer()
            .response();
        let _ = resp.rect();

        // Pointer / scroll -> shared hit testing (manual mode only; trace drives benchmark runs).
        let manual = self.bench.args.manual || self.bench.args.os_probe;
        let (ptr, pressed, released, down, scroll) = {
            let i = ui.input();
            (i.pointer, i.pressed, i.released, i.down, i.scroll)
        };
        let over_native = |x: f32, y: f32| -> bool {
            let inside = |r: &[f32; 4]| x >= r[0] && y >= r[1] && x <= r[0] + r[2] && y <= r[1] + r[3];
            scene.editor_rect.as_ref().is_some_and(inside) || scene.chat_input_rect.as_ref().is_some_and(inside)
        };
        if manual {
            self.bench.ui.pointer = ptr.map(|(x, y)| [x, y]);
            if pressed {
                if let Some((x, y)) = ptr {
                    if !over_native(x, y) {
                        self.bench.ui.pointer_down(x, y, &scene);
                    }
                }
            }
            if down && self.bench.ui.drag.is_some() {
                if let Some((x, y)) = ptr {
                    self.bench.ui.pointer_move(x, y, w, h);
                }
            }
            if released || !down {
                self.bench.ui.pointer_up();
            }
            if scroll != 0.0 {
                if let Some((x, y)) = ptr {
                    self.bench.ui.scroll(x, y, scroll, &scene);
                }
            }
        }

        // Native screenplay editor overlay (real cpui textarea widget, IME/clipboard/undo included).
        let script_mode = case == "chat" || case == "script";
        if script_mode {
            if let Some(er) = scene.editor_rect {
                let inner = [er[0] + 5.0, er[1] + 4.0, er[2] - 10.0, er[3] - 8.0];
                let mut text = std::mem::take(&mut self.script_text);
                ui.overlay(Place::At(inner[0], inner[1]))
                    .w(inner[2])
                    .h(inner[3])
                    .children(|ui| {
                        ui.textarea(&mut text).w_fill().h_fill().placeholder("在这里写剧本…");
                    });
                self.script_text = text;
                if case == "script" {
                    // Programmatic scroll/caret for the trace is handled by the shared scene only;
                    // cpui's Textarea owns its scroll state.  We report this difference in REPORT.md.
                    let _ = self.bench.last_scroll_for_scene();
                }
            }
        }
        if let Some(ir) = scene.chat_input_rect {
            let inner = [ir[0] + 5.0, ir[1] + 4.0, ir[2] - 10.0, ir[3] - 8.0];
            let mut text = std::mem::take(&mut self.bench.ui.input_text);
            ui.overlay(Place::At(inner[0], inner[1]))
                .w(inner[2])
                .h(inner[3])
                .children(|ui| {
                    ui.text_input(&mut text).w_fill().h_fill().placeholder("向 Agent 描述修改…");
                });
            self.bench.ui.input_text = text;
        }

        self.scene = Some(scene);
        self.cur_ui_ms = t_start.elapsed().as_secs_f64() * 1000.0;
        self.cur_paint_ms = 0.0;
        self.last_paint_end = None;
        self.frame_pending = true;

        if !self.bench.args.manual {
            let period = match case.as_str() {
                "hover" | "resize" | "tree" | "scrub" | "script" => Some(1000.0 / 60.0),
                "play" | "upload" => Some(40.0),
                "chat" => Some(50.0),
                _ => None,
            };
            if let Some(p) = period {
                // Schedule from the start of this frame to keep the driven trace phase aligned.
                ui.request_repaint_after(Duration::from_secs_f64(p / 1000.0));
            } else if let Some(d) = self.bench.wakeup_in(t_start) {
                ui.request_repaint_after(d);
            }
            if info.phase == Phase::Finished {
                ui.request_repaint();
            }
        }
    }

    fn paint(&mut self, _tag: u32, frame: &mut Frame<'_>, _rect: Rect) {
        let t = Instant::now();
        if let (Some(scene), Some(images), Some(stage)) = (&self.scene, &self.images, &self.stage) {
            paint_scene(frame, scene, images, stage);
        }
        let dt = t.elapsed().as_secs_f64() * 1000.0;
        self.paint_calls += 1;
        if self.frame_pending {
            self.cur_paint_ms += dt;
            let now = Instant::now();
            self.last_paint_end = Some(now);
            let ui_ms = self.cur_ui_ms + self.cur_paint_ms;
            let done = self.bench.should_exit(now);
            self.frame_pending = false;
            self.bench.end_full(now, Some(ui_ms), None, None);
            if done {
                self.quit_after_paint = true;
            }
        }
    }
}

fn main() {
    let bench = Bench::new("cpui");
    let mut fonts = FontSet::default();
    fonts.ui = vec![FontSpec::Path(PathBuf::from(FONT_PATH))];
    fonts.mono = fonts.ui.clone();
    let mut options = Options::new("AnimationAgent UI Bench · cpui");
    options.size = (bench.args.width, bench.args.height);
    options.position = Some((60.0, 40.0));
    options.appearance = cpui::Appearance::Dark;
    options.fonts = fonts;
    options.min_size = Some((760.0, 480.0));
    let app = CpuiBench::new(bench);
    if let Err(e) = cpui::run(options, app) {
        eprintln!("cpui error: {e}");
        std::process::exit(1);
    }
}
