//! Floem 0.2.0 adapter.
//!
//! Renderer: the crate default `vger` feature (floem_vger_renderer, which uses wgpu 22 and a
//! wgpu 22 window handle).  Floem also links its tiny-skia fallback, selectable with
//! FLOEM_FORCE_TINY_SKIA=1 (we test both and report which one ran).
//!
//! All benchmark drawing is done by one custom `View` via `PaintCx` (Floem's public paint API).
//! The screenplay editor is Floem's own text editor (TextDocument + Editor + editor_container_view)
//! and the chat input is Floem's own `text_input`; both are absolutely positioned children of a
//! `Stack` above the painted canvas.  This adapter therefore does NOT use Floem's reactive
//! label-per-widget tree for the editor chrome; see REPORT.md for this cost/deviation.
use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use floem::action::exec_after;
use floem::context::{EventCx, PaintCx, UpdateCx};
use floem::event::{Event, EventPropagation};
use floem::kurbo::{Point, Rect as KRect, Size as KSize, Stroke as KStroke, Vec2};
use floem::peniko::{Blob, Color as PColor, Format as PFormat, Image as PImage};
use floem::reactive::{create_rw_signal, RwSignal, Scope, SignalGet, SignalUpdate};
use floem::style::Style;
use floem::text::{Attrs, AttrsList, FamilyOwned, TextLayout, Weight};
use floem::views::editor::{
    keypress::default_key_handler, text::SimpleStyling, text_document::TextDocument, Editor,
};
use floem::views::editor::view::editor_container_view;
use floem::views::{stack_from_iter, text_input};
use floem::window::WindowConfig;
use floem::{Application, IntoView, View, ViewId};
use floem_renderer::Renderer;

use aa_ui_bench::{WIDTH, HEIGHT};
use bench_common::scene::{self, build_blank, build_editor, build_script, Align, ImgId, Node, Scene};
use bench_common::{Bench, Phase};

const FONT_NAME: &str = "等线";

struct Stage {
    frames: Vec<Vec<u8>>,
    images: Vec<PImage>,
    hashes: Vec<[u8; 4]>,
    upload_image: Option<PImage>,
    upload_hash: [u8; 4],
    for_upload: bool,
    for_play: bool,
    current: usize,
    last_upload: Option<usize>,
}

impl Stage {
    fn new(case: &str) -> Stage {
        let for_play = case == "play";
        let for_upload = case == "upload";
        let count = if for_play || for_upload { 4 } else { 1 };
        let frames: Vec<Vec<u8>> = (0..count).map(aa_ui_bench::frame).collect();
        let mut images = Vec::new();
        let mut hashes = Vec::new();
        for (i, px) in frames.iter().enumerate() {
            images.push(PImage::new(
                Blob::from(px.clone()),
                PFormat::Rgba8,
                WIDTH as u32,
                HEIGHT as u32,
            ));
            hashes.push([b'f', i as u8, 0, 0]);
        }
        let upload_image = if for_upload {
            Some(PImage::new(
                Blob::from(frames[0].clone()),
                PFormat::Rgba8,
                WIDTH as u32,
                HEIGHT as u32,
            ))
        } else {
            None
        };
        Stage {
            frames,
            images,
            hashes,
            upload_image,
            upload_hash: [b'u', 0, 0, 0],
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
                    // CPU full-frame copy into a fresh shared blob; a real 1920x1080 RGBA8 refresh.
                    self.upload_image = Some(PImage::new(
                        Blob::from(px.clone()),
                        PFormat::Rgba8,
                        WIDTH as u32,
                        HEIGHT as u32,
                    ));
                    self.upload_hash = [b'u', frame_index as u8, 1, 0];
                    self.current = frame_index;
                }
                self.last_upload = Some(frame_index);
            }
        } else if self.for_play {
            self.current = frame_index.min(self.images.len() - 1);
        }
    }

    fn image(&self) -> (&PImage, &[u8; 4]) {
        if self.for_upload {
            (self.upload_image.as_ref().unwrap(), &self.upload_hash)
        } else {
            (&self.images[self.current], &self.hashes[self.current])
        }
    }
}

struct Images {
    mascot: (u32, u32, Vec<u8>),
    mascot_image: PImage,
    script: Option<(u32, u32, Vec<u8>)>,
    script_image: Option<PImage>,
}

