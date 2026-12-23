use super::*;
use std::borrow::Cow;
use zip::ZipArchive;

pub(super) fn library_key(name: &str) -> Cow<'_, str> {
    if name.contains('\\') {
        Cow::Owned(name.replace('\\', "/"))
    } else {
        Cow::Borrowed(name)
    }
}
pub(super) fn take(data: impl Read, budget: &mut usize) -> Result<Vec<u8>> {
    let mut v = vec![];
    data.take(*budget as u64 + 1).read_to_end(&mut v)?;
    ensure!(v.len() <= *budget, "解压总量超过 256 MiB");
    *budget -= v.len();
    Ok(v)
}
pub(super) fn path(name: &str) -> Result<()> {
    ensure!(
        !name.contains([':', '\\'])
            && !name
                .split('/')
                .any(|s| s.is_empty() || s == "." || s == ".."),
        "不安全的 XFL 路径"
    );
    Ok(())
}
pub(super) fn parse(bytes: &[u8]) -> Result<roxmltree::Document<'_>> {
    ensure!(bytes.len() <= 40 * MB, "XML 过大");
    Ok(roxmltree::Document::parse_with_options(
        std::str::from_utf8(bytes)?,
        roxmltree::ParsingOptions {
            nodes_limit: 650000,
            ..Default::default()
        },
    )?)
}
// Bound examples even when thousands of library entries are absent.
#[derive(Default)]
struct Omitted {
    count: usize,
    examples: Vec<String>,
}
impl Omitted {
    fn record(&mut self, name: &str) {
        self.count += 1;
        if self.examples.len() < 3 {
            self.examples.push(name.chars().take(80).collect());
        }
    }
}

