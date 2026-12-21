//! Slint 1.19.1 adapter shared by slint-wgpu (FemtoVG on wgpu 30) and slint-software.
//!
//! The editor window is a Slint component whose geometry comes from the shared draw list,
//! translated into Slint's own items:
//!   * plain rectangles / lines / waveform bars are batched into SVG `Path.commands` strings
//!     grouped by colour (one Path per colour, repainted by Slint's renderer),
//!   * rounded rectangles are real `Rectangle` model items,
//!   * every text node is a real `Text` item (model),
//!   * images are Slint `Image`s (SharedPixelBuffer -> renderer upload).
//! The screenplay editor and chat input are Slint's std-widgets `TextEdit` / `LineEdit`
//! (native IME / clipboard / undo path of Slint).
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use aa_ui_bench::{HEIGHT, WIDTH};
use bench_common::scene::{self, build_blank, build_editor, build_script, Align, ImgId, Node, Scene};
use bench_common::{Bench, Phase};
use slint::{
    ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode,
    VecModel,
};

slint::slint! {
    #[edition = "1.19"]
    import { TextEdit, LineEdit } from "std-widgets.slint";

    struct BsRect {
        x: float, y: float, w: float, h: float,
        color: color, radius: float, stroke-w: float, stroke: color,
    }
    struct BsText {
        x: float, y: float, w: float, h: float,
        text: string, font-size: float, color: color,
        bold: bool, align: int, clip: bool,
    }
    struct BsPath {
        commands: string, fill: color, stroke: color, stroke-w: float,
    }
    struct BsImage {
        kind: int, x: float, y: float, w: float, h: float,
    }

    export component BenchWindow inherits Window {
        in property <[BsRect]> rects;
        in property <[BsText]> texts;
        in property <[BsPath]> paths;
        in property <[BsImage]> images;
        in property <image> stage-img;
        in property <image> mascot-img;
        in property <image> script-img;
        in-out property <string> script-text;
        in-out property <string> input-text;
        in property <bool> show-script: false;
        in property <bool> show-input: false;
        in property <float> ov-x: 0;
        in property <float> ov-y: 0;
        in property <float> ov-w: 0;
        in property <float> ov-h: 0;
        in property <float> ip-x: 0;
        in property <float> ip-y: 0;
        in property <float> ip-w: 0;
        in property <float> ip-h: 0;
        in property <float> script-scroll: 0;
        out property <length> script-content-h <=> script-edit.content-height;

        width: 1360px;
        height: 850px;
        background: #191b20;

        for p in paths : Path {
            x: 0px; y: 0px;
            width: root.width; height: root.height;
            viewbox-x: 0; viewbox-y: 0;
            viewbox-width: root.width / 1px;
            viewbox-height: root.height / 1px;
            fit: ImageFit.fill;
            commands: p.commands;
            fill: p.fill;
            stroke: p.stroke;
            stroke-width: p.stroke-w * 1px;
            anti-alias: false;
        }

        for r in rects : Rectangle {
            x: r.x * 1px; y: r.y * 1px;
            width: r.w * 1px; height: r.h * 1px;
            background: r.color;
            border-radius: r.radius * 1px;
            border-width: r.stroke-w * 1px;
            border-color: r.stroke;
        }

        for im in images : Image {
            x: im.x * 1px; y: im.y * 1px;
            width: im.w * 1px; height: im.h * 1px;
            source: im.kind == 0 ? root.stage-img : (im.kind == 1 ? root.mascot-img : root.script-img);
            image-fit: fill;
        }

        for t in texts : Rectangle {
            x: t.x * 1px; y: t.y * 1px;
            width: t.w * 1px; height: t.h * 1px;
            clip: t.clip;
            background: transparent;
            Text {
                x: 0; y: 0;
                width: parent.width; height: parent.height;
                text: t.text;
                font-size: t.font-size * 1px;
                color: t.color;
                font-weight: t.bold ? 700 : 400;
                horizontal-alignment: t.align == 0 ? left : (t.align == 1 ? center : right);
                vertical-alignment: center;
                wrap: no-wrap;
                overflow: elide;
            }
        }

        script-edit := TextEdit {
            visible: root.show-script;
            x: root.ov-x * 1px; y: root.ov-y * 1px;
            width: root.ov-w * 1px; height: root.ov-h * 1px;
            text <=> root.script-text;
            font-size: 13px;
            wrap: word-wrap;
        }

        input-edit := LineEdit {
            visible: root.show-input;
            x: root.ip-x * 1px; y: root.ip-y * 1px;
            width: root.ip-w * 1px; height: root.ip-h * 1px;
            text <=> root.input-text;
            font-size: 13px;
        }

        public function set-script-scroll(y: float) {
            script-edit.content-y = y * 1px;
        }
        public function set-script-caret(idx: int) {
            script-edit.set-selection-offsets(idx, idx);
        }
    }
}