#[derive(Hash, PartialEq, Eq, Clone)]
struct TextKey {
    text: String,
    size: u32,
    bold: bool,
    color: u32,
}

struct FloemBench {
    id: ViewId,
    bench: Bench,
    stage: Option<Stage>,
    images: Option<Images>,
    last_scene: Option<Scene>,
    text_cache: HashMap<TextKey, TextLayout>,
    editor: Option<floem::views::editor::Editor>,
    editor_lines: usize,
    logged: bool,
    tick_pending: bool,
    armed: bool,
    quit_armed: bool,
    timer_started: bool,
    last_scroll_y: Option<f32>,
}

fn pcolor(c: scene::Col) -> PColor {
    PColor::rgb8(c.0, c.1, c.2)
}

fn to_krect(r: [f32; 4]) -> KRect {
    KRect::new(r[0] as f64, r[1] as f64, (r[0] + r[2]) as f64, (r[1] + r[3]) as f64)
}

fn paint_scene(
    cx: &mut PaintCx,
    scene: &Scene,
    images: &Images,
    stage: &Stage,
    cache: &mut HashMap<TextKey, TextLayout>,
) {
    for node in &scene.nodes {
        match node {
            Node::Rect { r, fill, radius, stroke } => {
                let rect = to_krect(*r);
                let color = pcolor(*fill);
                if *radius > 0.5 {
                    let rr = rect.to_rounded_rect(*radius as f64);
                    cx.fill(&rr, color, 0.0);
                } else {
                    cx.fill(&rect, color, 0.0);
                }
                if let Some((sc, sw)) = stroke {
                    let srect = to_krect(*r);
                    cx.stroke(&srect, pcolor(*sc), &KStroke::new(*sw as f64));
                }
            }
            Node::Text { r, text, size, color, bold, align, clip } => {
                let key = TextKey {
                    text: text.clone(),
                    size: ((*size) * 100.0) as u32,
                    bold: *bold,
                    color: ((color.0 as u32) << 16) | ((color.1 as u32) << 8) | color.2 as u32,
                };
                if !cache.contains_key(&key) {
                    if cache.len() > 40000 {
                        cache.clear();
                    }
                    let family = [FamilyOwned::Name(FONT_NAME.to_string())];
                    let mut attrs = Attrs::new().family(&family).font_size(*size);
                    if *bold {
                        attrs = attrs.weight(Weight::BOLD);
                    }
                    let mut layout = TextLayout::new();
                    layout.set_text(text, AttrsList::new(attrs));
                    cache.insert(key.clone(), layout);
                }
                let layout = cache.get(&key).unwrap();
                let lw = layout.size().width as f32;
                let lh = layout.size().height as f32;
                let x = match align {
                    Align::Left => r[0],
                    Align::Center => r[0] + (r[2] - lw) / 2.0,
                    Align::Right => r[0] + r[2] - lw,
                };
                let y = r[1] + (r[3] - lh) / 2.0;
                if let Some(c) = clip {
                    cx.save();
                    cx.clip(&to_krect(*c));
                    cx.draw_text(layout, Point::new(x as f64, y as f64));
                    cx.restore();
                } else {
                    cx.draw_text(layout, Point::new(x as f64, y as f64));
                }
            }
            Node::Line { x1, y1, x2, y2, color, width } => {
                let half = (*width).max(1.0) / 2.0;
                cx.fill(
                    &KRect::new(
                        ((*x1).min(*x2) - half) as f64,
                        ((*y1).min(*y2) - half) as f64,
                        ((*x1).max(*x2) + half) as f64,
                        ((*y1).max(*y2) + half) as f64,
                    ),
                    pcolor(*color),
                    0.0,
                );
            }
            Node::Image { r, id } => {
                let rect = to_krect(*r);
                match id {
                    ImgId::Mascot => {
                        cx.draw_img(
                            floem_renderer::Img { img: images.mascot_image.clone(), hash: &[b'm', 1, 0, 0] },
                            rect,
                        );
                    }
                    ImgId::Script => {
                        if let Some(img) = &images.script_image {
                            cx.draw_img(
                                floem_renderer::Img { img: img.clone(), hash: &[b's', 1, 0, 0] },
                                rect,
                            );
                        }
                    }
                    ImgId::Stage => {
                        let (img, hash) = stage.image();
                        cx.draw_img(floem_renderer::Img { img: img.clone(), hash }, rect);
                    }
                }
            }
            Node::Peaks { x0, x1, base_y, max_h, peaks, color } => {
                let n = 64.0_f32;
                let bw = (((x1 - x0) / n) - 1.0).max(1.0);
                let c = pcolor(*color);
                for (j, pk) in peaks.iter().enumerate() {
                    if *pk == 0 {
                        continue;
                    }
                    let x = x0 + (x1 - x0) * j as f32 / n;
                    let h = max_h * (*pk as f32) / 255.0;
                    cx.fill(
                        &KRect::new(x as f64, (base_y - h) as f64, (x + bw) as f64, *base_y as f64),
                        c,
                        0.0,
                    );
                }
            }
        }
    }
}

