//! Read-only media index. No stage expansion, no extraction to archive-supplied paths.
use super::*;
use serde::{Deserialize, Serialize};
use std::io::{Seek, SeekFrom};
use zip::ZipArchive;
const MAX_SOURCE: u64 = 1536 * 1024 * 1024;
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub(crate) struct Entry {
    pub name: String,
    pub count: usize,
    pub sequence: bool,
    #[serde(default)]
    pub symbol: bool,
}
#[derive(Serialize, Deserialize)]
pub(crate) struct Selection {
    #[serde(default)]
    pub partial: bool,
    pub path: PathBuf,
    pub index: usize,
    pub entry: Entry,
    pub start: usize,
    pub end: usize,
}
// The temporary file stays alive for the entire selection dialog, including the worker read.
pub(crate) struct Source {
    pub path: PathBuf,
    _copy: Option<tempfile::TempPath>,
}
impl Source {
    pub fn open(path: PathBuf) -> Result<Self> {
        ensure!(
            fs::metadata(&path)?.len() <= MAX_SOURCE,
            "分段读取支持最大 1.5 GiB 文件"
        );
        if ext(&path) == "zip" {
            let mut z = ZipArchive::new(fs::File::open(&path)?)?;
            ensure!(z.len() <= 8192, "ZIP 条目过多");
            let mut selected = None;
            for i in 0..z.len() {
                let f = z.by_index_raw(i)?;
                if f.is_file() && f.name().to_ascii_lowercase().ends_with(".fla") {
                    ensure!(selected.is_none(), "包含多个 FLA，请先选择其中一个解压");
                    selected = Some(i);
                }
            }
            if let Some(i) = selected {
                let f = z.by_index(i)?;
                let len = f.size();
                ensure!(len <= MAX_SOURCE, "内部 FLA 超过 1.5 GiB");
                let mut temp = tempfile::Builder::new().suffix(".fla").tempfile()?;
                ensure!(
                    std::io::copy(&mut f.take(len + 1), &mut temp)? == len,
                    "内部 FLA 长度错误"
                );
                temp.flush()?;
                let handle = temp.into_temp_path();
                return Ok(Self {
                    path: handle.to_path_buf(),
                    _copy: Some(handle),
                });
            }
        }
        Ok(Self { path, _copy: None })
    }
}
// Animate archives can have a malformed central directory. Scan local records
// without inflating media, then let the ZIP reader verify only requested payloads.
struct Archive {
    file: fs::File,
    offsets: HashMap<String, u64>,
    left: usize,
}
impl Archive {
    fn scan(mut file: fs::File) -> Result<Self> {
        let len = file.metadata()?.len();
        let mut offsets = HashMap::new();
        let mut pos = 0u64;
        for _ in 0..=8192 {
            file.seek(SeekFrom::Start(pos))?;
            let mut h = [0u8; 30];
            file.read_exact(&mut h)?;
            if &h[..4] == b"PK\x01\x02" {
                return Ok(Self {
                    file,
                    offsets,
                    left: 256 * MB,
                });
            }
            ensure!(
                &h[..4] == b"PK\x03\x04" && h[6] & 9 == 0,
                "分段模式不支持该 FLA 压缩结构"
            );
            let size = u32::from_le_bytes(h[18..22].try_into()?) as u64;
            let names = u16::from_le_bytes([h[26], h[27]]) as usize;
            ensure!(names <= 4096, "FLA 路径过长");
            let mut name = vec![0; names];
            file.read_exact(&mut name)?;
            let name = animate::library_key(std::str::from_utf8(&name)?).into_owned();
            if !name.ends_with('/') && name != "mimetype" {
                animate::path(&name)?;
                ensure!(offsets.insert(name, pos).is_none(), "FLA 条目重复");
            }
            pos += 30 + names as u64 + u16::from_le_bytes([h[28], h[29]]) as u64 + size;
            ensure!(pos <= len, "FLA 数据不完整");
        }
        bail!("FLA 条目过多")
    }
    fn get(&mut self, key: &str) -> Result<Vec<u8>> {
        let offset = self
            .offsets
            .get(key)
            .with_context(|| format!("缺少资源：{key}"))?;
        self.file.seek(SeekFrom::Start(*offset))?;
        let mut entry = zip::read::read_zipfile_from_stream(&mut self.file)?.context("无效条目")?;
        let size = entry.size();
        ensure!(size <= self.left as u64, "所选数据过大，请缩短范围");
        let mut bytes = vec![];
        entry.by_ref().take(size + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 == size, "条目长度错误");
        self.left -= bytes.len();
        Ok(bytes)
    }
}
enum Media {
    Fla(Archive),
    Images(ZipArchive<fs::File>),
}
struct Image {
    name: String,
    key: String,
    cache: Option<String>,
    slot: usize,
}
pub(super) struct Index {
    source: Media,
    symbols: HashMap<String, String>,
    images: Vec<Image>,
    sequences: Vec<Vec<(usize, f32)>>,
    pub entries: Vec<Entry>,
}
impl Index {
    pub fn open(path: &Path) -> Result<Self> {
        let file = fs::File::open(path)?;
        ensure!(file.metadata()?.len() <= MAX_SOURCE, "文件超过 1.5 GiB");
        let mut symbols = HashMap::new();
        let mut library = vec![];
        let mut images = vec![];
        let mut sequences = vec![];
        let mut entries = vec![];
        let source = match ext(path).as_str() {
            "zip" => {
                let mut z = ZipArchive::new(file)?;
                ensure!(z.len() <= 8192, "ZIP 条目过多");
                for i in 0..z.len() {
                    let f = z.by_index_raw(i)?;
                    let name = std::str::from_utf8(f.name_raw())
                        .map(str::to_owned)
                        .unwrap_or_else(|_| encoding_rs::GBK.decode(f.name_raw()).0.into_owned());
                    if f.is_file()
                        && matches!(
                            ext(Path::new(&name)).as_str(),
                            "png" | "jpg" | "jpeg" | "webp"
                        )
                        && !name.contains("__MACOSX/")
                    {
                        images.push(Image {
                            name,
                            key: String::new(),
                            cache: None,
                            slot: i,
                        });
                    }
                }
                Media::Images(z)
            }
            "fla" => {
                let mut z = Archive::scan(file)?;
                let xml = z.get("DOMDocument.xml")?;
                let doc = animate::parse(&xml)?;
                let fps = doc
                    .root_element()
                    .attribute("frameRate")
                    .unwrap_or("24")
                    .parse::<f32>()?;
                ensure!((1.0..=1000.).contains(&fps), "帧率不合法");
                let mut ids = HashMap::new();
                for b in doc
                    .descendants()
                    .filter(|n| n.has_tag_name("DOMBitmapItem"))
                {
                    let name = animate::library_key(b.attribute("name").context("位图无名称")?)
                        .into_owned();
                    ensure!(
                        images.len() < 8192 && ids.insert(name.clone(), images.len()).is_none(),
                        "位图过多或重名"
                    );
                    let key = format!(
                        "LIBRARY/{}",
                        animate::library_key(b.attribute("href").unwrap_or(&name))
                    );
                    images.push(Image {
                        name,
                        key,
                        cache: b.attribute("bitmapDataHRef").map(|x| format!("bin/{x}")),
                        slot: 0,
                    });
                }

                for (idx, inc) in doc
                    .descendants()
                    .filter(|n| n.has_tag_name("Include"))
                    .enumerate()
                {
                    ensure!(idx < 4096, "元件声明过多");
                    let key = format!(
                        "LIBRARY/{}",
                        animate::library_key(inc.attribute("href").context("元件缺少路径")?)
                    );
                    if !z.offsets.contains_key(&key) {
                        continue;
                    }
                    let xml = z.get(&key)?;
                    let sym = animate::parse(&xml)?;
                    if let Some(name) = sym.root_element().attribute("name")
                        && let Some(t) = sym.descendants().find(|n| n.has_tag_name("DOMTimeline"))
                    {
                        let name = animate::library_key(name).into_owned();
                        ensure!(
                            symbols.insert(name.clone(), key.clone()).is_none(),
                            "重名元件：{name}"
                        );
                        library.push(Entry {
                            name,
                            count: stage::extent(t) as usize,
                            sequence: false,
                            symbol: true,
                        });
                    }
                    if let Some(frames) = animate::bitmap_timeline(&sym, fps)
                        && let Some(list) = frames
                            .into_iter()
                            .map(|(id, ms)| {
                                Some((*ids.get(animate::library_key(&id).as_ref())?, ms))
                            })
                            .collect::<Option<Vec<_>>>()
                    {
                        entries.push(Entry {
                            name: sym.root_element().attribute("name").unwrap_or(&key).into(),
                            count: list.len(),
                            sequence: true,
                            symbol: false,
                        });
                        sequences.push(list);
                    }
                }
                Media::Fla(z)
            }
            _ => bail!("请选择 FLA 或 ZIP"),
        };
        if !images.is_empty() {
            entries.push(Entry {
                name: "独立图片（源文件顺序）".into(),
                count: images.len(),
                sequence: false,
                symbol: false,
            });
        }
        entries.extend(library);
        ensure!(!entries.is_empty(), "没有可用元件或图片");
        Ok(Self {
            source,
            symbols,
            images,
            sequences,
            entries,
        })
    }
    pub fn extract(mut self, req: &Selection) -> Result<Batch> {
        ensure!(
            self.entries.get(req.index) == Some(&req.entry),
            "素材索引已变化，请重新打开"
        );
        ensure!(
            req.start < req.end && req.end <= req.entry.count && req.end - req.start <= MAX_FRAMES,
            "选择范围无效"
        );
        let mut b = Batch {
            title: req.entry.name.clone(),
            ..Default::default()
        };
        if req.entry.symbol {
            return self.symbol(req, b);
        }
        let mut frames = vec![];
        let mut seen = HashMap::new();
        let mut left = 256 * MB;
        for i in req.start..req.end {
            let (id, ms) = if req.entry.sequence {
                self.sequences[req.index][i]
            } else {
                (i, 100.)
            };
            let image = &self.images[id];
            let pic = if let Some(pic) = seen.get(&id) {
                Arc::clone(pic)
            } else {
                let p = match &mut self.source {
                    Media::Images(z) => {
                        let f = z.by_index(image.slot)?;
                        ensure!(f.size() <= left as u64, "所选图片过大，请缩短范围");
                        b.original(&animate::take(f, &mut left)?)?
                    }
                    Media::Fla(z) => picture(z, image, &mut b)?,
                };
                seen.insert(id, p.clone());
                p
            };
            if req.entry.sequence {
                frames.push(Frame { image: pic, ms });
            } else {
                b.still(image.name.clone(), pic, "独立图片")?;
            }
        }
        if req.entry.sequence {
            b.add(
                format!("{} [{}–{}]", req.entry.name, req.start + 1, req.end),
                frames,
                "FLA/XFL 序列",
            )?;
        }
        b.notices
            .push("仅提取源图片，保留序列时长，不包含舞台变换或滤镜。".into());
        Ok(b)
    }

