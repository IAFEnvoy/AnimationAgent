//! iced 0.14.0 adapter (Elm-style `application` / `Program` API).
//!
//! * iced-wgpu feature: iced_wgpu renderer (wgpu 27.0).
//! * iced-software feature: iced_tiny_skia renderer (tiny-skia 0.11 CPU).
//!
//! The editor window is one iced `canvas` widget whose `Program::draw` translates the shared
//! draw list into iced geometry (`fill_rectangle`, `fill_text`, `draw_image`, `with_clip`).
//! The screenplay editor is iced's native `text_editor` widget (cosmic-text) and the chat input
//! is `text_input`.
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use aa_ui_bench::{HEIGHT, WIDTH};
use bench_common::scene::{self, build_blank, build_editor, build_script, Align, ImgId, Node, Scene, SceneStats};
use bench_common::{Bench, Phase};
use iced::widget::canvas::{Frame, Geometry, Path, Program as CanvasProgram, Stroke as CanvasStroke, Text};
use iced::widget::{canvas, column, container, image, row, stack, text_editor, text_input, Space};
use iced::{
    Color, Element, Font, Length, Point, Rectangle, Size, Subscription, Task, Theme,
};

const FONT_NAME: &str = "等线";

/// Start times of real `canvas::Program::draw` callbacks.  The canvas is the
/// root render path of this adapter, so this observes actual redraw work
/// rather than the periodic Tick timer.  Timestamps are side-effect-only so
/// observation cannot invalidate the view or request another redraw.
static RENDER_EVENTS: std::sync::Mutex<Vec<Instant>> = std::sync::Mutex::new(Vec::new());

#[derive(Clone, Debug)]
enum Msg {
    Tick,
    ScriptAction(text_editor::Action),
    InputChanged(String),
    InputSubmit,
}

struct Stage {
    frames: Vec<Vec<u8>>,
    handles: Vec<image::Handle>,
    for_upload: bool,
    for_play: bool,
    current: usize,
    last_upload: Option<usize>,
    upload_handle: Option<image::Handle>,
}

impl Stage {
    fn new(case: &str) -> Stage {
        let for_upload = case == "upload";
        let for_play = case == "play";
        let count = if for_upload || for_play { 4 } else { 1 };
        let frames: Vec<Vec<u8>> = (0..count).map(aa_ui_bench::frame).collect();
        let handles: Vec<image::Handle> = frames
            .iter()
            .map(|p| image::Handle::from_rgba(WIDTH as u32, HEIGHT as u32, p.clone()))
            .collect();
        let upload_handle = if for_upload {
            Some(image::Handle::from_rgba(
                WIDTH as u32,
                HEIGHT as u32,
                frames[0].clone(),
            ))
        } else {
            None
        };
        Stage {
            frames,
            handles,
            for_upload,
            for_play,
            current: 0,
            last_upload: if for_upload { Some(0) } else { None },
            upload_handle,
        }
    }

    fn before_frame(&mut self, frame_index: usize) {
        if self.for_upload {
            if self.last_upload != Some(frame_index) {
                if let Some(px) = self.frames.get(frame_index) {
                    // full 1920x1080 RGBA8 CPU -> image handle refresh (upload happens in renderer)
                    self.upload_handle = Some(image::Handle::from_rgba(
                        WIDTH as u32,
                        HEIGHT as u32,
                        px.clone(),
                    ));
                    self.current = frame_index;
                }
                self.last_upload = Some(frame_index);
            }
        } else if self.for_play {
            self.current = frame_index.min(self.handles.len() - 1);
        }
    }

    fn handle(&self) -> image::Handle {
        if self.for_upload {
            self.upload_handle.clone().unwrap()
        } else {
            self.handles[self.current].clone()
        }
    }
}

#[derive(Clone)]
struct SceneProgram {
    bench: Rc<RefCell<Bench>>,
    stage: Rc<RefCell<Stage>>,
    mascot: Option<image::Handle>,
    script_img: Option<image::Handle>,
    draw_ms: Rc<Cell<f64>>,
    draw_stats: Rc<Cell<SceneStats>>,
    width: f32,
    height: f32,
}

fn to_color(c: scene::Col) -> Color {
    Color::from_rgb8(c.0, c.1, c.2)
}

