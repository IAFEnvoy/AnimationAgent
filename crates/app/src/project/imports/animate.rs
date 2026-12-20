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
fn take(data: impl Read, budget: &mut usize) -> Result<Vec<u8>> {
    let mut v = vec![];
    data.take(*budget as u64 + 1).read_to_end(&mut v)?;
    ensure!(v.len() <= *budget, "解压总量超过 256 MiB");
    *budget -= v.len();
    Ok(v)
}
fn path(name: &str) -> Result<()> {
    ensure!(
        !name.contains([':', '\\'])
            && !name
                .split('/')
                .any(|s| s.is_empty() || s == "." || s == ".."),
        "不安全的 XFL 路径"
    );
    Ok(())
}
fn parse(bytes: &[u8]) -> Result<roxmltree::Document<'_>> {
    ensure!(bytes.len() <= 16 * MB, "XML 过大");
    Ok(roxmltree::Document::parse_with_options(
        std::str::from_utf8(bytes)?,
        roxmltree::ParsingOptions {
            nodes_limit: 200000,
            ..Default::default()
        },
    )?)
}
impl Batch {
    pub(super) fn archive(&mut self, data: Vec<u8>) -> Result<()> {
        let mut archive = ZipArchive::new(Cursor::new(data))?;
        ensure!(archive.len() <= 8192, "ZIP 条目过多");
        let mut budget = 256 * MB;
        let mut swfs = 0;
        for i in 0..archive.len() {
            let file = archive.by_index(i)?;
            let raw = file.name_raw();
            let decoded = std::str::from_utf8(raw)
                .map(std::borrow::Cow::Borrowed)
                .unwrap_or_else(|_| encoding_rs::GBK.decode(raw).0);
            let p = Path::new(decoded.as_ref());
            let name = stem(p);
            match ext(p).as_str() {
                "fla" => self.fla(&take(file, &mut budget)?)?,
                "swf" => {
                    let v = take(file, &mut budget)?;
                    self.swf(name.clone(), &v).with_context(|| name)?;
                    swfs += 1;
                }
                _ => {}
            }
        }
        self.notices.push(format!(
            "ZIP 只读取 FLA 和 SWF（{swfs} 段），跳过散图及其他文件。"
        ));
        Ok(())
    }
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
        let mut skipped = 0;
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
            let href = inc.attribute("href").context("缺少元件路径")?;
            let Some(xml) = fetch(&format!("LIBRARY/{href}"))? else {
                skipped += 1;
                continue;
            };
            let sym = parse(&xml)?;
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
            } else if let Some(frames) = bitmap_timeline(&sym, fps) {
                clips.push((
                    sym.root_element()
                        .attribute("name")
                        .unwrap_or(href)
                        .to_owned(),
                    frames,
                ));
            } else {
                skipped += 1;
            }
            library.push(xml);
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
                skipped += 1;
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
                skipped += 1;
            }
        }
        let symbols = library
            .iter()
            .map(|data| parse(data))
            .collect::<Result<Vec<_>>>()?;
        let stage_start = self.stages.len();
        match stage::build(&doc, &symbols, &lookup, fps) {
            Ok(mut stages) => self.stages.append(&mut stages),
            Err(err) if self.items.len() > start => self
                .notices
                .push(format!("场景无法转换，仍可导入位图 · {err:#}")),
            Err(err) => return Err(err),
        }
        let count = self.items.len() - start;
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
fn bitmap_timeline(sym: &roxmltree::Document<'_>, fps: f32) -> Option<Vec<(String, f32)>> {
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
