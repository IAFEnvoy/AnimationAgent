//! GPUI 0.3.0 adapter, official crate + gpui_platform Windows backend (d3d11 default).
//!
//! Phase-1 adapter: the editor window is a GPUI `canvas` element painting the shared draw list
//! with `Window::paint_quad` / `paint_image` / shaped lines.  GPUI core 0.3.0 ships no text input
//! or editor widget (the official input example hand-implements `EntityInputHandler` for a single
//! shaped line), so this adapter does NOT implement native screenplay editing; the screenplay
//! window is painted read-only by the shared scene.  See REPORT.md.
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use aa_ui_bench::{HEIGHT, WIDTH};
use bench_common::scene::{
    self, build_blank, build_editor, build_script, Align, ImgId, Node, Scene,
};
use bench_common::{Bench, Phase};
use gpui::prelude::*;
use gpui_platform::application;
use gpui::{
    canvas, div, fill, hsla, point, px, size, App, AppContext as _, Bounds, Context, Corners,
    Font, FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render, RenderImage,
    ScrollDelta, ScrollWheelEvent, SharedString, Styled, TextRun, Window, WindowBounds,
    WindowOptions,
};

const FONT_PATH: &str = "C:/Windows/Fonts/Deng.ttf";

fn rgba_to_render_image(px: &[u8], w: u32, h: u32) -> std::sync::Arc<RenderImage> {
    // GPUI RenderImage expects BGRA bytes.
    let mut bgra = Vec::with_capacity(px.len());
    for c in px.chunks_exact(4) {
        bgra.extend_from_slice(&[c[2], c[1], c[0], c[3]]);
    }
    let img = image::RgbaImage::from_raw(w, h, bgra).expect("frame size");
    std::sync::Arc::new(RenderImage::new(vec![image::Frame::new(img)]))
}

struct Stage {
    frames: Vec<Vec<u8>>,
    images: Vec<std::sync::Arc<RenderImage>>,
    for_upload: bool,
    for_play: bool,
    current: usize,
    last_upload: Option<usize>,
    upload: Option<std::sync::Arc<RenderImage>>,
}

impl Stage {
    fn new(case: &str) -> Stage {
        let for_upload = case == "upload";
        let for_play = case == "play";
        let count = if for_upload || for_play { 4 } else { 1 };
        let frames: Vec<Vec<u8>> = (0..count).map(aa_ui_bench::frame).collect();
        let images: Vec<_> = frames
            .iter()
            .map(|p| rgba_to_render_image(p, WIDTH as u32, HEIGHT as u32))
            .collect();
        let upload = if for_upload {
            Some(rgba_to_render_image(&frames[0], WIDTH as u32, HEIGHT as u32))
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
            upload,
        }
    }

    fn before_frame(&mut self, frame_index: usize) {
        if self.for_upload {
            if self.last_upload != Some(frame_index) {
                if let Some(px) = self.frames.get(frame_index) {
                    self.upload = Some(rgba_to_render_image(px, WIDTH as u32, HEIGHT as u32));
                    self.current = frame_index;
                }
                self.last_upload = Some(frame_index);
            }
        } else if self.for_play {
            self.current = frame_index.min(self.images.len() - 1);
        }
    }

    fn image(&self) -> std::sync::Arc<RenderImage> {
        if self.for_upload {
            self.upload.clone().unwrap()
        } else {
            self.images[self.current].clone()
        }
    }
}

struct GpuiBench {
    bench: Rc<RefCell<Bench>>,
    stage: Rc<RefCell<Stage>>,
    scene: Rc<RefCell<Scene>>,
    pending_ui_ms: Rc<Cell<f64>>,
    mascot: Option<std::sync::Arc<RenderImage>>,
    script_img: Option<std::sync::Arc<RenderImage>>,
    font_family: SharedString,
    width: f32,
    height: f32,
    ticker_started: bool,
    logged: bool,
}

fn to_hsla(c: scene::Col) -> Hsla {
    gpui::rgb(((c.0 as u32) << 16) | ((c.1 as u32) << 8) | c.2 as u32).into()
}