fn fill_rect(frame: &mut Frame, r: [f32; 4], radius: f32, color: Color) {
    let pt = Point::new(r[0], r[1]);
    let sz = Size::new(r[2], r[3]);
    if radius > 0.5 {
        frame.fill(
            &Path::rounded_rectangle(pt, sz, iced::border::Radius::from(radius)),
            color,
        );
    } else {
        frame.fill_rectangle(pt, sz, color);
    }
}

fn stroke_rect(frame: &mut Frame, r: [f32; 4], color: Color, width: f32) {
    frame.stroke_rectangle(
        Point::new(r[0], r[1]),
        Size::new(r[2], r[3]),
        CanvasStroke::default().with_color(color).with_width(width),
    );
}

impl<Message> CanvasProgram<Message> for SceneProgram {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &iced::Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<Geometry> {
        let t0 = Instant::now();
        RENDER_EVENTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(t0);
        let mut frame = Frame::new(renderer, bounds.size());
        let (w, h) = (self.width, self.height);
        let scene = {
            let b = self.bench.borrow();
            let t = b.last_trace.as_ref();
            match b.args.case.as_str() {
                "blank" => build_blank(w, h),
                c @ ("chat" | "script") => {
                    if let (Some(fx), Some(t)) = (b.fixture.as_ref(), t) {
                        build_script(fx, t, c, &b.ui, w, h)
                    } else {
                        Scene::new(w, h)
                    }
                }
                c => {
                    if let (Some(fx), Some(t)) = (b.fixture.as_ref(), t) {
                        build_editor(fx, t, c, &b.ui, w, h)
                    } else {
                        Scene::new(w, h)
                    }
                }
            }
        };
        let st = self.stage.borrow();
        self.draw_stats.set(scene.stats);
        for node in &scene.nodes {
            match node {
                Node::Rect { r, fill, radius, stroke } => {
                    let rect = Rectangle {
                        x: r[0],
                        y: r[1],
                        width: r[2],
                        height: r[3],
                    };
                    fill_rect(&mut frame, *r, *radius, to_color(*fill));
                    if let Some((sc, sw)) = stroke {
                        stroke_rect(&mut frame, *r, to_color(*sc), *sw);
                    }
                }
                Node::Text { r, text, size, color, bold, align, clip } => {
                    let mut t = Text::default();
                    t.content = text.clone();
                    let x = match align {
                        Align::Left => r[0],
                        Align::Center => r[0] + r[2] / 2.0,
                        Align::Right => r[0] + r[2],
                    };
                    t.position = Point::new(x, r[1] + (r[3] - *size * 1.2) / 2.0);
                    t.color = to_color(*color);
                    t.size = iced::Pixels(*size);
                    t.font = Font {
                        weight: if *bold {
                            iced::font::Weight::Bold
                        } else {
                            iced::font::Weight::Normal
                        },
                        ..Font::with_name(FONT_NAME)
                    };
                    t.align_x = match align {
                        Align::Left => iced::widget::text::Alignment::Left,
                        Align::Center => iced::widget::text::Alignment::Center,
                        Align::Right => iced::widget::text::Alignment::Right,
                    };
                    t.max_width = f32::INFINITY;
                    if let Some(c) = clip {
                        frame.with_clip(
                            Rectangle {
                                x: c[0],
                                y: c[1],
                                width: c[2],
                                height: c[3],
                            },
                            |f| f.fill_text(t.clone()),
                        );
                    } else {
                        frame.fill_text(t);
                    }
                }
                Node::Line { x1, y1, x2, y2, color, width } => {
                    let half = (*width).max(1.0) / 2.0;
                    fill_rect(
                        &mut frame,
                        [
                            x1.min(*x2) - half,
                            y1.min(*y2) - half,
                            (x2 - x1).abs() + half * 2.0,
                            (y2 - y1).abs() + half * 2.0,
                        ],
                        0.0,
                        to_color(*color),
                    );
                }
                Node::Image { r, id } => {
                    let rect = Rectangle {
                        x: r[0],
                        y: r[1],
                        width: r[2],
                        height: r[3],
                    };
                    let handle = match id {
                        ImgId::Mascot => self.mascot.clone(),
                        ImgId::Script => self.script_img.clone(),
                        ImgId::Stage => Some(st.handle()),
                    };
                    if let Some(h) = handle {
                        frame.draw_image(rect, &h);
                    }
                }
                Node::Peaks { x0, x1, base_y, max_h, peaks, color } => {
                    let n = 64.0_f32;
                    let bw = (((x1 - x0) / n) - 1.0).max(1.0);
                    let col = to_color(*color);
                    for (j, pk) in peaks.iter().enumerate() {
                        if *pk == 0 {
                            continue;
                        }
                        let x = x0 + (x1 - x0) * j as f32 / n;
                        let h = max_h * (*pk as f32) / 255.0;
                        fill_rect(&mut frame, [x, base_y - h, bw, h], 0.0, col);
                    }
                }
            }
        }
        self.draw_ms
            .set(self.draw_ms.get() + t0.elapsed().as_secs_f64() * 1000.0);
        vec![frame.into_geometry()]
    }
}

