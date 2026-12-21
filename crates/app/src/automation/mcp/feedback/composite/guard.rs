//! Preflight for the MCP compositor. The normal desktop media resolver is
//! intentionally unchanged: it also serves workflows where external links are valid.
use super::*;
use crate::timeline::{Frame, arr, asset};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::ErrorKind,
    path::{Component, PathBuf},
};

const MIB: u64 = 1024 * 1024;
const MAX_MEDIA_BYTES: u64 = 32 * MIB;
const MAX_MEDIA_PIXELS: u64 = 24 * MIB;
const MAX_FILES: usize = 512;
const MAX_OBJECTS: usize = 256;
const MAX_SAMPLES: usize = 4 * 1024 * 1024; // interleaved f32 samples per raw speech clip

#[derive(Clone)]
struct Local {
    path: PathBuf,
    len: u64,
}

pub(super) struct Guard {
    root: PathBuf,
    deadline: Instant,
    paths: HashMap<String, Option<Local>>,
    assets: HashSet<*const V>, // addresses of immutable records in the borrowed project
    pictures: HashSet<String>,
    videos: HashSet<String>,
    media_bytes: u64,
    media_pixels: u64,
    generated_pixels: u64,
    speech_samples: usize,
    json_left: usize,
}

impl Guard {
    pub(super) fn new(root: &Path, deadline: Instant) -> Result<Self> {
        // A bare project filename has its trusted material root in the cwd.
        let root = if root.as_os_str().is_empty() {
            Path::new(".")
        } else {
            root
        };
        let root = root.canonicalize().context("无法定位工程素材根目录")?;
        ensure!(root.is_dir(), "工程素材根目录无效");
        Ok(Self {
            root,
            deadline,
            paths: HashMap::new(),
            assets: HashSet::new(),
            pictures: HashSet::new(),
            videos: HashSet::new(),
            media_bytes: 0,
            media_pixels: 0,
            generated_pixels: 0,
            speech_samples: 0,
            json_left: 300_000,
        })
    }
    pub(super) fn root(&self) -> &Path {
        &self.root
    }
    pub(super) fn check_time(&self) -> Result<()> {
        ensure!(Instant::now() < self.deadline, "场景画面渲染超过时间预算");
        Ok(())
    }

    fn local(&mut self, name: &str) -> Result<Option<Local>> {
        if let Some(found) = self.paths.get(name) {
            return Ok(found.clone());
        }
        self.check_time()?;
        ensure!(self.paths.len() < MAX_FILES, "场景素材引用数量超出预览上限");
        let relative = Path::new(name);
        ensure!(
            !name.is_empty()
                && name.len() <= 1024
                && !name.starts_with(['/', '\\'])
                && !name.contains([':', '\0', '*', '?', '"', '<', '>', '|'])
                && name
                    .split(['/', '\\'])
                    .all(|part| !part.ends_with(['.', ' ']) || part == ".")
                && relative
                    .components()
                    .all(|part| matches!(part, Component::Normal(_) | Component::CurDir)),
            "MCP 场景画面只允许工程内相对素材路径"
        );
        let candidate = self.root.join(relative);
        let found = match candidate.canonicalize() {
            Ok(path) => {
                ensure!(
                    path.starts_with(&self.root),
                    "MCP 场景画面拒绝工程外素材链接"
                );
                let meta = fs::metadata(&path).context("无法读取工程素材信息")?;
                ensure!(meta.is_file(), "预览素材不是普通文件");
                Some(Local {
                    path,
                    len: meta.len(),
                })
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                // A missing optional file/sidecar is OK, but don't mistake an
                // absent leaf under an escaping junction/symlink for a safe path.
                for ancestor in candidate.ancestors() {
                    if ancestor == self.root {
                        break;
                    }
                    match fs::symlink_metadata(ancestor) {
                        Err(e) if e.kind() == ErrorKind::NotFound => continue,
                        Err(e) => return Err(e).context("无法验证工程素材路径"),
                        Ok(_) => {
                            let actual = ancestor.canonicalize().context("无效的工程素材链接")?;
                            ensure!(
                                actual.starts_with(&self.root),
                                "MCP 场景画面拒绝工程外素材链接"
                            );
                            break;
                        }
                    }
                }
                None
            }
            Err(e) => return Err(e).context("无法验证工程素材路径"),
        };
        self.paths.insert(name.to_owned(), found.clone());
        Ok(found)
    }