struct Stage {
    frames: Vec<Vec<u8>>,
    images: Vec<Image>,
    for_upload: bool,
    for_play: bool,
    current: usize,
    last_upload: Option<usize>,
    upload_image: Option<Image>,
}

impl Stage {
    fn new(case: &str) -> Stage {
        let for_upload = case == "upload";
        let for_play = case == "play";
        let count = if for_upload || for_play { 4 } else { 1 };
        let frames: Vec<Vec<u8>> = (0..count).map(aa_ui_bench::frame).collect();
        let images = frames.iter().map(|p| rgba_image(p, WIDTH as u32, HEIGHT as u32)).collect();
        let upload_image = if for_upload {
            Some(rgba_image(&frames[0], WIDTH as u32, HEIGHT as u32))
        } else {
            None
        };
        Stage {
            frames,
            images,
            for_upload,
            for_play,
            current: 0,
            last_upload: if for_upload { Some(0) } else { None },
            upload_image,
        }
    }
    fn before_frame(&mut self, frame_index: usize) {
        if self.for_upload {
            if self.last_upload != Some(frame_index) {
                if let Some(px) = self.frames.get(frame_index) {
                    self.upload_image = Some(rgba_image(px, WIDTH as u32, HEIGHT as u32));
                    self.current = frame_index;
                }
                self.last_upload = Some(frame_index);
            }
        } else if self.for_play {
            self.current = frame_index.min(self.images.len() - 1);
        }
    }
    fn image(&self) -> Image {
        if self.for_upload {
            self.upload_image.clone().unwrap()
        } else {
            self.images[self.current].clone()
        }
    }
}

fn rgba_image(rgba: &[u8], w: u32, h: u32) -> Image {
    let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(rgba, w, h);
    Image::from_rgba8(buf)
}

fn sc(c: scene::Col) -> slint::Color {
    slint::Color::from_rgb_u8(c.0, c.1, c.2)
}

fn transparent() -> slint::Color {
    slint::Color::from_argb_u8(0, 0, 0, 0)
}

struct State {
    bench: Bench,
    script_text: String,
    stage: Option<Stage>,
    mascot: Option<Image>,
    script_img: Option<Image>,
    rect_model: Rc<VecModel<BsRect>>,
    text_model: Rc<VecModel<BsText>>,
    path_model: Rc<VecModel<BsPath>>,
    image_model: Rc<VecModel<BsImage>>,
    logged: bool,
    started: bool,
}

thread_local! {
    static STATE: RefCell<Option<Rc<RefCell<State>>>> = const { RefCell::new(None) };
    /// Timestamps published by Slint's rendering notifier.  `AfterRendering`
    /// fires after the item scene was rendered, before back-buffer present.
    static RENDER_EVENTS: RefCell<Vec<Instant>> = const { RefCell::new(Vec::new()) };
}

fn flush_render_events(st: &mut State) {
    let events: Vec<Instant> = RENDER_EVENTS.with(|q| std::mem::take(&mut *q.borrow_mut()));
    // Slint may render the still-empty initial window before the first tick
    // has filled its models.  That is not the first non-empty idle screen;
    // discard notifier events until the first tick has actually run.
    if !st.started {
        return;
    }
    for at in events {
        st.bench.record_render(at, "slint_after_rendering");
    }
}