impl GpuiBench {
    fn next_delay(&self) -> Duration {
        let b = self.bench.borrow();
        if b.args.manual {
            return Duration::from_secs(1);
        }
        let ms = match b.args.case.as_str() {
            "hover" | "resize" | "tree" | "scrub" | "script" => 16.667,
            "play" | "upload" => 40.0,
            "chat" => 50.0,
            _ => b
                .wakeup_in(Instant::now())
                .map(|d| d.as_secs_f64() * 1000.0)
                .unwrap_or(1000.0),
        };
        Duration::from_secs_f64((ms.max(0.5)) / 1000.0)
    }
}

impl Render for GpuiBench {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.ticker_started {
            self.ticker_started = true;
            cx.spawn(async move |this, cx| {
                loop {
                    let delay = match this.update(cx, |this, _cx| this.next_delay()) {
                        Ok(d) => d,
                        Err(_) => break,
                    };
                    cx.background_executor().timer(delay).await;
                    if this
                        .update(cx, |_this, cx| {
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }

        let t0 = Instant::now();
        let info = {
            let mut b = self.bench.borrow_mut();
            b.begin(t0)
        };
        let case = self.bench.borrow().args.case.clone();
        {
            let mut st = self.stage.borrow_mut();
            if !st.images.is_empty() {
                st.before_frame(info.trace.frame);
            }
        }
        if !self.logged {
            self.logged = true;
            let mut b = self.bench.borrow_mut();
            b.note("frame_logical_w", format!("{:.2}", self.width));
            b.note("frame_logical_h", format!("{:.2}", self.height));
            b.note("font", FONT_PATH);
            b.note("renderer", "GPUI 0.3.0 · gpui_platform_windows default backend (d3d11 feature)");
            b.note("gpu", "Direct3D 11 (GPUI Windows native renderer, not wgpu)");
        }
        let scene = {
            let b = self.bench.borrow();
            match case.as_str() {
                "blank" => build_blank(self.width, self.height),
                "chat" | "script" => {
                    if let Some(fx) = b.fixture.as_ref() {
                        build_script(fx, &info.trace, &case, &b.ui, self.width, self.height)
                    } else {
                        Scene::new(self.width, self.height)
                    }
                }
                _ => {
                    if let Some(fx) = b.fixture.as_ref() {
                        build_editor(fx, &info.trace, &case, &b.ui, self.width, self.height)
                    } else {
                        Scene::new(self.width, self.height)
                    }
                }
            }
        };
        *self.scene.borrow_mut() = scene;
        self.pending_ui_ms
            .set(t0.elapsed().as_secs_f64() * 1000.0);

        let bench = self.bench.clone();
        let stage = self.stage.clone();
        let scene_rc = self.scene.clone();
        let pending = self.pending_ui_ms.clone();
        let mascot = self.mascot.clone();
        let script_img = self.script_img.clone();
        let font_family = self.font_family.clone();

        let canvas_el = canvas(
            move |_bounds, _window, _cx| {},
            move |_bounds, _state, window, cx| {
                let t_draw = Instant::now();
                let scene = scene_rc.borrow();
                let st = stage.borrow();
                for node in &scene.nodes {
                    match node {
                        Node::Rect { r, fill: c, radius, stroke } => {
                            let bounds = Bounds::new(
                                point(px(r[0]), px(r[1])),
                                size(px(r[2]), px(r[3])),
                            );
                            let bg = to_hsla(*c);
                            if *radius > 0.5 {
                                window.paint_quad(gpui::quad(
                                    bounds,
                                    px(*radius),
                                    bg,
                                    px(0.0),
                                    gpui::transparent_black(),
                                    gpui::BorderStyle::Solid,
                                ));
                            } else {
                                window.paint_quad(fill(bounds, bg));
                            }
                            if let Some((sc, sw)) = stroke {
                                let col = to_hsla(*sc);
                                let w = *sw;
                                let rr = *r;
                                let mut bq = |x: f32, y: f32, ww: f32, hh: f32| {
                                    window.paint_quad(fill(
                                        Bounds::new(point(px(x), px(y)), size(px(ww), px(hh))),
                                        col,
                                    ));
                                };
                                bq(rr[0], rr[1], rr[2], w);
                                bq(rr[0], rr[1] + rr[3] - w, rr[2], w);
                                bq(rr[0], rr[1], w, rr[3]);
                                bq(rr[0] + rr[2] - w, rr[1], w, rr[3]);
                            }
                        }
                        Node::Text { r, text, size, color, bold, align, clip } => {
                            let col = to_hsla(*color);
                            let run = TextRun {
                                len: text.len(),
                                font: Font {
                                    family: font_family.clone(),
                                    weight: if *bold {
                                        FontWeight::BOLD
                                    } else {
                                        FontWeight::NORMAL
                                    },
                                    ..Default::default()
                                },
                                color: col,
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            };
                            let shaped = window.text_system().shape_line(
                                SharedString::from(text.as_str()),
                                px(*size),
                                &[run],
                                None,
                            );
                            let lw: f32 = shaped.width().into();
                            let x = match align {
                                Align::Left => r[0],
                                Align::Center => r[0] + (r[2] - lw) / 2.0,
                                Align::Right => r[0] + r[2] - lw,
                            };
                            let y = r[1] + (r[3] - *size * 1.35) / 2.0;
                            let origin = point(px(x), px(y));
                            let draw_it = |window: &mut Window, cx: &mut App| {
                                let _ = shaped.paint(
                                    origin,
                                    px(*size * 1.35),
                                    gpui::TextAlign::Left,
                                    None,
                                    window,
                                    cx,
                                );
                            };
                            if let Some(c) = clip {
                                let mask = gpui::ContentMask {
                                    bounds: Bounds::new(
                                        point(px(c[0]), px(c[1])),
                                        gpui::size(px(c[2]), px(c[3])),
                                    ),
                                };
                                window.with_content_mask(Some(mask), |window| draw_it(window, cx));
                            } else {
                                draw_it(window, cx);
                            }
                        }
                        Node::Line { x1, y1, x2, y2, color, width } => {
                            let half = (*width).max(1.0) / 2.0;
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(
                                        px(x1.min(*x2) - half),
                                        px(y1.min(*y2) - half),
                                    ),
                                    size(
                                        px((x2 - x1).abs() + half * 2.0),
                                        px((y2 - y1).abs() + half * 2.0),
                                    ),
                                ),
                                to_hsla(*color),
                            ));
                        }
                        Node::Image { r, id } => {
                            let data = match id {
                                ImgId::Mascot => mascot.clone(),
                                ImgId::Script => script_img.clone(),
                                ImgId::Stage => {
                                    if st.images.is_empty() {
                                        None
                                    } else {
                                        Some(st.image())
                                    }
                                }
                            };
                            if let Some(data) = data {
                                let bounds = Bounds::new(
                                    point(px(r[0]), px(r[1])),
                                    size(px(r[2]), px(r[3])),
                                );
                                let image_bounds = bounds;
                                let _ = window.paint_image(
                                    bounds,
                                    image_bounds,
                                    Corners::<Pixels>::default(),
                                    data,
                                    0,
                                    false,
                                );
                            }
                        }
                        Node::Peaks { x0, x1, base_y, max_h, peaks, color } => {
                            let n = 64.0_f32;
                            let bw = (((x1 - x0) / n) - 1.0).max(1.0);
                            let col = to_hsla(*color);
                            for (j, pk) in peaks.iter().enumerate() {
                                if *pk == 0 {
                                    continue;
                                }
                                let x = x0 + (x1 - x0) * j as f32 / n;
                                let h = max_h * (*pk as f32) / 255.0;
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(px(x), px(base_y - h)),
                                        size(px(bw), px(h)),
                                    ),
                                    col,
                                ));
                            }
                        }
                    }
                }
                drop(st);
                drop(scene);
                let ui_ms =
                    pending.replace(0.0) + t_draw.elapsed().as_secs_f64() * 1000.0;
                let now = Instant::now();
                let mut b = bench.borrow_mut();
                b.end_full(now, Some(ui_ms), None, None);
                if b.should_exit(now) {
                    b.finish("elapsed");
                    drop(b);
                    cx.quit();
                }
            },
        );

        let w = self.width;
        let h = self.height;
        div()
            .size_full()
            .child(canvas_el.size_full())
            .on_mouse_move(cx.listener(
                |this, ev: &MouseMoveEvent, _window, cx| {
                    let manual = this.bench.borrow().args.manual;
                    if manual {
                        let x: f32 = ev.position.x.into();
                        let y: f32 = ev.position.y.into();
                        let mut b = this.bench.borrow_mut();
                        b.ui.pointer = Some([x, y]);
                        if b.ui.drag.is_some() {
                            b.ui.pointer_move(x, y, this.width, this.height);
                        }
                        drop(b);
                        cx.notify();
                    }
                },
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _window, cx| {
                    let manual = this.bench.borrow().args.manual;
                    if manual {
                        let x: f32 = ev.position.x.into();
                        let y: f32 = ev.position.y.into();
                        let scene = this.scene.borrow();
                        let over_native = |x: f32, y: f32| {
                            let inside = |r: &[f32; 4]| {
                                x >= r[0] && y >= r[1] && x <= r[0] + r[2] && y <= r[1] + r[3]
                            };
                            scene.editor_rect.as_ref().is_some_and(inside)
                                || scene.chat_input_rect.as_ref().is_some_and(inside)
                        };
                        if !over_native(x, y) {
                            this.bench.borrow_mut().ui.pointer_down(x, y, &scene);
                        }
                        drop(scene);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _window, _cx| {
                    if this.bench.borrow().args.manual {
                        this.bench.borrow_mut().ui.pointer_up();
                    }
                }),
            )
            .on_scroll_wheel(cx.listener(
                |this, ev: &ScrollWheelEvent, _window, _cx| {
                    if !this.bench.borrow().args.manual {
                        return;
                    }
                    let dy: f32 = match ev.delta {
                        ScrollDelta::Pixels(p) => {
                            let y: f32 = p.y.into();
                            y
                        }
                        ScrollDelta::Lines(p) => p.y * 32.0,
                    };
                    let x: f32 = ev.position.x.into();
                    let y: f32 = ev.position.y.into();
                    let scene = this.scene.borrow();
                    this.bench.borrow_mut().ui.scroll(x, y, dy, &scene);
                },
            ))
            .into_any_element()
    }
}