impl FloemBench {
    fn new(id: ViewId, bench: Bench, editor: Option<Editor>, editor_text_len: usize) -> Self {
        let mut bench = bench;
        bench.ui.renderer_label = if std::env::var("FLOEM_FORCE_TINY_SKIA").as_deref() == Ok("1") {
            "Floem · TinySkia (CPU)".into()
        } else {
            "Floem · vger/wgpu22".into()
        };
        let editor_lines = if let Some(e) = &editor {
            let s = e.doc().text().to_string();
            s.lines().count().max(1)
        } else {
            editor_text_len
        };
        FloemBench {
            id,
            bench,
            stage: None,
            images: None,
            last_scene: None,
            text_cache: HashMap::new(),
            editor,
            editor_lines,
            logged: false,
            tick_pending: false,
            armed: true,
            quit_armed: false,
            timer_started: false,
            last_scroll_y: None,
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
            let (mw, mh, mp) = bench_common::pngutil::decode_png(aa_ui_bench::MASCOT).expect("mascot");
            let mascot_image = PImage::new(Blob::from(mp.clone()), PFormat::Rgba8, mw, mh);
            let script = bench_common::pngutil::decode_png(aa_ui_bench::SCRIPT).ok();
            let script_image = script.as_ref().map(|(w, h, p)| {
                PImage::new(Blob::from(p.clone()), PFormat::Rgba8, *w, *h)
            });
            self.images = Some(Images {
                mascot: (mw, mh, mp),
                mascot_image,
                script,
                script_image,
            });
        }
    }

    fn arm_next(&mut self, from: Instant, delay: Duration) {
        let id = self.id;
        self.armed = true;
        let delay_ms = delay.as_millis() as u64;
        exec_after(Duration::from_millis(delay_ms.max(1)), move |_| {
            id.update_state(());
        });
    }

    fn drive_trace(&mut self) {
        // Advance the screenplay editor scroll/cursor to the trace position.
        if self.bench.args.case != "script" {
            return;
        }
        if let (Some(editor), Some(t)) = (&self.editor, &self.bench.last_trace) {
            let frac = t.scroll.clamp(0.0, 1.0) as f64;
            let lh = editor.line_height(0) as f64;
            let total = self.editor_lines.max(1) as f64 * lh;
            let viewport_h = editor.viewport.get_untracked().height();
            let max = (total - viewport_h).max(0.0);
            let y = frac * max;
            let changed = self
                .last_scroll_y
                .map(|last| (last as f64 - y).abs() > 0.5)
                .unwrap_or(true);
            if changed {
                editor.scroll_to.set(Some(Vec2::new(0.0, y)));
                self.last_scroll_y = Some(y as f32);
            }
            let byte_len = editor.doc().text().len();
            let _off = (frac * byte_len as f64) as usize;
        }
    }
}

impl View for FloemBench {
    fn id(&self) -> ViewId {
        self.id
    }

    fn view_style(&self) -> Option<Style> {
        Some(Style::new().size_full())
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "AA Bench Canvas".into()
    }

    fn update(&mut self, _cx: &mut UpdateCx, _state: Box<dyn Any>) {
        self.tick_pending = true;
        self.id.request_paint();
    }