    fn visit(&mut self, value: &V, depth: usize) -> Result<()> {
        ensure!(
            depth <= 64 && self.json_left > 0,
            "场景或素材数据超出预览上限"
        );
        self.json_left -= 1;
        match value {
            V::Object(map) => {
                for (key, val) in map {
                    // Includes paths present only in scene actions, not just the
                    // one currently selected by the animation evaluator.
                    if matches!(
                        key.as_str(),
                        "url"
                            | "backgroundImage"
                            | "path"
                            | "audioPath"
                            | "stillFrameCustomUrl"
                            | "thumbnailPath"
                            | "thumbnail"
                            | "timingAudioPath"
                    ) && let Some(name) = val.as_str().filter(|s| !s.is_empty())
                    {
                        self.local(name)?;
                    } else {
                        self.visit(val, depth + 1)?;
                    }
                }
            }
            V::Array(list) => {
                for val in list {
                    self.visit(val, depth + 1)?;
                }
            }
            V::String(s) => ensure!(s.len() <= 64 * 1024, "场景或素材文本超出预览上限"),
            _ => (),
        }
        Ok(())
    }

    pub(super) fn scene(&mut self, project: &V, scene: &V, setup: bool) -> Result<()> {
        ensure!(
            arr(&scene["setup"], "objects").len() <= MAX_OBJECTS,
            "场景对象超出预览上限"
        );
        self.visit(scene, 0)?;
        for o in arr(&scene["setup"], "objects") {
            self.asset(asset(project, o))?;
        }
        if setup {
            return Ok(());
        }
        let mut checked = HashSet::new();
        // Timeline evaluation can read timing before the evaluated frame is
        // available (including older camera-follow samples). Validate it first.
        for block in arr(scene, "script") {
            let name = st(&block["ttsConfig"], "audioPath");
            if name.is_empty() || !checked.insert(name) {
                continue;
            }
            self.speech(name)?;
        }
        Ok(())
    }

    pub(super) fn overlay(&mut self, project: &V) -> Result<()> {
        let video = crate::engine::video_overlay::config(project);
        let mark = &video["watermark"];
        if mark["enabled"] == true {
            self.visit(mark, 0)?;
            if mark["kind"] == "image" {
                self.picture(st(mark, "url"))?;
            }
        }
        let progress = &video["progress"];
        if progress["enabled"] == true {
            self.visit(progress, 0)?;
            match st(progress, "kind") {
                "image" => self.picture(st(progress, "url"))?,
                "model" => {
                    let model =
                        crate::engine::video_overlay::template(project, st(progress, "model"));
                    ensure!(
                        arr(model, "objects").len() <= 64,
                        "进度条角色超出预览复杂度上限"
                    );
                    self.asset(model)?;
                    for o in arr(model, "objects") {
                        self.asset(asset(project, o))?;
                    }
                }
                _ => (),
            }
        }
        Ok(())
    }