fn ensure_assets(st: &mut State) {
    let case = st.bench.args.case.clone();
    if case == "blank" {
        return;
    }
    if st.stage.is_none() {
        st.stage = Some(Stage::new(&case));
    }
    if st.mascot.is_none() {
        let (mw, mh, mp) = bench_common::pngutil::decode_png(aa_ui_bench::MASCOT).expect("mascot");
        st.mascot = Some(rgba_image(&mp, mw, mh));
        if let Ok((sw, sh, sp)) = bench_common::pngutil::decode_png(aa_ui_bench::SCRIPT) {
            st.script_img = Some(rgba_image(&sp, sw, sh));
        }
    }
}

fn queue_rect(groups: &mut Vec<(u32, String)>, color: scene::Col, x: f32, y: f32, w: f32, h: f32) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let key = ((color.0 as u32) << 16) | ((color.1 as u32) << 8) | color.2 as u32;
    let idx = match groups.iter().position(|(k, _)| *k == key) {
        Some(i) => i,
        None => {
            groups.push((key, String::new()));
            groups.len() - 1
        }
    };
    use std::fmt::Write;
    let s = &mut groups[idx].1;
    let _ = write!(s, "M{x:.1} {y:.1}H{:.1}V{:.1}H{x:.1}Z", x + w, y + h);
}

fn fill_models(st: &State, scene: &Scene, app: &BenchWindow) {
    let mut rects: Vec<BsRect> = Vec::new();
    let mut texts: Vec<BsText> = Vec::new();
    let mut images: Vec<BsImage> = Vec::new();
    let mut groups: Vec<(u32, String)> = Vec::new();

    for node in &scene.nodes {
        match node {
            Node::Rect { r, fill, radius, stroke } => {
                if *radius > 0.5 || stroke.is_some() {
                    rects.push(BsRect {
                        x: r[0],
                        y: r[1],
                        w: r[2],
                        h: r[3],
                        color: sc(*fill),
                        radius: *radius,
                        stroke_w: stroke.map(|(_, w)| w).unwrap_or(0.0),
                        stroke: stroke.map(|(c, _)| sc(c)).unwrap_or_else(transparent),
                    });
                } else {
                    queue_rect(&mut groups, *fill, r[0], r[1], r[2], r[3]);
                }
            }
            Node::Text { r, text, size, color, bold, align, clip } => {
                texts.push(BsText {
                    x: r[0],
                    y: r[1],
                    w: r[2],
                    h: r[3],
                    text: SharedString::from(text.as_str()),
                    font_size: *size,
                    color: sc(*color),
                    bold: *bold,
                    align: match align {
                        Align::Left => 0,
                        Align::Center => 1,
                        Align::Right => 2,
                    },
                    clip: clip.is_some(),
                });
            }
            Node::Line { x1, y1, x2, y2, color, width } => {
                let half = (*width).max(1.0) / 2.0;
                queue_rect(
                    &mut groups,
                    *color,
                    x1.min(*x2) - half,
                    y1.min(*y2) - half,
                    (x2 - x1).abs() + half * 2.0,
                    (y2 - y1).abs() + half * 2.0,
                );
            }
            Node::Image { r, id } => {
                images.push(BsImage {
                    kind: match id {
                        ImgId::Stage => 0,
                        ImgId::Mascot => 1,
                        ImgId::Script => 2,
                    },
                    x: r[0],
                    y: r[1],
                    w: r[2],
                    h: r[3],
                });
            }
            Node::Peaks { x0, x1, base_y, max_h, peaks, color } => {
                let n = 64.0_f32;
                let bw = (((x1 - x0) / n) - 1.0).max(1.0);
                for (j, pk) in peaks.iter().enumerate() {
                    if *pk == 0 {
                        continue;
                    }
                    let x = x0 + (x1 - x0) * j as f32 / n;
                    let h = max_h * (*pk as f32) / 255.0;
                    queue_rect(&mut groups, *color, x, base_y - h, bw, h);
                }
            }
        }
    }
    let paths: Vec<BsPath> = groups
        .into_iter()
        .map(|(key, commands)| BsPath {
            commands: SharedString::from(commands),
            fill: slint::Color::from_rgb_u8((key >> 16) as u8, (key >> 8) as u8, key as u8),
            stroke: transparent(),
            stroke_w: 0.0,
        })
        .collect();

    st.path_model.set_vec(paths);
    st.rect_model.set_vec(rects);
    st.text_model.set_vec(texts);
    st.image_model.set_vec(images);
    let _ = app;
}