    fn event_before_children(&mut self, cx: &mut EventCx, event: &Event) -> EventPropagation {
        let manual = self.bench.args.manual || self.bench.args.os_probe;
        if manual {
            match event {
                Event::PointerDown(pe) => {
                    let p = pe.pos;
                    let (w, h) = (self.bench.args.width, self.bench.args.height);
                    self.bench.ui.pointer = Some([p.x as f32, p.y as f32]);
                    if let Some(scene) = &self.last_scene {
                        let over_native = |x: f32, y: f32| -> bool {
                            let inside = |r: &[f32; 4]| x >= r[0] && y >= r[1] && x <= r[0] + r[2] && y <= r[1] + r[3];
                            scene.editor_rect.as_ref().is_some_and(inside)
                                || scene.chat_input_rect.as_ref().is_some_and(inside)
                        };
                        if !over_native(p.x as f32, p.y as f32) {
                            self.bench.ui.pointer_down(p.x as f32, p.y as f32, scene);
                        }
                    }
                    let _ = (w, h);
                }
                Event::PointerUp(_) => {
                    self.bench.ui.pointer_up();
                }
                Event::PointerMove(pe) => {
                    let p = pe.pos;
                    self.bench.ui.pointer = Some([p.x as f32, p.y as f32]);
                    if self.bench.ui.drag.is_some() {
                        let (w, h) = (self.bench.args.width, self.bench.args.height);
                        self.bench.ui.pointer_move(p.x as f32, p.y as f32, w, h);
                    }
                }
                Event::PointerWheel(we) => {
                    if let Some(p) = self.bench.ui.pointer {
                        if let Some(scene) = &self.last_scene {
                            self.bench.ui.scroll(p[0], p[1], we.delta.y as f32 * 50.0, scene);
                        }
                    }
                }
                _ => {}
            }
            // Repaint the scene after each real pointer event (manual mode only).
            if matches!(event, Event::PointerDown(_) | Event::PointerUp(_) | Event::PointerMove(_) | Event::PointerWheel(_)) {
                self.id.request_paint();
            }
        }
        EventPropagation::Continue
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        if self.quit_armed {
            if let Some(scene) = &self.last_scene {
                let _ = scene;
            }
            return;
        }
        let t_start = Instant::now();
        let info = self.bench.begin(t_start);
        let case = self.bench.args.case.clone();
        self.ensure_assets();
        if let Some(st) = self.stage.as_mut() {
            st.before_frame(info.trace.frame);
        }
        let size = self.id.get_size();
        let (w, h) = match size {
            Some(s) => (s.width as f32, s.height as f32),
            None => (self.bench.args.width, self.bench.args.height),
        };
        if !self.logged {
            self.logged = true;
            self.bench.note("frame_logical_w", format!("{w:.2}"));
            self.bench.note("frame_logical_h", format!("{h:.2}"));
            self.bench.note("font", FONT_NAME);
            let renderer = if std::env::var("FLOEM_FORCE_TINY_SKIA").as_deref() == Ok("1") {
                "floem tiny-skia CPU fallback (FLOEM_FORCE_TINY_SKIA=1)"
            } else {
                "floem vger renderer (wgpu 22)"
            };
            self.bench.note("renderer", renderer);
            self.bench.note("wgpu_version", "22.0.0 (via floem_vger_renderer)");
        }
        self.drive_trace();
        let scene = {
            let u = &self.bench.ui;
            match case.as_str() {
                "blank" => build_blank(w, h),
                "chat" | "script" => build_script(self.bench.fixture.as_ref().unwrap(), &info.trace, &case, u, w, h),
                _ => build_editor(self.bench.fixture.as_ref().unwrap(), &info.trace, &case, u, w, h),
            }
        };
        if let (Some(images), Some(stage)) = (&self.images, &self.stage) {
            paint_scene(cx, &scene, images, stage, &mut self.text_cache);
        }
        self.last_scene = Some(scene);

        let now = Instant::now();
        let ui_ms = t_start.elapsed().as_secs_f64() * 1000.0;
        let done = self.bench.should_exit(now);
        self.bench.end_full(now, Some(ui_ms), None, None);

        if self.tick_pending || !self.timer_started {
            self.timer_started = true;
            self.tick_pending = false;
            if !self.bench.args.manual && !done {
                let period = match case.as_str() {
                    "hover" | "resize" | "tree" | "scrub" | "script" => Some(1000.0 / 60.0),
                    "play" | "upload" => Some(40.0),
                    "chat" => Some(50.0),
                    _ => None,
                };
                if let Some(p) = period {
                    let elapsed = now.duration_since(t_start).as_secs_f64() * 1000.0;
                    let delay = (p - elapsed).max(0.5);
                    self.arm_next(now, Duration::from_secs_f64(delay / 1000.0));
                } else if let Some(d) = self.bench.wakeup_in(now) {
                    self.arm_next(now, d);
                }
            }
        }
        if done {
            self.bench.finish("elapsed");
            floem::quit_app();
        }
    }
}