    fn speech(&mut self, name: &str) -> Result<()> {
        let side = Path::new(name).with_extension("timing.json");
        if let Some(file) = self.local(side.to_str().context("配音时间文件路径无效")?)? {
            ensure!(file.len <= MIB, "配音时间文件超出预览上限");
            return self.charge_bytes(file.len);
        }
        if let Some(file) = self.local(name)? {
            ensure!(file.len <= 8 * MIB, "配音素材超出预览上限");
            self.charge_bytes(file.len)?;
            // Without a sidecar the timeline falls back to whole-file analysis.
            // Preflight through the same streaming decoder so a highly compressed
            // file cannot trigger arbitrarily large PCM allocations later.
            let mut samples = 0_usize;
            let mut stopped = false;
            let _ = crate::media::stream_decode(&file.path, &mut |data, _| {
                samples = samples.saturating_add(data.len());
                stopped = samples > MAX_SAMPLES
                    || self.speech_samples + samples > 2 * MAX_SAMPLES
                    || self.check_time().is_err();
                ensure!(!stopped, "配音解码超出预览预算");
                Ok(())
            });
            // Decoder failure on an unsupported file is handled by the existing
            // timeline fallback. Budget exhaustion, however, must fail closed.
            ensure!(!stopped, "配音解码超出预览预算");
            self.speech_samples += samples;
        }
        Ok(())
    }

    fn charge_bytes(&mut self, bytes: u64) -> Result<()> {
        self.media_bytes += bytes;
        ensure!(
            self.media_bytes <= MAX_MEDIA_BYTES,
            "场景素材总容量超出预览上限"
        );
        Ok(())
    }

    fn picture(&mut self, name: &str) -> Result<()> {
        if name.is_empty() || self.pictures.contains(name) {
            return Ok(());
        }
        let file = self.local(name)?.context("预览所需的工程图片不存在")?;
        ensure!(file.len <= 16 * MIB, "单张图片超出预览素材大小上限");
        self.charge_bytes(file.len)?;
        let (w, h) = image::ImageReader::open(file.path)?.into_dimensions()?;
        let pixels = u64::from(w) * u64::from(h);
        ensure!(
            w <= 4096 && h <= 4096 && pixels <= 8 * MIB,
            "单张图片超出预览解码尺寸上限"
        );
        self.media_pixels += pixels;
        ensure!(
            self.media_pixels <= MAX_MEDIA_PIXELS,
            "场景图片总解码尺寸超出预览上限"
        );
        self.pictures.insert(name.to_owned());
        Ok(())
    }

    fn sprite(&mut self, name: &str, object: &V) -> Result<()> {
        if !name.to_ascii_lowercase().ends_with(".svg") {
            return self.picture(name);
        }
        // SVG sprites use the existing self-contained SVG parser, which also
        // rejects external SVG resources. Bound texture sizes before rasterizing.
        let file = self.local(name)?.context("预览所需的 SVG 素材不存在")?;
        ensure!(file.len <= 2 * MIB, "SVG 素材超出预览上限");
        let extent = (n(object, "width", 256.) * n(object, "scaleX", 1.))
            .abs()
            .max((n(object, "height", 256.) * n(object, "scaleY", 1.)).abs());
        let edge = (extent.ceil().clamp(128., 4096.) as u32).next_power_of_two();
        let key = format!("svg:{edge}:{name}");
        if self.pictures.insert(key) {
            self.charge_bytes(file.len)?;
            self.media_pixels += u64::from(edge).pow(2);
            ensure!(
                self.media_pixels <= MAX_MEDIA_PIXELS,
                "场景图片总解码尺寸超出预览上限"
            );
        }
        Ok(())
    }

    fn video(&mut self, name: &str) -> Result<()> {
        if self.videos.contains(name) {
            return Ok(());
        }
        let file = self.local(name)?.context("预览所需的工程视频不存在")?;
        ensure!(
            crate::media::video::is_supported_path(&file.path),
            "预览视频格式无效"
        );
        ensure!(self.videos.len() < 2, "场景视频数量超出预览上限");
        self.charge_bytes(file.len)?;
        self.videos.insert(name.to_owned());
        Ok(())
    }

    fn asset(&mut self, v: &V) -> Result<()> {
        if (v.is_object() || v.is_array()) && self.assets.insert(std::ptr::from_ref(v)) {
            self.visit(v, 0)?;
        }
        Ok(())
    }

