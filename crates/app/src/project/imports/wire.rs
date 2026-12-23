//! Transfer each compressed source once. Frames and scenes use batch-local IDs.
use super::*;
use crate::bridge::{Sink, invoke, reply};
use serde::{Deserialize, Serialize};
#[derive(Serialize, Deserialize)]
struct Catalog {
    title: String,
    notices: Vec<String>,
    items: Vec<Asset>,
    stages: Vec<Scene>,
    #[serde(default)]
    finite_plays: BTreeMap<usize, NonZeroU32>,
    #[serde(default)]
    zip_directories: Vec<ZipDirectory>,
    bytes: usize,
    pixels: usize,
    count: usize,
}
#[derive(Serialize, Deserialize)]
struct Asset {
    name: String,
    origin: String,
    checked: bool,
    layer: Option<Layer>,
    thumb: [u32; 2],
    frames: Vec<(usize, f32)>,
}
#[derive(Serialize, Deserialize)]
struct Scene {
    selected: bool,
    title: String,
    fps: f32,
    frames: u32,
    width: f32,
    height: f32,
    notes: std::collections::BTreeSet<String>,
    scene: V,
    assets: Catalog,
    #[serde(default)]
    sounds: Vec<usize>,
}
impl Batch {
    fn send(
        self,
        seen: &mut HashMap<*const Picture, usize>,
        sink: &mut Sink<'_>,
    ) -> Result<Catalog> {
        let mut items = vec![];
        for item in self.items {
            let mut frames = vec![];
            for f in item.frames {
                let id = seen.len();
                let ptr = Arc::as_ptr(&f.image);
                if let std::collections::hash_map::Entry::Vacant(slot) = seen.entry(ptr) {
                    slot.insert(id);
                    let tag = match f.image.ext {
                        "png" => 1,
                        "jpg" => 2,
                        "webp" => 3,
                        "svg" => 5,
                        "mp4" | "m4v" | "mov" | "webm" | "mkv" => {
                            sink(6, &serde_json::to_vec(&(f.image.ext, f.image.size))?)?;
                            7
                        }
                        _ => bail!("图片类型异常"),
                    };
                    sink(tag, &f.image.bytes)?;
                }
                frames.push((seen[&ptr], f.ms));
            }
            let thumb = item.thumb.dimensions().into();
            sink(4, item.thumb.as_raw())?;
            items.push(Asset {
                name: item.name,
                origin: item.origin,
                checked: item.checked,
                layer: item.layer,
                thumb,
                frames,
            });
        }
        let mut stages = vec![];
        for s in self.stages {
            let mut sounds = vec![];
            for sound in &s.sounds {
                let id = seen.len();
                let ptr = Arc::as_ptr(sound);
                if let std::collections::hash_map::Entry::Vacant(slot) = seen.entry(ptr) {
                    slot.insert(id);
                    sink(8, &sound.bytes)?;
                }
                sounds.push(seen[&ptr]);
            }
            stages.push(Scene {
                sounds,
                selected: s.selected,
                title: s.title,
                fps: s.fps,
                frames: s.frames,
                width: s.width,
                height: s.height,
                notes: s.notes,
                scene: s.scene,
                assets: s.assets.send(seen, sink)?,
            });
        }
        Ok(Catalog {
            title: self.title,
            notices: self.notices,
            items,
            stages,
            finite_plays: self.finite_plays,
            zip_directories: self.zip_directories,
            bytes: self.bytes,
            pixels: self.pixels,
            count: self.count,
        })
    }
    pub(crate) fn dispatch(op: u32, data: &[u8], sink: &mut Sink<'_>) -> Result<()> {
        use media_index::{Index, Selection};
        let batch = match op {
            0 => {
                let (paths, sequence) = serde_json::from_slice(data)?;
                Self::load_local(paths, sequence)?
            }
            1 => {
                return reply(
                    sink,
                    &Index::open(&serde_json::from_slice::<PathBuf>(data)?)?.entries,
                );
            }
            2 => {
                let req: Selection = serde_json::from_slice(data)?;
                Index::open(&req.path)?.extract(&req)?
            }
            _ => bail!("未知导入请求"),
        };
        let catalog = batch.send(&mut HashMap::new(), sink)?;
        reply(sink, &catalog)
    }
    pub fn load(paths: Vec<PathBuf>, sequence: bool) -> Result<Self> {
        Self::receive(0, &(paths, sequence))
    }
    pub(crate) fn list_media(path: &Path) -> Result<Vec<media_index::Entry>> {
        crate::bridge::request("import", 1, &path)
    }
    pub(crate) fn extract_media(req: &media_index::Selection) -> Result<Self> {
        Self::receive(2, req)
    }
    fn receive(op: u32, input: &impl Serialize) -> Result<Self> {
        let mut pics = vec![];
        let mut thumbs = vec![];
        let mut video = None;
        let mut catalog: Option<Catalog> = None;
        invoke("import", op, input, |tag, bytes| {
            match tag {
                0 => catalog = Some(serde_json::from_slice(bytes)?),
                1..=3 => {
                    let (w, h) = bitmap::dimensions(bytes)?;
                    pics.push(Arc::new(Picture {
                        size: [w, h],
                        bytes: bytes.to_vec(),
                        ext: ["png", "jpg", "webp"][tag as usize - 1],
                    }));
                }
                4 => thumbs.push(bytes.to_vec()),
                5 => pics.push(Arc::new(Picture {
                    size: svg::dimensions(bytes)?,
                    bytes: bytes.to_vec(),
                    ext: "svg",
                })),
                6 => {
                    let (ext, dims): (String, [u32; 2]) = serde_json::from_slice(bytes)?;
                    size(dims[0], dims[1])?;
                    let ext = match ext.as_str() {
                        "mp4" => "mp4",
                        "mov" => "mov",
                        "m4v" => "m4v",
                        "webm" => "webm",
                        "mkv" => "mkv",
                        _ => bail!("未知视频类型"),
                    };
                    video = Some((ext, dims));
                }
                7 => {
                    let (ext, size) = video.take().context("视频缺少描述")?;
                    pics.push(Arc::new(Picture {
                        size,
                        bytes: bytes.to_vec(),
                        ext,
                    }));
                }
                8 => pics.push(Arc::new(Picture {
                    size: [0, 0],
                    bytes: bytes.to_vec(),
                    ext: "audio",
                })),
                _ => bail!("无法识别导入器返回的数据"),
            }
            Ok(())
        })?;
        catalog
            .context("缺少素材目录")?
            .restore(&pics, &mut thumbs.into_iter())
    }
}
impl Catalog {
    fn restore(self, pics: &[Pic], thumbs: &mut impl Iterator<Item = Vec<u8>>) -> Result<Batch> {
        let mut items = vec![];
        for it in self.items {
            let mut frames = vec![];
            for (i, ms) in it.frames {
                frames.push(Frame {
                    image: pics.get(i).context("错误的素材索引")?.clone(),
                    ms,
                });
            }
            ensure!(!frames.is_empty(), "素材缺少帧");
            let [w, h] = it.thumb;
            let thumb = RgbaImage::from_raw(w, h, thumbs.next().context("缺少缩略图")?)
                .context("缩略图大小错误")?;
            items.push(Item {
                name: it.name,
                origin: it.origin,
                checked: it.checked,
                layer: it.layer,
                thumb,
                frames,
            });
        }
        let mut stages = vec![];
        for s in self.stages {
            stages.push(stage::Stage {
                selected: s.selected,
                title: s.title,
                fps: s.fps,
                frames: s.frames,
                width: s.width,
                height: s.height,
                notes: s.notes,
                scene: s.scene,
                sounds: s
                    .sounds
                    .into_iter()
                    .map(|i| {
                        pics.get(i)
                            .filter(|pic| pic.ext == "audio")
                            .cloned()
                            .context("错误的音频索引")
                    })
                    .collect::<Result<_>>()?,
                assets: s.assets.restore(pics, thumbs)?,
            });
        }
        ensure!(
            self.finite_plays.keys().all(|&i| i < items.len()),
            "循环次数的素材索引无效"
        );
        let mut members = vec![false; items.len()];
        for root in &self.zip_directories {
            let mut valid = true;
            root.visit(&mut |dir| {
                for image in &dir.images {
                    valid &= members
                        .get_mut(image.item)
                        .is_some_and(|member| !std::mem::replace(member, true));
                }
            });
            ensure!(valid, "ZIP 树的素材索引无效或重复");
        }
        Ok(Batch {
            items,
            stages,
            title: self.title,
            notices: self.notices,
            finite_plays: self.finite_plays,
            zip_directories: self.zip_directories,
            bytes: self.bytes,
            pixels: self.pixels,
            count: self.count,
        })
    }
}