impl Batch {
    pub(super) fn xfl(&mut self, p: &Path) -> Result<()> {
        let dir = if p.is_dir() {
            p
        } else {
            p.parent().context("找不到 XFL 目录")?
        }
        .canonicalize()?;
        let mut budget = 256 * MB;
        self.library(|name| {
            let key = library_key(name);
            path(&key)?;
            let file = dir.join(key.as_ref());
            if !file.exists() {
                return Ok(None);
            }
            let file = file.canonicalize()?;
            ensure!(file.starts_with(&dir) && file.is_file(), "XFL 路径越界");
            Ok(Some(take(fs::File::open(file)?, &mut budget)?))
        })
    }
    pub(super) fn fla(&mut self, data: &[u8]) -> Result<()> {
        ensure!(
            data.starts_with(b"PK"),
            "仅支持 ZIP 型 FLA，请用 Animate 另存为 XFL"
        );
        let mut files = std::collections::BTreeMap::new();
        if let Ok(mut zip) = ZipArchive::new(Cursor::new(data)) {
            ensure!(zip.len() <= 4096, "FLA 条目过多");
            let mut budget = 256 * MB;
            for i in 0..zip.len() {
                let f = zip.by_index(i)?;
                if f.is_dir() {
                    continue;
                }
                let name = library_key(f.name()).into_owned();
                path(&name)?;
                ensure!(
                    files.insert(name, take(f, &mut budget)?).is_none(),
                    "重复 FLA 文件"
                );
            }
        } else {
            for (name, data) in fla_data::unpack(Cursor::new(data))? {
                let name = library_key(&name).into_owned();
                if name.ends_with('/') && data.is_empty() {
                    continue;
                }
                path(&name)?;
                ensure!(files.insert(name, data).is_none(), "重复 FLA 文件");
            }
        }
        self.library(|name| {
            let key = library_key(name);
            path(&key)?;
            Ok(files.get(key.as_ref()).cloned())
        })
    }
    fn library(&mut self, mut fetch: impl FnMut(&str) -> Result<Option<Vec<u8>>>) -> Result<()> {
        let bytes = fetch("DOMDocument.xml")?.context("缺少 DOMDocument.xml")?;
        let doc = parse(&bytes)?;
        ensure!(
            doc.root_element().has_tag_name("DOMDocument"),
            "不是 XFL 文档"
        );
        let mut library = Vec::new();
        let mut aliases = HashMap::<String, Vec<String>>::new();
        let mut missing_symbols = Omitted::default();
        let mut complex = Omitted::default();
        let mut missing_images = Omitted::default();
        let mut incomplete = Omitted::default();
        let mut clips = Vec::new();
        let mut lookup = HashMap::new();
        let fps = doc
            .root_element()
            .attribute("frameRate")
            .unwrap_or("24")
            .parse::<f32>()?;
        ensure!(fps > 0. && fps <= 1000., "无效帧率");
        for inc in doc
            .descendants()
            .filter(|x| x.has_tag_name("Include"))
            .take(4097)
        {
            ensure!(library.len() + missing_symbols.count < 4096, "元件声明过多");
            let href = inc.attribute("href").context("缺少元件路径")?;
            let Some(xml) = fetch(&format!("LIBRARY/{href}"))? else {
                missing_symbols.record(href);
                continue;
            };
            library.push((href, xml));
        }
        // Retain one parsed definition per entry for both the asset index and scene lowering.
        let mut symbols = Vec::with_capacity(library.len());
        let mut nodes_left = 2_000_000usize;
        for &(href, ref xml) in &library {
            let parsed = parse(xml)?;
            nodes_left = nodes_left
                .checked_sub(parsed.descendants().count())
                .context("元件库 XML 节点总量超限")?;
            symbols.push(parsed);
            let sym = symbols.last().unwrap();

            let refs = sym
                .descendants()
                .filter_map(|t| {
                    if t.has_tag_name("BitmapFill") {
                        t.attribute("bitmapPath")
                    } else if t.has_tag_name("DOMBitmapInstance") {
                        t.attribute("libraryItemName")
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>();
            if refs.len() == 1 {
                aliases
                    .entry(library_key(refs[0]).into_owned())
                    .or_default()
                    .push(sym.root_element().attribute("name").unwrap_or(href).into());
            } else if let Some(frames) = bitmap_timeline(sym, fps) {
                clips.push((
                    sym.root_element()
                        .attribute("name")
                        .unwrap_or(href)
                        .to_owned(),
                    frames,
                ));
            } else {
                complex.record(sym.root_element().attribute("name").unwrap_or(href));
            }
        }
        let start = self.items.len();
        for bitmap in doc
            .descendants()
            .filter(|x| x.has_tag_name("DOMBitmapItem"))
        {
            let id = bitmap.attribute("name").context("位图无名称")?;
            let src = bitmap.attribute("href").unwrap_or(id);
            let pic = if let Some(data) = fetch(&format!("LIBRARY/{src}"))? {
                self.original(&data)?
            } else if let Some(key) = bitmap.attribute("bitmapDataHRef")
                && let Some(data) = fetch(&format!("bin/{key}"))?
            {
                if data.starts_with(&[255, 216]) {
                    self.original(&data)?
                } else {
                    let (w, h, pixels) = fla_data::cache(&data)?;
                    self.argb(w as u32, h as u32, pixels)?
                }
            } else {
                missing_images.record(src);
                continue;
            };
            let key = library_key(id);
            let label = if let Some(names) = aliases.get(key.as_ref()) {
                format!("{} · {id}", names.join(" / "))
            } else {
                id.to_owned()
            };
            ensure!(
                lookup.insert(key.into_owned(), pic.clone()).is_none(),
                "重名位图 {id}"
            );
            self.still(label, pic, "FLA/XFL")?;
        }
        for (name, keys) in clips {
            if let Some(frames) = keys
                .into_iter()
                .map(|(key, ms)| {
                    Some(Frame {
                        image: lookup.get(library_key(&key).as_ref())?.clone(),
                        ms,
                    })
                })
                .collect::<Option<Vec<_>>>()
            {
                self.add(name, frames, "FLA/XFL 序列")?;
            } else {
                incomplete.record(&name);
            }
        }
        let stage_start = self.stages.len();
        let note_start = self.notices.len();
        match stage::build(&doc, &symbols, &lookup, fps) {
            Ok(mut stages) => {
                stage::audio::attach(doc.root_element(), &mut stages, &mut fetch)?;
                self.stages.append(&mut stages);
            }
            Err(err) if self.items.len() > start => self
                .notices
                .push(format!("场景无法转换，仍可导入位图 · {err:#}")),
            Err(err) => return Err(err),
        }
        let count = self.items.len() - start;
        let skipped =
            missing_symbols.count + complex.count + missing_images.count + incomplete.count;
        for (reason, omitted) in [
            ("元件 XML 缺失", missing_symbols),
            ("位图文件和可用缓存均缺失", missing_images),
            ("序列引用的位图不完整", incomplete),
            ("非单一位图或简单序列，素材模式不展开", complex),
        ] {
            if omitted.count > 0 {
                self.notices.push(format!(
                    "{reason}：{} 项（示例：{}）",
                    omitted.count,
                    omitted.examples.join("、")
                ));
            }
        }
        let scenes = self.stages.len() - stage_start;
        self.notices.insert(
            note_start,
            format!(
                "FLA/XFL · {scenes} 个场景 · {} 张位图 · {} 个序列",
                lookup.len(),
                count - lookup.len()
            ),
        );
        if count == 0 && scenes == 0 {
            self.notices
                .push("该文档没有可用场景或独立位图。请核对 LIBRARY 与 bin 目录。".into());
            return Ok(());
        }
        let notice = if count == 0 && self.stages.len() > stage_start {
            format!(
                "没有可单独导入的位图；请选择「导入为新场景」保留矢量与元件层级（位图模式未列出 {skipped} 项）。"
            )
        } else {
            format!(
                "Animate 位图库 {count} 项，素材模式未列出 {skipped} 个缺失资源或复合元件。可切换至新场景模式保留层级。"
            )
        };
        self.notices.push(notice);
        Ok(())
    }
}
pub(super) fn bitmap_timeline(
    sym: &roxmltree::Document<'_>,
    fps: f32,
) -> Option<Vec<(String, f32)>> {
    if sym
        .descendants()
        .filter(|n| n.has_tag_name("DOMLayer"))
        .count()
        != 1
    {
        return None;
    }
    let mut frames = vec![];
    let mut end = 0u32;
    for frame in sym.descendants().filter(|n| n.has_tag_name("DOMFrame")) {
        if frame
            .attribute("index")
            .unwrap_or("0")
            .parse::<u32>()
            .ok()?
            != end
            || frame.has_attribute("tweenType")
        {
            return None;
        }
        let duration = frame
            .attribute("duration")
            .unwrap_or("1")
            .parse::<u32>()
            .ok()?;
        if duration == 0 || frames.len() >= MAX_FRAMES {
            return None;
        }
        end = end.checked_add(duration)?;
        let mut items = frame
            .children()
            .find(|n| n.has_tag_name("elements"))?
            .children()
            .filter(|n| n.is_element());
        let item = items.next()?;
        if items.next().is_some() || !item.has_tag_name("DOMBitmapInstance") {
            return None;
        }
        frames.push((
            item.attribute("libraryItemName")?.to_owned(),
            duration as f32 * 1000. / fps,
        ));
    }
    (frames.len() > 1).then_some(frames)
}