struct BenchState {
    bench: Rc<RefCell<Bench>>,
    stage: Rc<RefCell<Stage>>,
    mascot: Option<image::Handle>,
    script_img: Option<image::Handle>,
    script_content: text_editor::Content,
    input_text: String,
    pending_ui_ms: Option<f64>,
    draw_ms: Rc<Cell<f64>>,
    draw_stats: Rc<Cell<SceneStats>>,
    program: SceneProgram,
    case: String,
    script_mode: bool,
    show_input: bool,
    width: f32,
    height: f32,
    logged: bool,
    script_scroll_applied: f32,
    script_scroll_rem: f32,
    applied_scroll_key: u32,
    window_resized: bool,
}

impl BenchState {
    fn new() -> (BenchState, Task<Msg>) {
        let bench = Bench::new("iced-wgpu");
        BenchState::with_bench(bench)
    }

    fn with_bench(mut bench: Bench) -> (BenchState, Task<Msg>) {
        #[cfg(feature = "wgpu")]
        {
            bench.ui.renderer_label = "iced · WGPU 27".into();
        }
        #[cfg(all(feature = "software", not(feature = "wgpu")))]
        {
            bench.ui.renderer_label = "iced · tiny-skia CPU".into();
        }
        let width = bench.args.width;
        let height = bench.args.height;
        let case = bench.args.case.clone();
        let script_mode = case == "chat" || case == "script";
        let show_input = script_mode || bench.args.manual || bench.args.os_probe;
        let script_text = bench
            .fixture
            .as_ref()
            .map(|f| f.paragraphs.join("\n"))
            .unwrap_or_default();
        let script_content = text_editor::Content::with_text(&script_text);
        let bench_rc = Rc::new(RefCell::new(bench));
        let stage = Rc::new(RefCell::new(if case == "blank" {
            Stage {
                frames: vec![],
                handles: vec![],
                for_upload: false,
                for_play: false,
                current: 0,
                last_upload: None,
                upload_handle: None,
            }
        } else {
            Stage::new(&case)
        }));
        let mascot = if case == "blank" {
            None
        } else {
            bench_common::pngutil::decode_png(aa_ui_bench::MASCOT)
                .ok()
                .map(|(w, h, p)| image::Handle::from_rgba(w, h, p))
        };
        let script_img = if case == "blank" {
            None
        } else {
            bench_common::pngutil::decode_png(aa_ui_bench::SCRIPT)
                .ok()
                .map(|(w, h, p)| image::Handle::from_rgba(w, h, p))
        };
        let draw_ms = Rc::new(Cell::new(0.0));
        let draw_stats = Rc::new(Cell::new(SceneStats::default()));
        let program = SceneProgram {
            bench: bench_rc.clone(),
            stage: stage.clone(),
            mascot: mascot.clone(),
            script_img: script_img.clone(),
            draw_ms: draw_ms.clone(),
            draw_stats: draw_stats.clone(),
            width,
            height,
        };
        let state = BenchState {
            bench: bench_rc,
            stage,
            mascot,
            script_img,
            script_content,
            input_text: String::new(),
            pending_ui_ms: None,
            draw_ms,
            draw_stats,
            program,
            case,
            script_mode,
            show_input,
            width,
            height,
            logged: false,
            script_scroll_applied: 0.0,
            script_scroll_rem: 0.0,
            applied_scroll_key: 0,
            window_resized: false,
        };
        (state, Task::perform(async {}, |_| Msg::Tick))
    }

