//! Slint 1.19.1 + wgpu 30 shared Device/Queue/Texture PoC.
//!
//! Flow:
//!   1. We create ONE wgpu Instance/Adapter/Device/Queue ourselves.
//!   2. Slint's backend is configured with `WGPUConfiguration::Manual { instance, adapter, device, queue }`.
//!   3. We allocate ONE 1920x1080 Rgba8Unorm texture with TEXTURE_BINDING | RENDER_ATTACHMENT | COPY_DST
//!      on that device and hand `slint::Image::try_from(texture)` to a Slint `Image` element.
//!   4. Every update we only call `queue.write_texture` on the SAME texture (no new texture,
//!      no CPU read-back, no second device) and request a redraw.
//!   5. A rendering notifier confirms Slint renders through the WGPU30 backend and lets us
//!      record AfterRendering timestamps.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slint::wgpu_30::{wgpu, WGPUConfiguration};

slint::slint! {
    #[edition = "1.19"]
    export component PocWindow inherits Window {
        in property <image> frame-img;
        width: 800px;
        height: 450px;
        background: #101418;
        Image {
            source: root.frame-img;
            width: 100%;
            height: 100%;
            image-fit: contain;
        }
        Text { x: 10px; y: 6px; text: "Slint 1.19.1 · wgpu 30 shared Device/Queue/Texture PoC"; color: white; font-size: 14px; }
    }
}

const W: u32 = 1920;
const H: u32 = 1080;
const UPDATES: usize = 180;

fn percentile(mut v: Vec<f64>, q: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let idx = ((v.len() as f64 * q).ceil() as usize).saturating_sub(1).min(v.len() - 1);
    v[idx]
}

