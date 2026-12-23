//! Decoders only build an in-memory catalog. No input path is used as an output path.
mod animate;
mod atlas;
mod bitmap;
mod fla_data;
mod lottie;
pub(crate) mod media_index;
mod psd;
mod stage;
pub(crate) mod svg;
mod swf;
#[cfg(test)]
mod tests;
mod wire;
mod zip_images;
use crate::{
    document::{Document, push},
    editor::{now, uid},
    timeline::st,
};
use anyhow::{Context, Result, bail, ensure};
use image::RgbaImage;
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{Cursor, Read, Write},
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::Arc,
};
pub(crate) use zip_images::ZipDirectory;
const MB: usize = 1024 * 1024;
const MAX_FRAMES: usize = 4096;
pub struct Picture {
    pub size: [u32; 2],
    bytes: Vec<u8>,
    ext: &'static str,
}
type Pic = Arc<Picture>;
#[derive(Clone)]
struct Frame {
    image: Pic,
    ms: f32,
}
pub struct Item {
    pub name: String,
    pub thumb: RgbaImage,
    frames: Vec<Frame>,
    pub checked: bool,
    layer: Option<Layer>,
    pub origin: String,
}
#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct Folder {
    index: usize,
    name: String,
    alpha: f32,
    visible: bool,
    blend: String,
}
#[derive(serde::Serialize, serde::Deserialize)]
struct Layer {
    #[serde(default)]
    folders: Vec<Folder>,
    document: usize,
    title: String,
    center: [f32; 2],
    alpha: f32,
    visible: bool,
    blend: String,
}
impl Item {
    pub fn len(&self) -> usize {
        self.frames.len()
    }
    pub(crate) fn frame_thumbs(&self) -> Result<Vec<RgbaImage>> {
        self.frames
            .iter()
            .map(|frame| {
                Ok(image::load_from_memory(&frame.image.bytes)?
                    .thumbnail(96, 96)
                    .into_rgba8())
            })
            .collect()
    }
    pub fn first(&self) -> &Picture {
        &self.frames[0].image
    }
    pub fn duration(&self) -> f32 {
        self.frames.iter().map(|f| f.ms).sum()
    }
}
#[derive(Default)]
pub struct Batch {
    pub stages: Vec<stage::Stage>,
    pub items: Vec<Item>,
    pub notices: Vec<String>,
    pub title: String,
    pub(crate) zip_directories: Vec<ZipDirectory>,
    // Catalog metadata is indexed by the stable order of Batch::items.
    pub(crate) finite_plays: BTreeMap<usize, NonZeroU32>,
    bytes: usize,
    pixels: usize,
    count: usize,
}
fn size(w: u32, h: u32) -> Result<usize> {
    ensure!(
        w > 0
            && h > 0
            && w <= 16384
            && h <= 16384
            && u64::from(w) * u64::from(h) <= 32 * 1024 * 1024,
        "图片尺寸超限 {w}×{h}"
    );
    Ok((w * h) as usize)
}
fn read_file(path: &Path) -> Result<Vec<u8>> {
    let mut v = Vec::new();
    fs::File::open(path)?
        .take((256 * MB + 1) as u64)
        .read_to_end(&mut v)?;
    ensure!(v.len() <= 256 * MB, "源文件超过 256 MiB");
    Ok(v)
}
fn ext(p: &Path) -> String {
    p.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
}
fn stem(p: &Path) -> String {
    p.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
fn inflate(data: &[u8], len: usize) -> Result<Vec<u8>> {
    ensure!(len <= 128 * MB, "解压尺寸超限");
    let mut v = vec![];
    flate2::read::ZlibDecoder::new(data)
        .take(len as u64 + 1)
        .read_to_end(&mut v)?;
    ensure!(v.len() == len, "解压长度错误");
    Ok(v)
}
impl Batch {
    fn picture(&mut self, w: u32, h: u32, bytes: Vec<u8>, ext: &'static str) -> Result<Pic> {
        self.pixels += size(w, h)?;
        self.bytes += bytes.len();
        ensure!(
            self.pixels <= 256 * MB && self.bytes <= 384 * MB,
            "素材批次过大，请分批导入"
        );
        Ok(Arc::new(Picture {
            size: [w, h],
            bytes,
            ext,
        }))
    }
    fn argb(&mut self, w: u32, h: u32, mut pixels: Vec<u8>) -> Result<Pic> {
        for px in pixels.chunks_exact_mut(4) {
            let a = u32::from(px[0]);
            px.rotate_left(1);
            if a > 0 && a < 255 {
                for v in &mut px[..3] {
                    *v = ((u32::from(*v) * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        self.png(RgbaImage::from_raw(w, h, pixels).context("无效位图")?)
    }
    fn png(&mut self, img: RgbaImage) -> Result<Pic> {
        let mut v = Cursor::new(Vec::new());
        img.write_to(&mut v, image::ImageFormat::Png)?;
        self.picture(img.width(), img.height(), v.into_inner(), "png")
    }
    fn still(&mut self, name: String, pic: Pic, origin: &str) -> Result<()> {
        self.add(
            name,
            vec![Frame {
                image: pic,
                ms: 100.,
            }],
            origin,
        )
    }
    fn add(&mut self, name: String, frames: Vec<Frame>, origin: &str) -> Result<()> {
        self.count += frames.len();
        ensure!(
            self.count <= MAX_FRAMES && !frames.is_empty(),
            "帧为空或总帧数超过 4096"
        );
        let thumb = image::load_from_memory(&frames[0].image.bytes)?
            .thumbnail(96, 96)
            .into_rgba8();
        self.items.push(Item {
            name,
            thumb,
            frames,
            origin: origin.to_owned(),
            checked: true,
            layer: None,
        });
        Ok(())
    }
    fn load_local(mut paths: Vec<PathBuf>, sequence: bool) -> Result<Self> {
        ensure!(
            !paths.is_empty() && paths.len() <= MAX_FRAMES,
            "请选择 1–4096 个文件"
        );
        let mut b = Self {
            title: stem(&paths[0]),
            ..Self::default()
        };
        if sequence {
            paths.sort_by_cached_key(|p| bitmap::natural(p));
            b.title = stem(&paths[0]);
            let mut frames = vec![];
            for path in paths {
                let img = b.original(&read_file(&path)?)?;
                frames.push(Frame {
                    image: img,
                    ms: 100.,
                });
            }
            b.add(stem_sequence(&b.title), frames, "PNG 序列")?;
        } else {
            for p in paths {
                b.input(&p).with_context(|| p.display().to_string())?;
            }
        }
        ensure!(
            !b.items.is_empty() || !b.stages.is_empty(),
            "没有可用的位图或图层"
        );
        Ok(b)
    }
    fn input(&mut self, p: &Path) -> Result<()> {
        if p.is_dir()
            || ext(p) == "xfl"
            || p.file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("DOMDocument.xml"))
        {
            return self.xfl(p);
        }
        let name = stem(p);
        if crate::media::video::is_supported_path(p) {
            ensure!(self.count < MAX_FRAMES, "批次帧数超限");
            let extension = match ext(p).as_str() {
                "mp4" => "mp4",
                "mov" => "mov",
                "m4v" => "m4v",
                "webm" => "webm",
                "mkv" => "mkv",
                _ => bail!("未知视频格式"),
            };
            let bytes = read_file(p)?;
            let info = crate::media::video::probe(p)?;
            let image = self.picture(info.size[0], info.size[1], bytes, extension)?;
            self.count += 1;
            self.items.push(Item {
                name,
                thumb: info.poster,
                frames: vec![Frame {
                    image,
                    ms: info.duration_ms as f32,
                }],
                checked: true,
                layer: None,
                origin: if info.has_alpha {
                    "透明视频"
                } else {
                    "视频"
                }
                .into(),
            });
            self.notices
                .push("视频可作为道具或背景。选中视频后，在属性 → 内容中剪辑并开启原声。".into());
            return Ok(());
        }
        let bytes = read_file(p)?;
        match ext(p).as_str() {
            "zip" => self.zip_images(name, bytes),
            "fla" => self.fla(&bytes),
            "swf" => self.swf(name, &bytes),
            "psd" => self.psd(name, &bytes),
            "svg" => self.svg(name, &bytes),
            "json" => self.json_asset(p, &bytes),
            "lottie" => self.dot_lottie(name, &bytes),
            _ => self.bitmap(name, &bytes),
        }
    }
    pub(crate) fn total_plays(&self, index: usize) -> Option<NonZeroU32> {
        self.finite_plays.get(&index).copied()
    }
    pub fn layered(&self) -> bool {
        self.items.iter().any(|i| i.layer.is_some())
    }
    pub fn commit(
        &self,
        doc: &mut Document,
        kind: &str,
        place: bool,
        seq_fps: f32,
    ) -> Result<usize> {
        ensure!(
            matches!(kind, "prop" | "background" | "expression")
                && !doc.scene().is_null()
                && (1.0..=120.).contains(&seq_fps),
            "素材类别、帧率或场景无效"
        );
        let chosen = self.selected_items();
        ensure!(!chosen.is_empty(), "未选择素材");
        let root = doc.root().canonicalize()?;
        let assets = root.join("assets");
        fs::create_dir_all(&assets)?;
        ensure!(assets.canonicalize()?.starts_with(&root), "目录越界");
        let staging = tempfile::tempdir_in(&assets)?;
        let mut urls = HashMap::new();
        let mut prepared = vec![];
        for item in &chosen {
            let mut frames = vec![];
            let fixed_rate = matches!(item.origin, "PNG 序列" | zip_images::ZIP_SEQUENCE);
            let fps = if fixed_rate {
                seq_fps
            } else {
                1000. * item.frames.len() as f32 / item.frames.iter().map(|f| f.ms).sum::<f32>()
            };
            for f in item.frames.iter() {
                let pic = &f.image;
                let key = Arc::as_ptr(pic);
                if let std::collections::hash_map::Entry::Vacant(slot) = urls.entry(key) {
                    let hash = format!("{:x}", Sha256::digest(&pic.bytes));
                    let file = format!("{hash}.{}", pic.ext);
                    let dest = assets.join(&file);
                    if dest.exists() {
                        ensure!(
                            dest.canonicalize()?.starts_with(&root)
                                && fs::metadata(&dest)?.len() == pic.bytes.len() as u64
                                && fs::read(&dest)? == pic.bytes,
                            "已有素材文件被修改"
                        );
                    } else if !staging.path().join(&file).exists() {
                        fs::File::create_new(staging.path().join(&file))?.write_all(&pic.bytes)?;
                    }
                    slot.insert(format!("assets/{file}"));
                }
                let mut frame = json!({"id":uid(),"url":urls[&key]});
                if !fixed_rate && item.frames.len() > 1 {
                    frame["aaDurationMs"] = json!(f.ms);
                }
                frames.push(frame);
            }
            let id = uid();
            let animated = frames.len() > 1;
            let mut a = json!({"name":item.name,"id":id,"createdAt":now(),"tags":[],"aaSource":item.origin,"aaSize":item.frames[0].image.size});
            if matches!(
                item.frames[0].image.ext,
                "mp4" | "m4v" | "mov" | "webm" | "mkv"
            ) {
                ensure!(
                    kind != "expression",
                    "视频不能作为表情导入，请选择道具或背景"
                );
                a["type"] = json!("video");
                a["url"] = frames[0]["url"].clone();
                a["loop"] = json!(false);
                a["durationMs"] = json!(item.frames[0].ms);
                if let Some(thumb) = item.thumb {
                    let mut png = std::io::Cursor::new(Vec::new());
                    thumb.write_to(&mut png, image::ImageFormat::Png)?;
                    let bytes = png.into_inner();
                    let file = format!("{:x}.png", Sha256::digest(&bytes));
                    let dest = assets.join(&file);
                    if dest.exists() {
                        ensure!(
                            dest.canonicalize()?.starts_with(&root)
                                && fs::metadata(&dest)?.len() == bytes.len() as u64
                                && fs::read(&dest)? == bytes,
                            "视频缩略图文件已被修改"
                        );
                    } else if !staging.path().join(&file).exists() {
                        fs::File::create_new(staging.path().join(&file))?.write_all(&bytes)?;
                    }
                    a["stillFrameCustomUrl"] = json!(format!("assets/{file}"));
                }
            } else if kind == "expression" {
                a["defaultFrame"] = frames[0].clone();
                a["speakingFps"] = json!(fps);
                a["speakingLoop"] = json!(true);
                a["anchor"] = json!({"x":0.5,"y":0.5});
                a["speakingFrames"] = if animated { json!(frames) } else { json!([]) };
            } else {
                a["type"] = json!(if animated { "animation" } else { "static" });
                a["url"] = frames[0]["url"].clone();
                if animated {
                    a["frames"] = json!(frames);
                    a["fps"] = json!(fps);
                    a["loop"] = json!(true);
                }
            }
            if animated && let Some(plays) = item.total_plays {
                a["aaLoopCount"] = json!(plays);
            }
            if a["frames"][0]["aaDurationMs"].is_number()
                || a["speakingFrames"][0]["aaDurationMs"].is_number()
            {
                a["aaBaseFps"] = json!(fps);
            }
            prepared.push(a);
        }
        // Publish only verified content. A write failure leaves the project untouched.
        let mut published = vec![];
        for entry in fs::read_dir(staging.path())? {
            let entry = entry?;
            let dest = assets.join(entry.file_name());
            // Removable drives may not support hard links.
            let result = fs::hard_link(entry.path(), &dest).or_else(|_| {
                let mut src = fs::File::open(entry.path())?;
                let mut out = fs::File::create_new(&dest)?;
                if let Err(err) = std::io::copy(&mut src, &mut out) {
                    drop(out);
                    let _ = fs::remove_file(&dest);
                    return Err(err);
                }
                Ok(())
            });
            if let Err(e) = result {
                for path in published {
                    let _ = fs::remove_file(path);
                }
                return Err(e.into());
            }
            published.push(dest);
        }
        let mut groups = std::collections::BTreeMap::new();
        for (item, a) in chosen.iter().zip(prepared) {
            let mut o = doc.make(kind, item.name);
            o["refId"] = a["id"].clone();
            fit(&mut o, &a);
            if a["type"] == "video" {
                crate::timeline::VideoClip::read(&o, &a).write(&mut o);
            }
            match kind {
                "expression" => {
                    let id = st(&a, "id").to_owned();
                    doc.p["expressions"][id] = a;
                }
                "background" => push(&mut doc.p["assets"], "backgrounds", a),
                _ => push(&mut doc.p["assets"], "props", a),
            }
            if place {
                if let Some(l) = item.layer {
                    let (children, indices) = groups.entry(l.document).or_insert_with(|| {
                        (
                            vec![doc.make("composite", &l.title)],
                            HashMap::<usize, usize>::new(),
                        )
                    });
                    let mut parent = 0;
                    for folder in &l.folders {
                        parent = *indices.entry(folder.index).or_insert_with(|| {
                            let mut node = doc.make("composite", &folder.name);
                            node["x"] = json!(0);
                            node["y"] = json!(0);
                            node["visible"] = json!(folder.visible);
                            node["alpha"] = json!(folder.alpha);
                            if folder.blend == "passThrough" {
                                node["compositeMode"] = json!("union");
                                node["blendMode"] = json!("normal");
                            } else {
                                node["blendMode"] = json!(folder.blend);
                            }
                            attach(&mut children[parent], &mut node);
                            children.push(node);
                            children.len() - 1
                        });
                    }
                    let [w, h] = item.frames[0].image.size;
                    o["width"] = json!(w);
                    o["height"] = json!(h);
                    o["x"] = json!(l.center[0]);
                    o["y"] = json!(l.center[1]);
                    o["visible"] = json!(l.visible);
                    o["alpha"] = json!(l.alpha);
                    o["blendMode"] = json!(l.blend);
                    attach(&mut children[parent], &mut o);
                    children.push(o);
                } else {
                    doc.insert(o);
                }
            }
        }
        for (nodes, _) in groups.into_values() {
            let mut children = nodes.into_iter();
            doc.insert(children.next().unwrap());
            for o in children {
                push(&mut doc.scene_mut()["setup"], "objects", o);
            }
        }
        Ok(chosen.len())
    }
}
fn attach(group: &mut V, child: &mut V) {
    child["parentId"] = group["id"].clone();
    child["zIndex"] = json!(group["childIds"].as_array().map_or(0, Vec::len) + 1);
    for key in ["childIds", "renderChain"] {
        push(group, key, child["id"].clone());
    }
}
fn stem_sequence(s: &str) -> String {
    let trimmed = s.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_' || c == '-');
    if trimmed.is_empty() {
        "PNG 序列".into()
    } else {
        trimmed.into()
    }
}
pub fn fit(o: &mut V, a: &V) {
    if let (Some(w), Some(h)) = (a["aaSize"][0].as_f64(), a["aaSize"][1].as_f64())
        && w > 0.
        && h > 0.
    {
        let scale = if o["type"] == "background" {
            (1456. / w).max(819. / h)
        } else {
            (540. / w.max(h)).min(1.)
        };
        o["width"] = json!(w * scale);
        o["height"] = json!(h * scale);
    }
}
