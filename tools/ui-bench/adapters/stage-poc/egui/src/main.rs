//! UI Quick R2 optional PoC: real aa_core::stage target sampled by egui WGPU30.
//!
//! The eframe-created Device/Queue is passed to Stage::new.  The SAME target
//! texture is registered as a native egui texture every frame; this PoC never
//! calls any pixels/readback API, never uploads pixels and never creates a
//! second device or a replacement target texture.
use std::time::{Duration, Instant};
use aa_stage_poc_common::{load_stage_project, percentile, report_dir, update_time, UPDATE_COUNT, UPDATE_STEP_MS, TIMES_MS};
use aa_core::stage::{Layout, Request, Stage};
use eframe::egui::{self, Color32, Pos2, Rect, Vec2};
use eframe::egui_wgpu::wgpu;

struct StagePocApp {
    project: serde_json::Value,
    scene: serde_json::Value,
    root: std::path::PathBuf,
    stage: Stage,
    texture_id: egui::TextureId,
    first_texture: wgpu::Texture,
    px: [u32; 2],
    step: usize,
    next_deadline: Instant,
    exit_at: Option<Instant>,
    draw_ms: Vec<f64>,
    wall_ms: Vec<f64>,
    ready_count: usize,
    error_samples: Vec<String>,
    same_texture_all: bool,
    reported: bool,
    started: Instant,
    adapter_info: String,
    backend_info: String,
    _view_kept_alive: wgpu::TextureView,
}

impl StagePocApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let loaded = load_stage_project().expect("load examples/stage.aaproj via aa_core::services");
        let rs = cc.wgpu_render_state.as_ref().expect("eframe WGPU RenderState (same device as app)");
        let layout = Layout::for_project(&loaded.project);
        let info = rs.adapter.get_info();
        let stage = Stage::new(&rs.device, &rs.queue, info.name.clone(), layout);
        let view = stage.texture().create_view(&wgpu::TextureViewDescriptor::default());
        let texture_id = rs.renderer.write().register_native_texture(
            &rs.device, &view, wgpu::FilterMode::Linear,
        );
        let first_texture = stage.texture().clone();
        Self {
            project: loaded.project, scene: loaded.scene, root: loaded.root, stage,
            texture_id, first_texture, px: layout.pixels, step: 0, next_deadline: Instant::now(),
            exit_at: None, draw_ms: Vec::new(), wall_ms: Vec::new(), ready_count: 0,
            error_samples: Vec::new(), same_texture_all: true, reported: false, started: Instant::now(),
            adapter_info: format!("{} / {:?} / {:?}", info.name, info.backend, info.device_type),
            backend_info: format!("wgpu via egui-wgpu 0.38.1; family={:?}; driver={} {}; surface={:?}", rs.adapter.get_info().backend, info.driver, info.driver_info, rs.target_format),
            _view_kept_alive: view,
        }
    }

    fn report(&mut self, reason: &str) {
        if self.reported { return; }
        self.reported = true;
        let report = serde_json::json!({
            "poc": "aa-core-stage-texture-egui-wgpu",
            "status": if self.step == UPDATE_COUNT { "completed" } else { "incomplete" },
            "reason": reason,
            "backend": "egui 0.38.1 + egui-wgpu 0.38.1 / wgpu 30",
            "ui_backend": "eframe Renderer::Wgpu",
            "wgpu_adapter_backend": self.adapter_info,
            "wgpu_backend_detail": self.backend_info,
            "fixture": "examples/stage.aaproj (loaded through public aa_core::services::project, same package as app)",
            "root": self.root.display().to_string(),
            "layout_pixels": self.px,
            "texture_format": format!("{:?}", self.first_texture.format()),
            "texture_usage": format!("{:?}", self.first_texture.usage()),
            "time_sequence_ms": TIMES_MS,
            "update_step_ms": UPDATE_STEP_MS,
            "updates_requested": UPDATE_COUNT,
            "updates_with_draw_time": self.draw_ms.len(),
            "updates_ready": self.ready_count,
            "same_texture_after_all_updates": self.same_texture_all,
            "texture_recreated": !self.same_texture_all,
            "cpu_readback_or_reupload": false,
            "pixels_api_called": false,
            "second_device_created": false,
            "same_device_proof": "Stage::new(&render_state.device, &render_state.queue, ...); registry in egui-wgpu Renderer uses that same RenderState device",
            "api_path": "eframe CreationContext.wgpu_render_state -> Stage::new -> Renderer::register_native_texture(stage.texture().create_view(), Linear) -> Painter::image(native TextureId)",
            "draw_cpu_ms_p50": percentile(self.draw_ms.clone(), 0.50),
            "draw_cpu_ms_p95": percentile(self.draw_ms.clone(), 0.95),
            "draw_cpu_ms_max": self.draw_ms.iter().cloned().fold(0.0, f64::max),
            "update_wall_ms_p50": percentile(self.wall_ms.clone(), 0.50),
            "update_wall_ms_p95": percentile(self.wall_ms.clone(), 0.95),
            "update_wall_ms_max": self.wall_ms.iter().cloned().fold(0.0, f64::max),
            "first_draw_wall_ms": self.wall_ms.first().cloned().unwrap_or(0.0),
            "run_wall_ms": self.started.elapsed().as_secs_f64() * 1000.0,
            "error_samples": self.error_samples,
            "note": "draw_cpu_ms is Stage::Outcome::draw_time (CPU command encoding/draw call time, not GPU completion or present). The PoC is a correctness/interop test, not the six-group performance protocol. No GPU->CPU readback was performed by the PoC code; Stage::render was used directly, no pixels() call."
        });
        let dir = report_dir();
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("egui-wgpu-stage-poc.json");
        let _ = std::fs::write(&path, serde_json::to_string_pretty(&report).unwrap());
        println!("AA_R2_STAGE_POC_EGUI_DONE updates={} report={}", self.draw_ms.len(), path.display());
    }
}