    fn update(&mut self, message: Msg) -> Task<Msg> {
        match message {
            Msg::Tick => {
                let now = Instant::now();
                // Drain real canvas draw timestamps captured by the passive
                // tap inside SceneProgram::draw.  They keep their original
                // timestamps, not the (later) Tick time that drains them.
                {
                    let mut events = RENDER_EVENTS.lock().unwrap_or_else(|e| e.into_inner());
                    let mut b = self.bench.borrow_mut();
                    for at in events.drain(..) {
                        b.record_render(at, "iced_canvas_draw");
                    }
                }
                // If a redraw notification was not delivered, never lose the
                // previous tick's completion row; finalize it at this boundary.
                self.bench.borrow_mut().record_scene(self.draw_stats.get());
                if let Some(pending) = self.pending_ui_ms.take() {
                    let ui_ms = pending + self.draw_ms.replace(0.0);
                    let mut b = self.bench.borrow_mut();
                    b.end_full(now, Some(ui_ms), None, None);
                }
                let t0 = Instant::now();
                let (info, manual, should_exit_now) = {
                    let mut b = self.bench.borrow_mut();
                    let info = b.begin(now);
                    (info, b.args.manual, b.should_exit(now))
                };
                if info.phase == Phase::Finished || should_exit_now {
                    // Record the final boundary row (phase=finished for the
                    // normal protocol; startup exits during Warmup instead).
                    let ui_ms = t0.elapsed().as_secs_f64() * 1000.0;
                    let mut b = self.bench.borrow_mut();
                    b.end_full(Instant::now(), Some(ui_ms), None, None);
                    b.finish(if info.phase == Phase::Finished { "elapsed" } else { "startup_hold" });
                    drop(b);
                    std::process::exit(0);
                }
                if !self.logged {
                    self.logged = true;
                    let mut b = self.bench.borrow_mut();
                    b.note("frame_logical_w", format!("{:.2}", self.width));
                    b.note("frame_logical_h", format!("{:.2}", self.height));
                    b.note("font", FONT_NAME);
                    #[cfg(feature = "wgpu")]
                    b.note("renderer", "iced_wgpu (wgpu 27.0)");
                    #[cfg(all(feature = "software", not(feature = "wgpu")))]
                    b.note("renderer", "iced_tiny_skia (tiny-skia 0.11 CPU software renderer)");
                }
                {
                    let mut st = self.stage.borrow_mut();
                    if !st.handles.is_empty() {
                        st.before_frame(info.trace.frame);
                    }
                }
                if self.script_mode && self.case == "script" {
                    let target = info.trace.scroll.clamp(0.0, 1.0)
                        * (self.script_content.line_count().saturating_sub(1)) as f32;
                    let delta = target - self.script_scroll_applied;
                    self.script_scroll_rem += delta;
                    let lines = self.script_scroll_rem.trunc() as i32;
                    if lines != 0 {
                        self.script_content
                            .perform(text_editor::Action::Scroll { lines });
                        self.script_scroll_rem -= lines as f32;
                        self.script_scroll_applied += lines as f32;
                    }
                }
                let _ = manual;
                self.pending_ui_ms = Some(t0.elapsed().as_secs_f64() * 1000.0);
                // R2 absolute-deadline scheduling: a single task waits until
                // Bench's next anchor+n*period deadline.  If this Tick (or the
                // intervening view/draw) overran deadlines, next_tick_in has
                // already skipped them; there is no timer catch-up burst.
                if manual {
                    return Task::none();
                }
                let sched_now = Instant::now();
                let delay = {
                    let mut b = self.bench.borrow_mut();
                    b.next_tick_in(sched_now).or_else(|| b.wakeup_in(sched_now))
                };
                if let Some(delay) = delay {
                    Task::perform(
                        async move {
                            tokio::time::sleep(delay).await;
                        },
                        |_| Msg::Tick,
                    )
                } else {
                    Task::none()
                }
            }
            Msg::ScriptAction(action) => {
                self.script_content.perform(action);
                Task::none()
            }
            Msg::InputChanged(s) => {
                self.input_text = s;
                self.bench.borrow_mut().ui.input_text = self.input_text.clone();
                Task::none()
            }
            Msg::InputSubmit => {
                let t = self.input_text.trim().to_string();
                if !t.is_empty() {
                    let mut b = self.bench.borrow_mut();
                    b.ui.status = format!("已发送给 Agent：{}", bench_common::fit_text(&t, 120.0, 13.0));
                }
                self.input_text.clear();
                self.bench.borrow_mut().ui.input_text.clear();
                Task::none()
            }
        }
    }