    pub(super) fn frame(&mut self, project: &V, frame: &Frame) -> Result<()> {
        self.check_time()?;
        ensure!(frame.objects.len() <= MAX_OBJECTS, "场景对象超出预览上限");
        let by_id: HashMap<_, _> = frame.objects.iter().map(|o| (st(o, "id"), o)).collect();
        let mut text_pixels = 0u64;
        let mut vector_pixels = 0u64;
        let mut offscreen = 0usize;
        let mut vector_draws = 0usize;
        for o in &frame.objects {
            let kind = st(o, "type");
            if matches!(kind, "camera" | "audio" | "light") {
                continue;
            }
            // Check the asset independently of the renderer's branch/visibility
            // decisions; an effect can capture a previously occluded object.
            let a = asset(project, o);
            self.asset(a)?;
            if o["visible"] == false || o["spawned"] == false {
                continue;
            }
            let mut passes = arr(o, "_passes").len();
            let mut parent = st(o, "parentId");
            for _ in 0..frame.objects.len() {
                let Some(p) = by_id.get(parent).filter(|_| !parent.is_empty()) else {
                    break;
                };
                passes += arr(p, "_passes").len();
                parent = st(p, "parentId");
            }
            if passes != 0 || (kind == "composite" && o["compositeMode"] == "entity") {
                offscreen += (passes + 1).max(2);
                ensure!(offscreen <= 24, "场景渲染效果超出预览复杂度上限");
            }
            let material = crate::render::material(project, o);
            if !matches!(kind, "mask" | "screen_effect" | "composite")
                && material["type"] == "video"
                && !(frame.setup
                    && material["stillFrameSource"] == "custom"
                    && !st(material, "stillFrameCustomUrl").is_empty())
            {
                self.video(st(material, "url"))?;
            } else if o["aaVector"].is_object() {
                vector_draws += 1;
                ensure!(vector_draws <= 96, "单帧矢量对象超出预览上限");
                let v = &o["aaVector"];
                let w = n(v, "w", 1.).max(0.01);
                let h = n(v, "h", 1.).max(0.01);
                let limit = if kind == "mask" { 1024. } else { 2048. };
                let scale = (limit / w.max(h)).min(2.);
                vector_pixels +=
                    (w * scale).ceil().max(1.) as u64 * (h * scale).ceil().max(1.) as u64;
                ensure!(vector_pixels <= 12 * MIB, "单帧矢量纹理超出预览上限");
                let from = n(o, "_vectorFrom", 0.) as usize;
                let to = n(o, "_vectorTo", 0.) as usize;
                for (i, vector) in arr(&o["aaVector"], "frames").iter().enumerate() {
                    for style in arr(vector, "styles")
                        .iter()
                        .filter(|s| s["kind"] == "BitmapFill")
                    {
                        let fill = asset(project, style);
                        self.asset(fill)?;
                        if i == from || (i == to && n(o, "_vectorMix", 0.) > 0.) {
                            self.picture(st(fill, "url"))?;
                        }
                    }
                }
            } else if kind == "mask" && o["aaMaskGroup"].is_string() {
                self.picture(st(a, "url"))?;
            } else if kind == "text" {
                let w = n(o, "width", 1000.).clamp(1., 4096.) as u64;
                let h = n(o, "height", 150.).clamp(1., 4096.) as u64;
                text_pixels += w * h;
                ensure!(text_pixels <= 8 * MIB, "单帧文字纹理超出预览上限");
            } else if !matches!(kind, "mask" | "screen_effect" | "composite") {
                self.sprite(crate::render::source(project, o, frame), o)?;
            }
        }
        // Count generated textures across samples/pre-roll; a small output PNG
        // alone does not bound the compositor's source textures.
        self.generated_pixels += text_pixels + vector_pixels;
        ensure!(
            self.generated_pixels <= 64 * MIB,
            "场景生成纹理超出预览上限"
        );
        Ok(())
    }
}
