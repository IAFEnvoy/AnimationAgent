mod captures;
mod checkpoints;
mod disk;
mod frame;
mod plugins;
pub(crate) mod preview;
pub mod stage;
mod temporal;
mod transform;
mod typography;
pub(crate) mod vector;
use crate::timeline::*;
use anyhow::{Context, Result, ensure};
use cosmic_text::{FontSystem, SwashCache};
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
        let base = n(a, "aaBaseFps", 0.);
        let i = if base > 0. && !o["_fps"].is_number() {
            let delay = |v: &V| n(v, "aaDurationMs", 1000. / base).max(0.01);
            let mut t = time * fps / base;
            if repeat {
                t %= frames.iter().map(delay).sum::<f32>();
            }
            frames
                .iter()
                .position(|v| {
                    t -= delay(v);
                    t < 0.
                })
                .unwrap_or(frames.len() - 1)
        } else {
            let idx = (time * fps / 1000.) as usize;
            if repeat {
                idx % frames.len()
            } else {
                idx.min(frames.len() - 1)
            }
        };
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
pub struct Renderer {
    pub device: g::Device,
    pub queue: g::Queue,
    filters: plugins::Filters,
    playback: checkpoints::Playback,
    pipeline: g::RenderPipeline,
    multiply: g::RenderPipeline,
    filter: g::RenderPipeline,
    scratch: Vec<Option<g::Texture>>,
    sampler: g::Sampler,
    pub target: g::Texture,
    inspect: bool,
    inspected: Option<g::Texture>,
    cache: HashMap<String, g::BindGroup>,
    fills: vector::BitmapCache,

    pub hits: Vec<Hit>,
    pub(crate) deferred_subtitle: Option<(String,V)>,
    pub warning: String,
    root: PathBuf,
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
impl Renderer {
    pub fn headless(w: u32, h: u32) -> Result<Self> {
        let instance = g::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default()))?;
        let (d, q) = pollster::block_on(adapter.request_device(&Default::default()))?;
        Ok(Self::new(d, q, w, h))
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
        let make = |blend| {
            device.create_render_pipeline(&g::RenderPipelineDescriptor{
            label:Some("Native 2D"),layout:Some(&layout),
            vertex:g::VertexState{module:&shader,entry_point:Some("vertex"),compilation_options:Default::default(),
                buffers:&[Some(g::VertexBufferLayout{array_stride:size_of::<Item>() as u64,step_mode:g::VertexStepMode::Instance,attributes:&g::vertex_attr_array![0=>Float32x4,1=>Float32x4,2=>Float32x4,3=>Float32x4,4=>Float32x4,5=>Float32x4,6=>Float32x4,7=>Float32x4,8=>Float32x4,9=>Float32x4]})]},
            fragment:Some(g::FragmentState{module:&shader,entry_point:Some("fragment"),compilation_options:Default::default(),targets:&[Some(g::ColorTargetState{format:FORMAT,blend:Some(blend),write_mask:g::ColorWrites::ALL})]}),
            primitive:Default::default(),depth_stencil:None,multisample:Default::default(),multiview_mask:None,cache:None
        })
        };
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
        let sampler = device.create_sampler(&g::SamplerDescriptor {
            mag_filter: g::FilterMode::Linear,
            min_filter: g::FilterMode::Linear,
            ..Default::default()
        });
        let target = texture(&device, w, h);
        Self {
            filters: plugins::Filters::new(&device),
            playback: Default::default(),
            inspect: false,
            inspected: None,
            device,
            queue,

            pipeline,
            multiply,
            filter,
            scratch: vec![],
            sampler,
            target,
            cache: HashMap::new(),
            fills: Default::default(),

            hits: vec![],
            deferred_subtitle: None,
            warning: String::new(),
            root: PathBuf::new(),
        }
    }
    fn surface(&mut self, slot: usize, w: u32, h: u32) -> g::Texture {
        if slot >= self.scratch.len() {
            self.scratch.resize_with(slot + 1, || None);
        }
        if self.scratch[slot]
            .as_ref()
            .is_none_or(|t| t.width() != w || t.height() != h)
        {
            self.scratch[slot] = Some(texture(&self.device, w, h));
        }
        self.scratch[slot].as_ref().unwrap().clone()
    }
    #[cfg(test)]
    pub fn test_branch_size(&self) -> [u32; 2] {
        let tex = self.scratch[2].as_ref().unwrap();
        [tex.width(), tex.height()]
    }
    pub fn clear(&mut self) {
        self.playback = Default::default();
        self.filters.history.clear();
        self.cache.clear();
        self.fills = Default::default();
    }
    fn bind(&mut self, key: &str, img: RgbaImage) {
        let t = texture(&self.device, img.width(), img.height());
        self.queue.write_texture(
            t.as_image_copy(),
            &img,
            g::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(img.width() * 4),
                rows_per_image: None,
            },
            t.size(),
        );
        self.cache.insert(key.to_string(), self.texture_group(&t));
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
    fn sprite(&mut self, p: &V, o: &V, f: &Frame) -> String {
        if o["aaVector"].is_object() {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            for k in ["aaVector", "_vectorFrom", "_vectorTo", "_vectorMix"] {
                o[k].hash(&mut hasher);
            }
            for frame in arr(&o["aaVector"], "frames") {
                for style in arr(frame, "styles")
                    .iter()
                    .filter(|s| s["kind"] == "BitmapFill")
                {
                    st(asset(p, style), "url").hash(&mut hasher);
                }
            }
            let key = format!("vector:{:x}", hasher.finish());
            if !self.cache.contains_key(&key) {
                let Some(img) = vector::draw(o, 2048., &self.root, p, &mut self.fills) else {
                    self.warning = "矢量姿态或位图素材缺失".into();
                    return String::new();
                };
                self.bind(&key, img);
            }
            return key;
        }
        if o["type"] == "text" {
            let mut txt = st(o, "content").to_string();
            if o["writingMode"] == "vertical" {
                txt = txt
                    .chars()
                    .map(|c| c.to_string())
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            if o["revealInitialState"] == "typewriter" || o["_reveal"].is_number() {
                txt = txt
                    .chars()
                    .take((n(o, "_reveal", f.time) * n(o, "revealSpeed", 10.) / 1000.) as usize)
                    .collect();
            }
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
}

pub(crate) fn text_image(style: &V, content: &str) -> RgbaImage {
    thread_local! {static FONTS:std::cell::RefCell<Typography>=std::cell::RefCell::new(Typography{system:FontSystem::new(),cache:SwashCache::new()});}
    FONTS.with_borrow_mut(|fonts| fonts.draw(style, content))
}