fn main() {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = wgpu::Backends::from_env().unwrap_or(wgpu::Backends::DX12 | wgpu::Backends::VULKAN);
    let instance = wgpu::Instance::new(desc);
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }))
    .expect("request_adapter");
    let adapter_info = adapter.get_info();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("aa-bench-slint-poc-manual-device"),
        ..Default::default()
    }))
    .expect("request_device");

    let size = wgpu::Extent3d {
        width: W,
        height: H,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("aa-bench-slint-poc-shared-1920x1080"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let texture_for_write = texture.clone();
    let imported = slint::Image::try_from(texture).expect("slint::Image::try_from(wgpu::Texture)");

    // Pre-build the four source frames BEFORE the timed updates.
    let frames: Arc<Vec<Vec<u8>>> = Arc::new((0..4).map(aa_ui_bench::frame).collect());

    slint::BackendSelector::new()
        .require_wgpu_30(WGPUConfiguration::Manual {
            instance,
            adapter,
            device: device.clone(),
            queue: queue.clone(),
        })
        .select()
        .expect("select Slint wgpu30 backend with Manual config");

    let app = PocWindow::new().expect("create PocWindow");
    app.set_frame_img(imported);
    app.show().expect("show");

    let saw_wgpu30 = Arc::new(AtomicUsize::new(0));
    let after_times: Arc<Mutex<Vec<Instant>>> = Arc::new(Mutex::new(Vec::new()));
    let before_count = Arc::new(AtomicUsize::new(0));
    {
        let saw = saw_wgpu30.clone();
        let after = after_times.clone();
        let before = before_count.clone();
        app.window()
            .set_rendering_notifier(move |state, graphics_api| {
                if matches!(graphics_api, slint::GraphicsAPI::WGPU30 { .. }) {
                    saw.fetch_add(1, Ordering::Relaxed);
                }
                match state {
                    slint::RenderingState::BeforeRendering => {
                        before.fetch_add(1, Ordering::Relaxed);
                    }
                    slint::RenderingState::AfterRendering => {
                        after.lock().unwrap().push(Instant::now());
                    }
                    _ => {}
                }
            })
            .expect("set_rendering_notifier (WGPU30 only)");
    }

    let write_ms: Arc<Mutex<Vec<f64>>> = Arc::new(Mutex::new(Vec::new()));
    let counter = Arc::new(AtomicUsize::new(0));
    let timer = slint::Timer::default();
    {
        let weak = app.as_weak();
        let queue = queue.clone();
        let texture = texture_for_write.clone();
        let frames = frames.clone();
        let write_ms = write_ms.clone();
        let counter = counter.clone();
        timer.start(slint::TimerMode::Repeated, Duration::from_millis(16), move || {
            let n = counter.fetch_add(1, Ordering::Relaxed);
            if n >= UPDATES {
                return;
            }
            let idx = n % 4;
            let t = Instant::now();
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &frames[idx],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(W * 4),
                    rows_per_image: Some(H),
                },
                size,
            );
            write_ms
                .lock()
                .unwrap()
                .push(t.elapsed().as_secs_f64() * 1000.0);
            if let Some(app) = weak.upgrade() {
                app.window().request_redraw();
            }
            if n + 1 >= UPDATES {
                let weak2 = weak.clone();
                slint::Timer::single_shot(Duration::from_millis(600), move || {
                    let _ = weak2.upgrade();
                    let _ = slint::quit_event_loop();
                });
            }
        });
    }

    let run_start = Instant::now();
    let _ = app.run();
    let run_ms = run_start.elapsed().as_secs_f64() * 1000.0;
    timer.stop();

    let writes = write_ms.lock().unwrap().clone();
    let afters = after_times.lock().unwrap().clone();
    let dts: Vec<f64> = afters
        .windows(2)
        .map(|w| (w[1] - w[0]).as_secs_f64() * 1000.0)
        .collect();
    let saw = saw_wgpu30.load(Ordering::Relaxed);
    let before = before_count.load(Ordering::Relaxed);

    let report = format!(
        concat!(
            "{{\n",
            "  \"poc\": \"slint-wgpu-shared-texture\",\n",
            "  \"slint_version\": \"1.19.1\",\n",
            "  \"wgpu_adapter\": \"{}\",\n",
            "  \"wgpu_backend\": \"{:?}\",\n",
            "  \"wgpu_device_type\": \"{:?}\",\n",
            "  \"wgpu_driver\": \"{} {}\",\n",
            "  \"configuration\": \"WGPUConfiguration::Manual (instance, adapter, device, queue supplied by benchmark)\",\n",
            "  \"manual_devices_created\": 1,\n",
            "  \"manual_queues\": 1,\n",
            "  \"textures_allocated\": 1,\n",
            "  \"texture_format\": \"Rgba8Unorm\",\n",
            "  \"texture_size\": \"1920x1080\",\n",
            "  \"texture_usage\": \"TEXTURE_BINDING | RENDER_ATTACHMENT | COPY_DST\",\n",
            "  \"interop_api\": \"slint::Image::try_from(wgpu::Texture) -> slint::Image\",\n",
            "  \"upload_api\": \"wgpu::Queue::write_texture on the Manual queue\",\n",
            "  \"cpu_readback\": false,\n",
            "  \"texture_recreated\": false,\n",
            "  \"second_device_created\": false,\n",
            "  \"updates\": {},\n",
            "  \"write_texture_bytes_per_update\": 8294400,\n",
            "  \"write_texture_ms_p50\": {:.3},\n",
            "  \"write_texture_ms_p95\": {:.3},\n",
            "  \"write_texture_ms_max\": {:.3},\n",
            "  \"rendering_notifier_wgpu30_calls\": {},\n",
            "  \"before_rendering_count\": {},\n",
            "  \"after_rendering_count\": {},\n",
            "  \"after_rendering_interval_ms_p50\": {:.3},\n",
            "  \"after_rendering_interval_ms_p95\": {:.3},\n",
            "  \"after_rendering_interval_ms_max\": {:.3},\n",
            "  \"run_wall_ms\": {:.1},\n",
            "  \"note\": \"write_texture_ms is CPU-side call time only (command recording/copy submission), not GPU execution. AfterRendering is the notifier callback, not an OS present timestamp. GPU->CPU readback was not used and was not measured.\"\n",
            "}}\n"
        ),
        adapter_info.name,
        adapter_info.backend,
        adapter_info.device_type,
        adapter_info.driver,
        adapter_info.driver_info,
        writes.len(),
        percentile(writes.clone(), 0.50),
        percentile(writes.clone(), 0.95),
        writes.iter().cloned().fold(0.0_f64, f64::max),
        saw,
        before,
        afters.len(),
        percentile(dts.clone(), 0.50),
        percentile(dts.clone(), 0.95),
        dts.iter().cloned().fold(0.0_f64, f64::max),
        run_ms,
    );
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../results/poc");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("slint-wgpu-poc.json");
    let _ = std::fs::write(&path, &report);
    print!("{report}");
    println!("AA_BENCH_POC_DONE path={}", path.display());
    // The normal Rust teardown path of this Manual-config window ended in 0xC0000409
    // (STATUS_STACK_BUFFER_OVERRUN) *after* the event loop and the report were complete.
    // Exit explicitly so the PoC result can be collected reliably; see REPORT.md (已发现问题).
    std::process::exit(0);
}