    fn symbol(&mut self, req: &Selection, mut b: Batch) -> Result<Batch> {
        let Media::Fla(z) = &mut self.source else {
            bail!("需要 FLA 文件")
        };
        let original = z.get("DOMDocument.xml")?;
        let source = animate::parse(&original)?;
        let root = source.root_element();
        let number = |key: &str, default: f32| {
            root.attribute(key)
                .and_then(|v| v.parse::<f32>().ok())
                .unwrap_or(default)
        };
        let (w, h, fps) = (
            number("width", 550.),
            number("height", 400.),
            number("frameRate", 24.),
        );
        let window = (req.partial && (req.start != 0 || req.end != req.entry.count))
            .then_some((req.start as u32, req.end as u32));
        let mut pending = vec![req.entry.name.clone()];
        let mut definitions = BTreeMap::new();
        let mut needed = std::collections::HashSet::new();
        let mut nodes = 2_000_000usize;
        while let Some(name) = pending.pop() {
            if definitions.contains_key(&name) {
                continue;
            }
            let Some(key) = self.symbols.get(&name) else {
                continue;
            };
            let bytes = z.get(key)?;
            let xml = animate::parse(&bytes)?;
            nodes = nodes
                .checked_sub(xml.descendants().count())
                .context("元件依赖节点过多")?;
            let roots = if name == req.entry.name
                && let Some((start, end)) = window
            {
                let t = xml
                    .descendants()
                    .find(|x| x.has_tag_name("DOMTimeline"))
                    .context("元件缺少时间轴")?;
                stage::selected_elements(t, start, end)?
            } else {
                vec![xml.root_element()]
            };
            for n in roots.into_iter().flat_map(|x| x.descendants()) {
                if n.has_tag_name("DOMSymbolInstance")
                    && let Some(id) = n.attribute("libraryItemName")
                {
                    pending.push(animate::library_key(id).into_owned());
                }
                if let Some(id) = if n.has_tag_name("BitmapFill") {
                    n.attribute("bitmapPath")
                } else if n.has_tag_name("DOMBitmapInstance") {
                    n.attribute("libraryItemName")
                } else {
                    None
                } {
                    needed.insert(animate::library_key(id).into_owned());
                }
            }
            definitions.insert(name, bytes);
        }
        let lib = definitions
            .values()
            .map(|v| animate::parse(v))
            .collect::<Result<Vec<_>>>()?;
        let mut lookup = HashMap::new();
        for image in &self.images {
            if needed.contains(&image.name) {
                lookup.insert(image.name.clone(), picture(z, image, &mut b)?);
            }
        }
        let name = req
            .entry
            .name
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('"', "&quot;");
        let duration = req.end - req.start;
        let first = req.start;
        let mode = if duration == 1 {
            "single frame"
        } else {
            "play once"
        };
        let text = format!(
            r#"<DOMDocument width="{w}" height="{h}" frameRate="{fps}"><timelines><DOMTimeline name="{name}"><layers><DOMLayer><frames><DOMFrame index="0" duration="{duration}"><elements><DOMSymbolInstance libraryItemName="{name}" firstFrame="{first}" loop="{mode}"><matrix><Matrix tx="{}" ty="{}"/></matrix></DOMSymbolInstance></elements></DOMFrame></frames></DOMLayer></layers></DOMTimeline></timelines></DOMDocument>"#,
            w / 2.,
            h / 2.
        );
        let doc = animate::parse(text.as_bytes())?;
        b.stages = stage::build_window(&doc, &lib, &lookup, fps, window)?;
        if window.is_some() {
            for stage in &mut b.stages {
                stage
                    .notes
                    .insert("仅展开与所选区间相交的动作，其他身位需从源文件重新导入。".into());
            }
        }
        ensure!(!b.stages.is_empty(), "元件没有可转换的内容");
        b.notices.push(format!(
            "元件第 {}–{} 帧 · 注册点置于舞台中心，保留内部时间轴，不包含原舞台变换与声音。",
            first + 1,
            req.end
        ));
        Ok(b)
    }
}
fn picture(z: &mut Archive, image: &Image, b: &mut Batch) -> Result<Pic> {
    Ok(if z.offsets.contains_key(&image.key) {
        b.original(&z.get(&image.key)?)?
    } else {
        let data = z.get(image.cache.as_deref().context("缺少位图缓存")?)?;
        if data.starts_with(&[255, 216]) {
            b.original(&data)?
        } else {
            let (w, h, pixels) = fla_data::cache(&data)?;
            b.argb(w as u32, h as u32, pixels)?
        }
    })
}
