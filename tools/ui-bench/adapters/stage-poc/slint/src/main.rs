//! UI Quick R2 optional PoC: the real aa_core::stage target sampled directly by
//! Slint 1.19.1 FemtoVG on WGPU 30 via the unstable Manual device configuration.
//! No pixels/readback API, no CPU upload, no replacement texture, no second device.
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};
use aa_stage_poc_common::{load_stage_project, percentile, report_dir, update_time, UPDATE_COUNT, UPDATE_STEP_MS, TIMES_MS};
use aa_core::stage::{Layout, Request, Stage};
use slint::wgpu_30::{wgpu, WGPUConfiguration};
use slint::{ComponentHandle, Image};

slint::slint! {
    #[edition = "1.19"]
    export component StagePocWindow inherits Window {
        in property <image> stage-img;
        in property <string> info;
        width: 960px;
        height: 540px;
        background: #0a0c0f;
        Image {
            source: root.stage-img;
            x: 0; y: 0; width: 100%; height: 100%;
            image-fit: contain;
        }
        Text {
            x: 8px; y: 6px;
            text: root.info;
            color: #e6edf3;
            font-size: 13px;
        }
    }
}

#[derive(Default)]
struct Stats {
    draw_ms: Vec<f64>,
    wall_ms: Vec<f64>,
    ready_count: usize,
    error_samples: Vec<String>,
    same_texture_all: bool,
}