impl eframe::App for StagePocApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let now = Instant::now();
        let ctx = ui.ctx().clone();
        if self.step < UPDATE_COUNT && now >= self.next_deadline {
            let time = update_time(self.step);
            let wall_start = Instant::now();
            match self.stage.render(Request {
                root: &self.root, project: &self.project, scene: &self.scene,
                time, setup: false, playing: false,
            }) {
                Ok(outcome) => {
                    if let Some(d) = outcome.draw_time {
                        self.draw_ms.push(d.as_secs_f64() * 1000.0);
                    } else {
                        self.error_samples.push(format!("step {} time {} returned draw_time=None", self.step, time));
                    }
                    if outcome.ready { self.ready_count += 1; }
                    if !outcome.error.is_empty() && self.error_samples.len() < 8 {
                        self.error_samples.push(outcome.error);
                    }
                }
                Err(e) => {
                    if self.error_samples.len() < 8 { self.error_samples.push(format!("{e:#}")); }
                }
            }
            self.wall_ms.push(wall_start.elapsed().as_secs_f64() * 1000.0);
            self.same_texture_all &= self.stage.texture() == &self.first_texture;
            self.step += 1;
            self.next_deadline += Duration::from_millis(UPDATE_STEP_MS);
            if self.next_deadline <= now { self.next_deadline = now + Duration::from_millis(UPDATE_STEP_MS); }
            if self.step >= UPDATE_COUNT { self.exit_at = Some(now + Duration::from_millis(700)); }
        }
        // Paint the SAME native texture id on every eframe frame; egui samples
        // the shared wgpu TextureView through register_native_texture.
        let area = ui.max_rect();
        let (w, h) = (self.px[0] as f32, self.px[1] as f32);
        let scale = (area.width() / w).min(area.height() / h).max(0.001);
        let size = Vec2::new(w * scale, h * scale);
        let rect = Rect::from_min_size(area.center() - size * 0.5, size);
        ui.painter().rect_filled(area, 0.0, Color32::from_rgb(10, 12, 15));
        ui.painter().image(self.texture_id, rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        if let Some(exit_at) = self.exit_at {
            if now >= exit_at {
                self.report("completed");
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                ctx.request_repaint_after(exit_at.saturating_duration_since(now).max(Duration::from_millis(5)));
            }
        } else {
            ctx.request_repaint_after(self.next_deadline.saturating_duration_since(now).max(Duration::from_millis(2)));
        }
    }
}

fn main() {
    let project = load_stage_project().expect("load fixture before window");
    let layout = Layout::for_project(&project.project);
    let (w, h) = (layout.pixels[0] as f32 * 0.72, layout.pixels[1] as f32 * 0.72);
    let viewport = egui::ViewportBuilder::default().with_inner_size([w, h]).with_title("UI Quick R2 · aa_core::stage texture in egui WGPU30");
    let options = eframe::NativeOptions { viewport, renderer: eframe::Renderer::Wgpu, run_and_return: true, persist_window: false, ..Default::default() };
    let res = eframe::run_native("UI Quick R2 · egui stage PoC", options, Box::new(|cc| Ok(Box::new(StagePocApp::new(cc)))));
    if let Err(e) = res { eprintln!("egui stage PoC error: {e}"); std::process::exit(1); }
}
