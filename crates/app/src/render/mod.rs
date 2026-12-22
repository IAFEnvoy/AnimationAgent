mod caption;
mod captures;
mod checkpoints;
mod disk;
mod frame;
mod grading;
mod plugins;
pub(crate) mod preview;
pub mod stage;
mod temporal;
mod transform;
pub(crate) mod transition;
mod typography;
mod video;
pub(crate) use caption::caption_metrics;
pub(crate) mod vector;
use crate::timeline::*;
use anyhow::{Context, Result, ensure};
use cosmic_text::SwashCache;
use image::{Rgba, RgbaImage};
use serde_json::{Value as V, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
pub use transform::{Aff, Hit};
use typography::Typography;
use wgpu::{self as g, util::DeviceExt};
const FORMAT: g::TextureFormat = g::TextureFormat::Rgba8Unorm;
type Vec4 = [f32; 4];
type Item = [Vec4; 10];

pub fn resolve(root: &Path, url: &str) -> Result<PathBuf> {
    let root = root.canonicalize()?;
    let rel = Path::new(url);
    ensure!(
        !url.is_empty() && !url.starts_with(['/', '\\']) && !url.contains("://"),
        "无效的本地素材路径"
    );
    let external = rel.is_absolute() || rel.starts_with("..");
    if external {
        ensure!(
            rel.extension().is_some_and(|e| matches!(
                e.to_string_lossy().to_ascii_lowercase().as_str(),
                "png"
                    | "jpeg"
                    | "jpg"
                    | "webp"
                    | "gif"
                    | "wav"
                    | "mp3"
                    | "flac"
                    | "ogg"
                    | "m4a"
                    | "aac"
            )) || url.ends_with(".timing.json"),
            "外部引用仅支持媒体与时间文件"
        );
    } else {
        ensure!(
            rel.components().all(|x| matches!(
                x,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )),
            "无效路径"
        );
    }
    let file = root
        .join(rel)
        .canonicalize()
        .with_context(|| format!("缺失素材 {url}"))?;
    ensure!(
        (external || file.starts_with(root)) && file.is_file(),
        "无效素材路径"
    );
    Ok(file)
}
pub fn rgb(s: &str) -> Vec4 {
    let hex = s.trim_start_matches('#');
    let c = u32::from_str_radix(hex, 16).unwrap_or(0xffffff);
    let c = if hex.len() == 8 { c >> 8 } else { c };
    [
        ((c >> 16) & 255) as f32 / 255.,
        ((c >> 8) & 255) as f32 / 255.,
        (c & 255) as f32 / 255.,
        1.,
    ]
}
pub fn material<'a>(p: &'a V, o: &'a V) -> &'a V {
    if o["type"] == "symbol" {
        let mats = arr(o, "materials");
        return mats
            .iter()
            .find(|m| m["id"] == o["currentMaterialId"])
            .or(mats.first())
            .unwrap_or(o);
    }
    let a = asset(p, o);
    if a.is_null() { o } else { a }
}
pub fn source<'a>(p: &'a V, o: &'a V, f: &Frame) -> &'a str {
    let a = material(p, o);
    let talking = o["_speaking"] == true;
    let expression = o["type"] == "expression";
    if f.setup && a["stillFrameSource"] == "custom" && !st(a, "stillFrameCustomUrl").is_empty() {
        return st(a, "stillFrameCustomUrl");
    }
    let frames = arr(
        a,
        if expression {
            "speakingFrames"
        } else {
            "frames"
        },
    );
    if !f.setup
        && let Some(index) = o["_lipFrame"].as_u64()
    {
        if let Some(frame) = frames
            .get(index as usize)
            .filter(|v| !st(v, "url").is_empty())
        {
            return st(frame, "url");
        }
        if expression {
            return st(&a["defaultFrame"], "url");
        }
        return frames.first().map_or(st(a, "url"), |v| st(v, "url"));
    }
    if f.setup
        && a["stillFrameSource"] == "frame"
        && let Some(still) = frames.get(n(a, "stillFrameIndex", 0.) as usize)
    {
        return st(still, "url");
    }
    if !frames.is_empty() && (!expression || talking) && (!f.setup || !a["url"].is_string()) {
        let time = n(o, "_frameTime", f.time).max(0.);
        let fps = n(
            o,
            "_fps",
            n(a, if expression { "speakingFps" } else { "fps" }, 25.),
        );
        let repeat = o["_loop"]
            .as_bool()
            .unwrap_or(a[if expression { "speakingLoop" } else { "loop" }] != false);
        let i = animation_frame(a, frames, time, fps, repeat, !o["_fps"].is_number());
        return st(&frames[i], "url");
    }
    if expression {
        return st(&a["defaultFrame"], "url");
    }
    if a["url"].is_string() {
        st(a, "url")
    } else {
        a["backgroundImage"].as_str().unwrap_or(st(a, "path"))
    }
}
/// Shared by scene rendering and the asset preview. `aaLoopCount` counts
/// total plays; turning looping off always limits playback to a single play.
pub(crate) fn animation_frame(
    asset: &V,
    frames: &[V],
    time: f32,
    fps: f32,
    repeat: bool,
    variable_delays: bool,
) -> usize {
    if frames.len() <= 1 {
        return 0;
    }
    let plays = if repeat {
        asset["aaLoopCount"].as_u64().filter(|&n| n > 0)
    } else {
        Some(1)
    };
    let time = f64::from(time.max(0.));
    let fps = f64::from(fps.max(0.));
    let local_time = |elapsed: f64, cycle: f64| {
        if plays.is_some_and(|n| elapsed >= cycle * n as f64) {
            None
        } else if elapsed < cycle {
            Some(elapsed)
        } else {
            Some(elapsed % cycle)
        }
    };
    let last = frames.len() - 1;
    let base = n(asset, "aaBaseFps", 0.);
    if variable_delays && base > 0. {
        let delay = |v: &V| f64::from(n(v, "aaDurationMs", 1000. / base).max(0.01));
        let cycle = frames.iter().map(delay).sum::<f64>();
        let Some(mut t) = local_time(time * (fps / f64::from(base)), cycle) else {
            return last;
        };
        frames
            .iter()
            .position(|v| {
                t -= delay(v);
                t < 0.
            })
            .unwrap_or(last)
    } else {
        local_time((time * fps / 1000.).floor(), frames.len() as f64)
            .map_or(last, |frame| frame as usize)
    }
}
mod offscreen;
pub struct Renderer {
    pub device: g::Device,
    pub queue: g::Queue,
    filters: plugins::Filters,
    playback: checkpoints::Playback,
    pipeline: g::RenderPipeline,
    multiply: g::RenderPipeline,
    backdrop_blend: g::RenderPipeline,
    additive: g::RenderPipeline,
    screen: g::RenderPipeline,
    filter: g::RenderPipeline,
    scratch: Vec<Option<g::Texture>>,
    scratch_used: Vec<bool>,
    sampler: g::Sampler,
    transition: Option<transition::Pass>,
    pub target: g::Texture,
    pub(crate) transparent_output: bool,
    inspect: bool,
    inspected: Option<g::Texture>,
    cache: HashMap<String, g::BindGroup>,
    hit_maps: HashMap<String, transform::AlphaMap>,
    fills: vector::BitmapCache,
    mask_cache: vector::MaskCache,
    vector_bytes: usize,
    videos: video::Videos,

    pub hits: Vec<Hit>,
    pub(crate) deferred_subtitle: Option<(String, V)>,
    pub warning: String,
    root: PathBuf,
    // Keep the shared device alive until all renderer-owned resources are gone.
    offscreen: Option<std::sync::Arc<offscreen::Context>>,
}
pub(crate) fn texture(d: &g::Device, w: u32, h: u32) -> g::Texture {
    d.create_texture(&g::TextureDescriptor {
        label: Some("AnimationAgent"),
        size: g::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: g::TextureDimension::D2,
        format: FORMAT,
        usage: g::TextureUsages::TEXTURE_BINDING
            | g::TextureUsages::COPY_DST
            | g::TextureUsages::COPY_SRC
            | g::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    })
}
// Keep the native loader alive across offscreen jobs. Serialize only adapter/device
// creation, never frame submission, readback or the interactive window event loop.
pub(crate) fn offscreen_instance() -> (std::sync::MutexGuard<'static, ()>, &'static g::Instance) {
    static INIT: std::sync::Mutex<()> = std::sync::Mutex::new(());
    static INSTANCE: std::sync::OnceLock<g::Instance> = std::sync::OnceLock::new();
    let guard = INIT.lock().unwrap_or_else(|e| e.into_inner());
    (guard, INSTANCE.get_or_init(g::Instance::default))
}
impl Renderer {
    pub fn headless(w: u32, h: u32) -> Result<Self> {
        let context = offscreen::acquire()?;
        let mut r = Self::new(context.device.clone(), context.queue.clone(), w, h);
        r.offscreen = Some(context);
        Ok(r)
    }
    pub fn new(device: g::Device, queue: g::Queue, w: u32, h: u32) -> Self {
        let shader = device.create_shader_module(g::ShaderModuleDescriptor {
            label: Some("scene"),
            source: g::ShaderSource::Wgsl(crate::effects::scene_shader().into()),
        });
        let entry = |binding, ty| g::BindGroupLayoutEntry {
            binding,
            visibility: g::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let sprites = device.create_bind_group_layout(&g::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                entry(
                    0,
                    g::BindingType::Texture {
                        sample_type: g::TextureSampleType::Float { filterable: true },
                        view_dimension: g::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(1, g::BindingType::Sampler(g::SamplerBindingType::Filtering)),
            ],
        });
        let lights = device.create_bind_group_layout(&g::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                entry(
                    0,
                    g::BindingType::Buffer {
                        ty: g::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    1,
                    g::BindingType::Buffer {
                        ty: g::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
            ],
        });
        let layout = device.create_pipeline_layout(&g::PipelineLayoutDescriptor {
            bind_group_layouts: &[Some(&sprites), Some(&lights)],
            ..Default::default()
        });
        let backdrop_layout = device.create_pipeline_layout(&g::PipelineLayoutDescriptor {
            bind_group_layouts: &[Some(&sprites), Some(&lights), Some(&sprites)],
            ..Default::default()
        });
        let build = |blend, layout: &g::PipelineLayout, fragment: &str| {
            device.create_render_pipeline(&g::RenderPipelineDescriptor{
            label:Some("Native 2D"),layout:Some(layout),
            vertex:g::VertexState{module:&shader,entry_point:Some("vertex"),compilation_options:Default::default(),
                buffers:&[Some(g::VertexBufferLayout{array_stride:size_of::<Item>() as u64,step_mode:g::VertexStepMode::Instance,attributes:&g::vertex_attr_array![0=>Float32x4,1=>Float32x4,2=>Float32x4,3=>Float32x4,4=>Float32x4,5=>Float32x4,6=>Float32x4,7=>Float32x4,8=>Float32x4,9=>Float32x4]})]},
            fragment:Some(g::FragmentState{module:&shader,entry_point:Some(fragment),compilation_options:Default::default(),targets:&[Some(g::ColorTargetState{format:FORMAT,blend:Some(blend),write_mask:g::ColorWrites::ALL})]}),
            primitive:Default::default(),depth_stencil:None,multisample:Default::default(),multiview_mask:None,cache:None
        })
        };
        let backdrop_blend = build(
            g::BlendState::ALPHA_BLENDING,
            &backdrop_layout,
            "blend_fragment",
        );
        let make = |blend| build(blend, &layout, "fragment");
        let pipeline = make(g::BlendState::ALPHA_BLENDING);
        let filter = make(g::BlendState::REPLACE);
        let multiply = make(g::BlendState {
            color: g::BlendComponent {
                src_factor: g::BlendFactor::Dst,
                dst_factor: g::BlendFactor::OneMinusSrcAlpha,
                operation: g::BlendOperation::Add,
            },
            alpha: g::BlendComponent::OVER,
        });
        let glow = |dst_factor| {
            make(g::BlendState {
                color: g::BlendComponent {
                    src_factor: g::BlendFactor::One,
                    dst_factor,
                    operation: g::BlendOperation::Add,
                },
                alpha: g::BlendComponent::OVER,
            })
        };
        let additive = glow(g::BlendFactor::One);
        let screen = glow(g::BlendFactor::OneMinusSrc);
        let sampler = device.create_sampler(&g::SamplerDescriptor {
            mag_filter: g::FilterMode::Linear,
            min_filter: g::FilterMode::Linear,
            ..Default::default()
        });
        let target = texture(&device, w, h);
        Self {
            offscreen: None,
            filters: plugins::Filters::new(&device),
            playback: Default::default(),
            inspect: false,
            inspected: None,
            device,
            queue,

            pipeline,
            multiply,
            backdrop_blend,
            additive,
            screen,
            filter,
            transparent_output: false,
            scratch: vec![],
            scratch_used: vec![],
            sampler,
            transition: None,
            target,
            cache: HashMap::new(),
            hit_maps: HashMap::new(),
            fills: Default::default(),
            mask_cache: Default::default(),
            vector_bytes: 0,
            videos: Default::default(),

            hits: vec![],
            deferred_subtitle: None,
            warning: String::new(),
            root: PathBuf::new(),
        }
    }
    fn surface(&mut self, slot: usize, w: u32, h: u32) -> g::Texture {
        if slot >= self.scratch.len() {
            self.scratch.resize_with(slot + 1, || None);
            self.scratch_used.resize(slot + 1, false);
        }
        self.scratch_used[slot] = true;
        if self.scratch[slot]
            .as_ref()
            .is_none_or(|t| t.width() != w || t.height() != h)
        {
            self.scratch[slot] = Some(texture(&self.device, w, h));
        }
        self.scratch[slot].as_ref().unwrap().clone()
    }
    #[cfg(test)]
    pub fn test_scratch_usage(&self) -> (usize, u64) {
        self.scratch
            .iter()
            .flatten()
            .fold((0, 0), |(count, bytes), tex| {
                (
                    count + 1,
                    bytes + u64::from(tex.width()) * u64::from(tex.height()) * 4,
                )
            })
    }
    #[cfg(test)]
    pub fn test_branch_size(&self) -> [u32; 2] {
        let tex = self.scratch[2].as_ref().unwrap();
        [tex.width(), tex.height()]
    }
    pub fn clear(&mut self) {
        self.transition = None;
        self.playback = Default::default();
        self.scratch.clear();
        self.scratch_used.clear();
        self.filters.history.clear();
        self.cache.clear();
        self.hit_maps.clear();
        self.fills = Default::default();
        self.mask_cache = Default::default();
        self.vector_bytes = 0;
        self.videos = Default::default();
    }
    fn bind(&mut self, key: &str, img: RgbaImage) {
        if !key.is_empty()
            && let Some(map) = transform::AlphaMap::from_image(&img)
        {
            self.hit_maps.insert(key.to_owned(), map);
        }
        let group = self.upload_sprite(&img);
        self.cache.insert(key.to_string(), group);
    }
    fn upload_sprite(&self, img: &RgbaImage) -> g::BindGroup {
        let t = texture(&self.device, img.width(), img.height());
        self.queue.write_texture(
            t.as_image_copy(),
            img,
            g::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(img.width() * 4),
                rows_per_image: None,
            },
            t.size(),
        );
        self.texture_group(&t)
    }
    fn texture_group(&self, t: &g::Texture) -> g::BindGroup {
        self.device.create_bind_group(&g::BindGroupDescriptor {
            label: None,
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                g::BindGroupEntry {
                    binding: 0,
                    resource: g::BindingResource::TextureView(&t.create_view(&Default::default())),
                },
                g::BindGroupEntry {
                    binding: 1,
                    resource: g::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }
    fn sprite(&mut self, p: &V, o: &V, f: &Frame, m: Aff) -> String {
        if o["aaVector"].is_object() {
            let size = vector::projected(m, [self.target.width(), self.target.height()], 4096);
            let key = format!("vector:{:x}", vector::key(p, o, size));
            if !self.cache.contains_key(&key) {
                let Some(img) = vector::draw_sized(o, size, &self.root, p, &mut self.fills) else {
                    self.warning = "矢量姿态或位图素材缺失".into();
                    return String::new();
                };
                self.vector_bytes += img.len();
                self.bind(&key, img);
            }
            return key;
        }
        if o["type"] == "text" {
            let txt = crate::timeline::visible_text(o, f.time);
            let mut style = o.clone();
            for k in [
                "x",
                "y",
                "rotation",
                "scaleX",
                "scaleY",
                "alpha",
                "_passes",
                "_reveal",
                "animations",
            ] {
                style.as_object_mut().unwrap().remove(k);
            }
            let key = format!("text:{style}:{txt}");
            if !self.cache.contains_key(&key) {
                if style["id"] == "_subtitle" && style["_inner"].is_number() {
                    self.bind(&key, text_image(&style, &txt));
                    return key;
                }
                let mut img = None;
                let result = crate::bridge::invoke("typography", 0, &(&style, txt), |_, bytes| {
                    let w = n(o, "width", 1000.).clamp(1., 4096.) as u32;
                    let h = n(o, "height", 150.).clamp(1., 4096.) as u32;
                    img = Some(
                        RgbaImage::from_raw(w, h, bytes.to_vec()).context("文字纹理尺寸异常")?,
                    );
                    Ok(())
                });
                let img = match result.and_then(|()| img.context("文字模块没有返回纹理"))
                {
                    Ok(img) => img,
                    Err(e) => {
                        self.warning = format!("{e:#}");
                        return String::new();
                    }
                };
                self.bind(&key, img);
            }
            return key;
        }
        let url = source(p, o, f);
        if url.is_empty() {
            return String::new();
        }
        if url.to_ascii_lowercase().ends_with(".svg") {
            let extent = (n(o, "width", 256.) * n(o, "scaleX", 1.))
                .abs()
                .max((n(o, "height", 256.) * n(o, "scaleY", 1.)).abs());
            let edge = (extent.ceil().clamp(128., 4096.) as u32).next_power_of_two();
            let key = format!("svg:{edge}:{url}");
            if !self.cache.contains_key(&key) {
                match resolve(&self.root, url)
                    .and_then(|p| crate::project::imports::svg::load_scaled(&p, edge))
                {
                    Ok(img) => self.bind(&key, img),
                    Err(err) => {
                        self.warning = err.to_string();
                        return String::new();
                    }
                }
            }
            return key;
        }
        if !self.cache.contains_key(url) {
            let result = resolve(&self.root, url).and_then(|path| {
                Ok({
                    let img = image::open(path)?;
                    if img.width() > 4096 || img.height() > 4096 {
                        img.thumbnail(4096, 4096)
                    } else {
                        img
                    }
                }
                .into_rgba8())
            });
            match result {
                Ok(img) => self.bind(url, img),
                Err(e) => {
                    self.warning = e.to_string();
                    return String::new();
                }
            }
        }
        url.to_string()
    }
    pub fn pixels(&self) -> Result<Vec<u8>> {
        self.read_texture(&self.target)
    }
    fn read_texture(&self, tex: &g::Texture) -> Result<Vec<u8>> {
        let (buf, stride) = self.map_texture(tex)?;
        let width = tex.width() * 4;
        let data = buf.slice(..).get_mapped_range()?;
        if width == stride {
            return Ok(data.to_vec());
        }
        let mut packed = Vec::with_capacity(width as usize * tex.height() as usize);
        for row in data.chunks_exact(stride as usize) {
            packed.extend_from_slice(&row[..width as usize]);
        }
        Ok(packed)
    }
    // The caller owns the completed mapping. No wait is needed on the UI thread.
    fn map_texture(&self, tex: &g::Texture) -> Result<(g::Buffer, u32)> {
        let width = tex.width() * 4;
        let stride = width.next_multiple_of(256);
        let buf = self.device.create_buffer(&g::BufferDescriptor {
            label: None,
            size: stride as u64 * tex.height() as u64,
            usage: g::BufferUsages::MAP_READ | g::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            g::TexelCopyBufferInfo {
                buffer: &buf,
                layout: g::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: None,
                },
            },
            tex.size(),
        );
        self.queue.submit([enc.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        buf.slice(..).map_async(g::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device.poll(g::PollType::wait_indefinitely())?;
        rx.recv()??;
        Ok((buf, stride))
    }
}

thread_local! {static FONTS:std::cell::RefCell<Typography>=std::cell::RefCell::new(Typography{system:typography::font_system(),cache:SwashCache::new()});}
pub(crate) fn text_image(style: &V, content: &str) -> RgbaImage {
    if style["id"] == "_subtitle" && style["_inner"].is_number() {
        return FONTS.with_borrow_mut(|fonts| caption::draw(fonts, style, content));
    }
    FONTS.with_borrow_mut(|fonts| fonts.draw(style, content))
}