    fn view(&self) -> Element<'_, Msg> {
        let canvas_widget = canvas(self.program.clone())
            .width(Length::Fill)
            .height(Length::Fill);
        let mut layers: Vec<Element<'_, Msg>> = vec![canvas_widget.into()];
        let ui = self.bench.borrow().ui.clone();
        if self.script_mode {
            let er = bench_common::scene::script_editor_geometry(self.width, self.height, ui.script_ratio);
            let padding = 5.0;
            let ed = text_editor(&self.script_content)
                .size(13.0)
                .padding(padding)
                .on_action(Msg::ScriptAction);
            layers.push(positioned(
                er[0] + 6.0,
                er[1] + 5.0,
                (er[2] - 12.0).max(40.0),
                (er[3] - 10.0).max(30.0),
                container(ed)
                    .style(|theme: &Theme| container::Style {
                        background: Some(iced::Background::Color(Color::from_rgb8(29, 32, 38))),
                        border: iced::Border {
                            color: Color::from_rgb8(23, 25, 29),
                            width: 1.0,
                            radius: 4.0.into(),
                        },
                        ..container::Style::default()
                    })
                    .padding(0),
            ));
        }
        if self.show_input {
            let ir = if self.script_mode {
                bench_common::scene::script_input_geometry(self.width, self.height, ui.script_ratio)
            } else {
                bench_common::scene::editor_chat_input_geometry(self.width, self.height, ui.dock)
            };
            let inp = text_input("向 Agent 描述修改…", &self.input_text)
                .size(13.0)
                .padding(6.0)
                .on_input(Msg::InputChanged)
                .on_submit(Msg::InputSubmit);
            layers.push(positioned(
                ir[0] + 4.0,
                ir[1] + 4.0,
                (ir[2] - 8.0).max(20.0),
                (ir[3] - 8.0).max(14.0),
                container(inp).padding(0),
            ));
        }
        if layers.len() == 1 {
            layers.pop().unwrap()
        } else {
            stack(layers).width(Length::Fill).height(Length::Fill).into()
        }
    }

    fn subscription(&self) -> Subscription<Msg> {
        // R2: periodic timer ticks are explicit one-shot Tasks from update()
        // (see next_tick_in).  Actual redraw observations live in the passive
        // tap inside SceneProgram::draw, not in a message subscription.
        Subscription::none()
    }

    fn theme(&self) -> Theme {
        Theme::Dark
    }
}

fn positioned<'a>(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    child: impl Into<Element<'a, Msg>>,
) -> Element<'a, Msg> {
    let inner: Element<'a, Msg> = child.into();
    column![
        Space::new().height(Length::Fixed(y.max(0.0))),
        row![
            Space::new().width(Length::Fixed(x.max(0.0))),
            container(inner).width(Length::Fixed(w)).height(Length::Fixed(h)),
        ],
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

pub fn run(adapter: &'static str) {
    let (mut state, _) = BenchState::with_bench(Bench::new(adapter));
    state.case = state.bench.borrow().args.case.clone();
    state.script_mode = state.case == "chat" || state.case == "script";
    state.show_input = state.script_mode || state.bench.borrow().args.manual;
    state.width = state.bench.borrow().args.width;
    state.height = state.bench.borrow().args.height;
    state.program.width = state.width;
    state.program.height = state.height;

    let width = state.width;
    let height = state.height;
    let state_slot = RefCell::new(Some(state));
    let result = iced::application(
        move || {
            (
                state_slot.borrow_mut().take().expect("iced boot runs once"),
                Task::perform(async {}, |_| Msg::Tick),
            )
        },
        BenchState::update,
        BenchState::view,
    )
    .title(move |_: &BenchState| format!("AnimationAgent UI Bench · {adapter}"))
    .theme(BenchState::theme)
    .subscription(BenchState::subscription)
    .window(iced::window::Settings {
        size: iced::Size::new(width, height),
        position: iced::window::Position::Specific(Point::new(60.0, 40.0)),
        ..Default::default()
    })
    .run();
    if let Err(e) = result {
        eprintln!("iced error: {e}");
        std::process::exit(1);
    }
}