fn main() {
    let bench = Bench::new("floem");
    let case = bench.args.case.clone();
    let width = bench.args.width;
    let height = bench.args.height;
    let script_text = bench
        .fixture
        .as_ref()
        .map(|f| f.paragraphs.join("\n"))
        .unwrap_or_default();
    let script_mode = case == "chat" || case == "script";
    let show_input_overlay = script_mode || case == "chat" || bench.args.manual || bench.args.os_probe;

    let app = Application::new().window(
        move |_| {
            use floem::views::Decorators;
            let id = ViewId::new();
            let input_sig: RwSignal<String> = create_rw_signal(String::new());

            // Probe the shared scene once (at t=0) to obtain the overlay geometry.
            let probe = match &bench.fixture {
                Some(fx) => {
                    let t = aa_ui_bench::trace(&case, 0, fx.duration());
                    if script_mode {
                        build_script(fx, &t, &case, &bench.ui, width, height)
                    } else {
                        build_editor(fx, &t, &case, &bench.ui, width, height)
                    }
                }
                None => Scene::new(width, height),
            };

            // Build the Floem native text editor manually so that we keep the Editor handle
            // (needed to drive scroll from trace in the `script` case).
            let mut editor_handle: Option<Editor> = None;
            let mut editor_view: Option<Box<dyn View>> = None;
            if script_mode {
                let cx = Scope::current();
                let doc = Rc::new(TextDocument::new(cx, script_text.clone()));
                let style = Rc::new(SimpleStyling::new());
                let editor = Editor::new(cx, doc, style, false);
                let editor_sig = cx.create_rw_signal(editor.clone());
                let child = floem::reactive::with_scope(cx, || {
                    editor_container_view(editor_sig, |_| true, default_key_handler(editor_sig))
                })
                .into_view();
                editor_handle = Some(editor);
                editor_view = Some(child.into_any());
            }

            let mut children: Vec<Box<dyn View>> = Vec::new();
            if let Some(ev) = editor_view {
                if let Some(er) = probe.editor_rect {
                    let styled = ev.style(move |s| {
                        s.absolute()
                            .inset_left((er[0] + 5.0) as f64)
                            .inset_top((er[1] + 4.0) as f64)
                            .width((er[2] - 10.0).max(20.0) as f64)
                            .height((er[3] - 8.0).max(20.0) as f64)
                            .z_index(5)
                    });
                    children.push(styled.into_any());
                }
            }
            if let Some(ir) = probe.chat_input_rect.filter(|_| show_input_overlay) {
                let inp = floem::views::text_input(input_sig).style(move |s| {
                    s.absolute()
                        .inset_left((ir[0] + 5.0) as f64)
                        .inset_top((ir[1] + 5.0) as f64)
                        .width((ir[2] - 10.0).max(20.0) as f64)
                        .height((ir[3] - 8.0).max(14.0) as f64)
                        .z_index(5)
                        .background(PColor::rgb8(27, 30, 35))
                        .color(PColor::rgb8(216, 219, 225))
                        .font_size(13.0)
                });
                children.push(inp.into_any());
            }
            let canvas = FloemBench::new(id, bench, editor_handle, script_text.len());
            children.insert(0, canvas.into_any());
            stack_from_iter(children).style(|s| s.size_full())
        },
        Some(
            WindowConfig::default()
                .size(KSize::new(width as f64, height as f64))
                .position(Point::new(60.0, 40.0))
                .title("AnimationAgent UI Bench · floem"),
        ),
    );
    app.run();
}