fn main() {
    let loaded = load_stage_project().expect("load examples/stage.aaproj through aa_core::services");
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = wgpu::Backends::from_env().unwrap_or(wgpu::Backends::DX12 | wgpu::Backends::VULKAN);
    let instance = wgpu::Instance::new(desc);
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    })).expect("request_adapter");
    let info = adapter.get_info();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("aa-r2-stage-poc-slint-manual-device"),
        ..Default::default()
    })).expect("request_device");
    let layout = Layout::for_project(&loaded.project);
    let stage = Rc::new(RefCell::new(Stage::new(&device, &queue, info.name.clone(), layout)));
    let first_texture = stage.borrow().texture().clone();
    let imported = Image::try_from(stage.borrow().texture().clone())
        .expect("slint::Image::try_from(aa_core::stage::Stage::texture())");

    slint::BackendSelector::new()
        .require_wgpu_30(WGPUConfiguration::Manual {
            instance: instance.clone(), adapter: adapter.clone(), device: device.clone(), queue: queue.clone(),
        })
        .select().expect("select Slint WGPU30 Manual backend");
    let app = StagePocWindow::new().expect("create StagePocWindow");
    app.set_stage_img(imported);
    app.set_info(slint::SharedString::from(format!(
        "R2 stage PoC · Slint FemtoVG/WGPU30 Manual · Stage::texture() {}x{} · wgpu30",
        layout.pixels[0], layout.pixels[1]
    )));
    let stats = Rc::new(RefCell::new(Stats { same_texture_all: true, ..Default::default() }));
    let app = app.clone();
    app.show().expect("show");
    let started = Instant::now();
    let timer = slint::Timer::default();
    {
        let stage = stage.clone();
        let stats = stats.clone();
        let project = loaded.project.clone();
        let scene = loaded.scene.clone();
        let root = loaded.root.clone();
        let first_texture = first_texture.clone();
        let mut step = 0usize;
        let weak = app.as_weak();
        timer.start(slint::TimerMode::Repeated, Duration::from_millis(UPDATE_STEP_MS), move || {
            if step >= UPDATE_COUNT { return; }
            let time = update_time(step);
            let wall = Instant::now();
            let outcome = stage.borrow_mut().render(Request {
                root: &root, project: &project, scene: &scene, time, setup: false, playing: false,
            });
            let wall_ms = wall.elapsed().as_secs_f64() * 1000.0;
            let mut s = stats.borrow_mut();
            s.wall_ms.push(wall_ms);
            match outcome {
                Ok(o) => {
                    if let Some(d) = o.draw_time { s.draw_ms.push(d.as_secs_f64() * 1000.0); }
                    else if s.error_samples.len() < 8 { s.error_samples.push(format!("step {step} time {time} returned draw_time=None")); }
                    if o.ready { s.ready_count += 1; }
                    if !o.error.is_empty() && s.error_samples.len() < 8 { s.error_samples.push(o.error); }
                }
                Err(e) => { if s.error_samples.len() < 8 { s.error_samples.push(format!("{e:#}")); } }
            }
            s.same_texture_all &= stage.borrow().texture() == &first_texture;
            drop(s);
            step += 1;
            if let Some(app) = weak.upgrade() { app.window().request_redraw(); }
            if step >= UPDATE_COUNT {
                let weak2 = weak.clone();
                slint::Timer::single_shot(Duration::from_millis(700), move || {
                    let _ = weak2.upgrade();
                    let _ = slint::quit_event_loop();
                });
            }
        });
    }
    let _ = app.run();
    timer.stop();
    let s = stats.borrow();
    let report = serde_json::json!({
        "poc": "aa-core-stage-texture-slint-wgpu30",
        "status": if s.wall_ms.len() == UPDATE_COUNT { "completed" } else { "incomplete" },
        "backend": "Slint 1.19.1 FemtoVG / WGPU 30 (renderer-femtovg-wgpu, unstable-wgpu-30)",
        "ui_backend": "slint::BackendSelector::require_wgpu_30(WGPUConfiguration::Manual { instance, adapter, device, queue })",
        "wgpu_adapter_backend": format!("{} / {:?} / {:?}", info.name, info.backend, info.device_type),
        "wgpu_backend_detail": format!("driver={} {}; wgpu30 reexport from slint::wgpu_30", info.driver, info.driver_info),
        "fixture": "examples/stage.aaproj (loaded through public aa_core::services::project, same package as app)",
        "root": loaded.root.display().to_string(),
        "layout_pixels": layout.pixels,
        "texture_format": format!("{:?}", first_texture.format()),
        "texture_usage": format!("{:?}", first_texture.usage()),
        "time_sequence_ms": TIMES_MS,
        "update_step_ms": UPDATE_STEP_MS,
        "updates_requested": UPDATE_COUNT,
        "updates_with_draw_time": s.draw_ms.len(),
        "updates_ready": s.ready_count,
        "same_texture_after_all_updates": s.same_texture_all,
        "texture_recreated": !s.same_texture_all,
        "cpu_readback_or_reupload": false,
        "pixels_api_called": false,
        "second_device_created": false,
        "same_device_proof": "Stage::new(&device, &queue, ...) then WGPUConfiguration::Manual carries exactly those clones to Slint; Image::try_from(SAME wgpu::Texture)",
        "api_path": "one benchmark Instance/Adapter/Device/Queue -> Stage::new -> Image::try_from(Stage::texture()) -> Slint Image.source -> Manual WGPU30 renderer samples it directly",
        "draw_cpu_ms_p50": percentile(s.draw_ms.clone(), 0.50),
        "draw_cpu_ms_p95": percentile(s.draw_ms.clone(), 0.95),
        "draw_cpu_ms_max": s.draw_ms.iter().cloned().fold(0.0, f64::max),
        "update_wall_ms_p50": percentile(s.wall_ms.clone(), 0.50),
        "update_wall_ms_p95": percentile(s.wall_ms.clone(), 0.95),
        "update_wall_ms_max": s.wall_ms.iter().cloned().fold(0.0, f64::max),
        "first_draw_wall_ms": s.wall_ms.first().cloned().unwrap_or(0.0),
        "run_wall_ms": started.elapsed().as_secs_f64() * 1000.0,
        "error_samples": s.error_samples,
        "note": "draw_cpu_ms is Stage::Outcome::draw_time (CPU command encoding/draw call time, not GPU completion or present). Correctness/interop PoC only, not the six-group performance protocol. No GPU->CPU readback was performed by the PoC; Stage::render was used directly, no pixels() call."
    });
    let dir = report_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("slint-wgpu30-stage-poc.json");
    let _ = std::fs::write(&path, serde_json::to_string_pretty(&report).unwrap());
    print!("{}", serde_json::to_string_pretty(&report).unwrap());
    println!("\nAA_R2_STAGE_POC_SLINT_DONE updates={} report={}", s.draw_ms.len(), path.display());
    drop(s);
    // As in R1's Slint Manual PoC, report before teardown; a normal Drop used
    // to hit an unlocated STATUS_STACK_BUFFER_OVERRUN. Use an explicit exit
    // after the report is safely on disk (and record whether teardown itself
    // is later checked; this PoC does not claim a clean normal teardown).
    std::process::exit(0);
}