fn main() {
    let mut bench = Bench::new("gpui");
    bench.ui.renderer_label = "GPUI · Direct3D 11".into();
    let width = bench.args.width;
    let height = bench.args.height;
    let case = bench.args.case.clone();
    let bench = Rc::new(RefCell::new(bench));

    application().run(move |cx: &mut App| {
        let font_bytes = std::fs::read(FONT_PATH).unwrap_or_default();
        if !font_bytes.is_empty() {
            let _ = cx
                .text_system()
                .add_fonts(vec![Cow::Owned(font_bytes)]);
        }
        let names = cx.text_system().all_font_names();
        let family = names
            .iter()
            .find(|n| n.contains("Deng") || n.contains("等线"))
            .cloned()
            .unwrap_or_else(|| "DengXian".to_string());

        let stage = Rc::new(RefCell::new(if case == "blank" {
            Stage {
                frames: vec![],
                images: vec![],
                for_upload: false,
                for_play: false,
                current: 0,
                last_upload: None,
                upload: None,
            }
        } else {
            Stage::new(&case)
        }));
        let mascot = if case == "blank" {
            None
        } else {
            bench_common::pngutil::decode_png(aa_ui_bench::MASCOT)
                .ok()
                .map(|(w, h, p)| rgba_to_render_image(&p, w, h))
        };
        let script_img = if case == "blank" {
            None
        } else {
            bench_common::pngutil::decode_png(aa_ui_bench::SCRIPT)
                .ok()
                .map(|(w, h, p)| rgba_to_render_image(&p, w, h))
        };
        let scene = Rc::new(RefCell::new(Scene::new(width, height)));

        let bounds = Bounds::new(point(px(60.0), px(40.0)), size(px(width), px(height)));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(SharedString::from("AnimationAgent UI Bench · gpui")),
                ..Default::default()
            }),
            ..Default::default()
        };
        let bench_for_window = bench.clone();
        let family_ss = SharedString::from(family);
        cx.open_window(options, move |_window, cx| {
            let bench = bench_for_window.clone();
            let stage = stage.clone();
            let scene = scene.clone();
            let mascot = mascot.clone();
            let script_img = script_img.clone();
            let family_ss = family_ss.clone();
            cx.new(move |_cx| GpuiBench {
                bench,
                stage,
                scene,
                pending_ui_ms: Rc::new(Cell::new(0.0)),
                mascot,
                script_img,
                font_family: family_ss,
                width,
                height,
                ticker_started: false,
                logged: false,
            })
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