fn tick(state: &Rc<RefCell<State>>, app: &BenchWindow) {
    let t_start = Instant::now();
    let mut st = state.borrow_mut();
    flush_render_events(&mut st);
    let info = st.bench.begin(t_start);
    ensure_assets(&mut st);
    let case = st.bench.args.case.clone();
    if let Some(stage) = st.stage.as_mut() {
        stage.before_frame(info.trace.frame);
    }
    let (w, h) = (st.bench.args.width, st.bench.args.height);
    if !st.logged {
        st.logged = true;
        st.bench.note("frame_logical_w", format!("{w:.2}"));
        st.bench.note("frame_logical_h", format!("{h:.2}"));
        #[cfg(feature = "wgpu")]
        {
            st.bench.note("renderer", "Slint FemtoVG on wgpu 30 (renderer-femtovg-wgpu, unstable-wgpu-30)");
            st.bench.note("wgpu_version", "30.x (slint::wgpu_30)");
        }
        #[cfg(feature = "software")]
        {
            st.bench.note("renderer", "Slint software renderer (i-slint-renderer-software, CPU)");
            st.bench.note("gpu", "none");
        }
    }

    let scene = {
        let u = &st.bench.ui;
        match case.as_str() {
            "blank" => build_blank(w, h),
            "chat" | "script" => build_script(st.bench.fixture.as_ref().unwrap(), &info.trace, &case, u, w, h),
            _ => build_editor(st.bench.fixture.as_ref().unwrap(), &info.trace, &case, u, w, h),
        }
    };
    st.bench.record_scene(scene.stats);
    fill_models(&st, &scene, app);

    // images / properties
    if let Some(stage) = &st.stage {
        app.set_stage_img(stage.image());
    }
    if let Some(m) = &st.mascot {
        app.set_mascot_img(m.clone());
    }
    if let Some(s) = &st.script_img {
        app.set_script_img(s.clone());
    }
    let script_mode = case == "chat" || case == "script";
    app.set_show_script(script_mode);
    if let Some(er) = scene.editor_rect {
        app.set_ov_x(er[0] + 7.0);
        app.set_ov_y(er[1] + 5.0);
        app.set_ov_w((er[2] - 14.0).max(40.0));
        app.set_ov_h((er[3] - 10.0).max(30.0));
    }
    let show_input = script_mode || st.bench.args.manual || st.bench.args.os_probe;
    app.set_show_input(show_input);
    if let Some(ir) = scene.chat_input_rect {
        app.set_ip_x(ir[0] + 8.0);
        app.set_ip_y(ir[1] + 6.0);
        app.set_ip_w((ir[2] - 16.0).max(20.0));
        app.set_ip_h((ir[3] - 12.0).max(16.0));
    }
    if case == "script" {
        // content height exposed by Slint's own TextEdit (logical px).
        let content_h = app.get_script_content_h();
        let er = scene.editor_rect.unwrap_or([0.0, 0.0, w, h]);
        let max_scroll = (content_h - er[3]).max(0.0);
        let y = info.trace.scroll.clamp(0.0, 1.0) * max_scroll;
        app.set_script_scroll(y);
        app.invoke_set_script_scroll(y);
        let chars = st.script_text.chars().count().max(1);
        let idx = (info.trace.scroll.clamp(0.0, 1.0) * chars as f32) as i32;
        let byte_idx = st
            .script_text
            .char_indices()
            .nth(idx.max(0) as usize)
            .map(|(b, _)| b)
            .unwrap_or(0) as i32;
        app.invoke_set_script_caret(byte_idx);
        let _ = &mut st.script_text;
    }
    let ui_ms = t_start.elapsed().as_secs_f64() * 1000.0;
    let now = Instant::now();
    let done = st.bench.should_exit(now);
    flush_render_events(&mut st);
    st.bench.end_full(now, Some(ui_ms), None, None);
    if done {
        st.bench.finish("elapsed");
        let _ = slint::quit_event_loop();
        return;
    }
    st.started = true;

    if !st.bench.args.manual {
        // R2 absolute grid: the next wake is anchor + n*period, computed from
        // the scheduler's monotonic `now`.  Ticks missed during a slow frame
        // are skipped by Bench::next_tick_in, never queued/replayed.
        let sched_now = Instant::now();
        let delay = if let Some(d) = st.bench.next_tick_in(sched_now) {
            d
        } else if let Some(d) = st.bench.wakeup_in(sched_now) {
            d
        } else {
            return;
        };
        let weak = app.as_weak();
        Timer::single_shot(delay.max(Duration::from_millis(1)), move || {
            if let Some(app) = weak.upgrade() {
                drive(app);
            }
        });
    }
}

fn drive(app: BenchWindow) {
    let state = STATE.with(|s| s.borrow().clone());
    if let Some(state) = state {
        tick(&state, &app);
    }
}

#[cfg(feature = "wgpu")]
fn select_backend() -> Result<(), slint::PlatformError> {
    slint::BackendSelector::new()
        .require_wgpu_30(slint::wgpu_30::WGPUConfiguration::default())
        .select()
}

#[cfg(all(feature = "software", not(feature = "wgpu")))]
fn select_backend() -> Result<(), slint::PlatformError> {
    slint::BackendSelector::new().select()
}

pub fn run(adapter: &'static str) {
    let bench = Bench::new(adapter);
    let width = bench.args.width;
    let height = bench.args.height;
    if let Err(e) = select_backend() {
        eprintln!("slint backend selection failed: {e}");
        std::process::exit(1);
    }
    let app = BenchWindow::new().unwrap_or_else(|e| {
        eprintln!("slint window creation failed: {e}");
        std::process::exit(1);
    });
    let _ = app.window().set_size(slint::LogicalSize::new(width, height));
    let _ = app
        .window()
        .set_position(slint::LogicalPosition::new(60.0, 40.0));
    let mut bench = bench;
    #[cfg(feature = "wgpu")]
    {
        bench.ui.renderer_label = "Slint · WGPU 30".into();
    }
    #[cfg(all(feature = "software", not(feature = "wgpu")))]
    {
        bench.ui.renderer_label = "Slint · software CPU".into();
    }
    let script_text = bench
        .fixture
        .as_ref()
        .map(|f| f.paragraphs.join("\n"))
        .unwrap_or_default();
    app.set_script_text(SharedString::from(script_text.as_str()));
    app.set_input_text(SharedString::from(""));

    // R2: observe real renderer output (AfterRendering), separate from UI
    // model-update ticks.  This is still not an OS present timestamp.
    if let Err(e) = app.window().set_rendering_notifier(|state, _api| {
        if matches!(state, slint::RenderingState::AfterRendering) {
            RENDER_EVENTS.with(|q| q.borrow_mut().push(Instant::now()));
        }
    }) {
        eprintln!("slint rendering notifier unavailable: {e}");
    }

    let rect_model = Rc::new(VecModel::<BsRect>::default());
    let text_model = Rc::new(VecModel::<BsText>::default());
    let path_model = Rc::new(VecModel::<BsPath>::default());
    let image_model = Rc::new(VecModel::<BsImage>::default());
    app.set_rects(ModelRc::from(rect_model.clone()));
    app.set_texts(ModelRc::from(text_model.clone()));
    app.set_paths(ModelRc::from(path_model.clone()));
    app.set_images(ModelRc::from(image_model.clone()));

    let state = Rc::new(RefCell::new(State {
        bench,
        script_text,
        stage: None,
        mascot: None,
        script_img: None,
        rect_model,
        text_model,
        path_model,
        image_model,
        logged: false,
        started: false,
    }));
    STATE.with(|s| *s.borrow_mut() = Some(state.clone()));

    if app.show().is_err() {
        eprintln!("slint show failed");
        std::process::exit(1);
    }
    // Kick the first tick from inside the event loop (Rc<RefCell<State>> is not Send, so the
    // Send-required closure only carries the window weak handle and finds state in a TLS).
    let weak = app.as_weak();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(app) = weak.upgrade() {
            drive(app);
        }
    });
    let _ = app.run();
    if let Some(state) = STATE.with(|s| s.borrow_mut().take()) {
        if let Ok(mut st) = state.try_borrow_mut() {
            flush_render_events(&mut st);
            st.bench.finish("exit");
        }
    }
}
