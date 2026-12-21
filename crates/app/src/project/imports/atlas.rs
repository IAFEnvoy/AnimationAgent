//! Single-page TexturePacker JSON Array/Hash and Pixi spritesheets.
use super::{Batch, Frame, Item, MAX_FRAMES, MB, Pic, bitmap, size};
use anyhow::{Context, Result, ensure};
use image::{ImageFormat, RgbaImage};
use serde::{Deserialize, Deserializer, de};
use std::{
    collections::{BTreeMap, HashMap},
    fmt, fs,
    io::Read,
    path::Path,
};

const ORIGIN: &str = "图集 JSON";
const MAX_JSON: usize = 4 * MB;
const MAX_SHEET_BYTES: usize = 64 * MB;

#[derive(Deserialize)]
struct Manifest {
    frames: Entries,
    meta: Meta,
    #[serde(default)]
    animations: BTreeMap<String, Vec<String>>,
}

#[derive(Deserialize)]
struct Meta {
    image: String,
    size: Option<Dimensions>,
    #[serde(default)]
    related_multi_packs: Vec<String>,
}

#[derive(Deserialize)]
struct Entry {
    filename: Option<String>,
    frame: Rect,
    #[serde(default)]
    rotated: bool,
    trimmed: Option<bool>,
    #[serde(rename = "sourceSize")]
    source: Option<Dimensions>,
    #[serde(rename = "spriteSourceSize")]
    placement: Option<Placement>,
    duration: Option<f32>,
}

#[derive(Clone, Copy, Deserialize)]
struct Dimensions {
    w: u32,
    h: u32,
}

#[derive(Deserialize)]
struct Rect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

#[derive(Deserialize)]
struct Placement {
    x: u32,
    y: u32,
    w: Option<u32>,
    h: Option<u32>,
}

// Decode both wire forms without letting a duplicate JSON key silently replace a sprite.
struct Entries(Vec<(String, Entry)>);
impl<'de> Deserialize<'de> for Entries {
    fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> de::Visitor<'de> for Visitor {
            type Value = Entries;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a TexturePacker frames array or a spritesheet frames object")
            }
            fn visit_seq<S: de::SeqAccess<'de>>(self, mut seq: S) -> Result<Entries, S::Error> {
                let mut frames = Vec::new();
                while let Some(mut entry) = seq.next_element::<Entry>()? {
                    if frames.len() == MAX_FRAMES {
                        return Err(de::Error::custom("图集帧数超过 4096"));
                    }
                    let name = entry
                        .filename
                        .take()
                        .ok_or_else(|| de::Error::missing_field("filename"))?;
                    frames.push((name, entry));
                }
                Ok(Entries(frames))
            }
            fn visit_map<M: de::MapAccess<'de>>(self, mut map: M) -> Result<Entries, M::Error> {
                let mut frames = Vec::new();
                while let Some((name, entry)) = map.next_entry::<String, Entry>()? {
                    if frames.len() == MAX_FRAMES {
                        return Err(de::Error::custom("图集帧数超过 4096"));
                    }
                    frames.push((name, entry));
                }
                Ok(Entries(frames))
            }
        }
        de.deserialize_any(Visitor)
    }
}

fn label(name: &str) -> Result<()> {
    ensure!(
        !name.trim().is_empty() && name.len() <= 1024 && !name.chars().any(char::is_control),
        "图集帧名或动画名无效"
    );
    Ok(())
}

fn display_name(name: &str) -> &str {
    if let Some((stem, extension)) = name.rsplit_once('.')
        && !stem.is_empty()
        && ["png", "jpg", "jpeg", "webp", "gif", "bmp", "tga", "svg"]
            .iter()
            .any(|ext| extension.eq_ignore_ascii_case(ext))
    {
        return stem;
    }
    name
}

// Reuse the same clip model as GIFs etc. Explicit Pixi lists are authoritative and may
// share frames. Remaining names with a shared numeric suffix prefix form natural-order clips.
fn groups(manifest: &Manifest, room: usize) -> Result<Vec<(String, Vec<usize>)>> {
    let mut by_name = HashMap::new();
    for (i, (name, _)) in manifest.frames.0.iter().enumerate() {
        label(name)?;
        ensure!(
            by_name.insert(name.as_str(), i).is_none(),
            "重复的图集帧名：{name}"
        );
    }
    ensure!(
        !by_name.is_empty() && by_name.len() <= room,
        "图集无帧或批次帧数超限"
    );
    let mut used = vec![false; by_name.len()];
    let mut out = Vec::new();
    let mut count = 0;
    for (name, frames) in &manifest.animations {
        label(name)?;
        ensure!(
            !frames.is_empty() && frames.len() <= room - count,
            "图集动画为空或批次帧数超限：{name}"
        );
        count += frames.len();
        let mut indices = Vec::with_capacity(frames.len());
        for frame in frames {
            let &i = by_name
                .get(frame.as_str())
                .with_context(|| format!("图集动画 {name} 引用了未知帧 {frame}"))?;
            used[i] = true;
            indices.push(i);
        }
        out.push((name.clone(), indices));
    }
    ensure!(
        used.iter().filter(|&&v| !v).count() <= room - count,
        "批次帧数超限"
    );
    let mut numbered: BTreeMap<_, Vec<_>> = BTreeMap::new();
    let mut sorted: Vec<_> = manifest
        .frames
        .0
        .iter()
        .enumerate()
        .filter(|(i, _)| !used[*i])
        .collect();
    sorted.sort_by_cached_key(|(_, (name, _))| (bitmap::natural(Path::new(name)), name));
    for (i, (name, _)) in sorted {
        let name = display_name(name);
        let prefix = name.trim_end_matches(|c: char| c.is_ascii_digit());
        let base = prefix.trim_end_matches(['_', '-', '.', ' ']);
        if prefix.len() < name.len() && !base.ends_with(['/', '\\']) && !base.is_empty() {
            numbered.entry(base).or_default().push((name, i));
        } else {
            out.push((name.to_owned(), vec![i]));
        }
    }
    for (name, frames) in numbered {
        if frames.len() == 1 {
            out.push((frames[0].0.to_owned(), vec![frames[0].1]));
        } else {
            out.push((
                name.to_owned(),
                frames.into_iter().map(|(_, i)| i).collect(),
            ));
        }
    }
    Ok(out)
}

fn read_sheet(manifest_path: &Path, reference: &str) -> Result<Vec<u8>> {
    // Treat the reference as a portable relative filename, not as a URI or OS-native path.
    // In particular, disallow UNC, drive prefixes, ADS, percent escapes and Win32 aliases.
    ensure!(reference.len() <= 1024, "图集纹理路径过长");
    for part in reference.split('/') {
        let device = part
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_uppercase();
        ensure!(
            !part.is_empty()
                && !part.ends_with(['.', ' '])
                && !part
                    .chars()
                    .any(|c| c.is_control() || "\\:?#%<>\"|*".contains(c))
                && !matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                && !["COM", "LPT"]
                    .iter()
                    .any(|p| device.strip_prefix(p).is_some_and(|suffix| matches!(
                        suffix,
                        "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                    ))),
            "图集纹理必须是 JSON 目录内的相对文件"
        );
    }
    let root = manifest_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    let path = root
        .join(reference)
        .canonicalize()
        .with_context(|| format!("找不到图集纹理 {reference}"))?;
    ensure!(path.starts_with(&root), "图集纹理引用越过了 JSON 目录");
    let meta = fs::metadata(&path)?;
    ensure!(
        meta.is_file() && meta.len() <= MAX_SHEET_BYTES as u64,
        "图集纹理不是普通文件或超过 64 MiB"
    );
    let mut data = Vec::new();
    fs::File::open(path)?
        .take(MAX_SHEET_BYTES as u64 + 1)
        .read_to_end(&mut data)?;
    ensure!(data.len() <= MAX_SHEET_BYTES, "图集纹理超过 64 MiB");
    Ok(data)
}

struct Crop {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    rotated: bool,
    offset: (u32, u32),
    original: Dimensions,
    ms: f32,
}

fn fits(offset: u32, length: u32, bound: u32) -> bool {
    length != 0 && offset.checked_add(length).is_some_and(|end| end <= bound)
}

impl Crop {
    fn new(e: &Entry, (sheet_w, sheet_h): (u32, u32)) -> Result<Self> {
        let Rect { x, y, w, h } = e.frame;
        let p = e.placement.as_ref();
        let (ox, oy) = p.map_or((0, 0), |p| (p.x, p.y));
        ensure!(
            e.trimmed != Some(true) || (p.is_some() && e.source.is_some()),
            "裁切帧缺少 spriteSourceSize 或 sourceSize"
        );
        let (hint_w, hint_h) = (p.and_then(|p| p.w), p.and_then(|p| p.h));
        let matches = |w, h| hint_w.is_none_or(|n| n == w) && hint_h.is_none_or(|n| n == h);
        let full = |w, h| e.source.is_none_or(|s| (s.w, s.h) == (w, h));
        // Pixi describes the upright dimensions in frame.w/h. Some exporters write
        // packed dimensions instead; only take that alternative with size metadata evidence.
        let (w, h) = if e.rotated
            && (!matches(w, h)
                || (e.trimmed != Some(true)
                    && ox == 0
                    && oy == 0
                    && hint_w.is_none()
                    && hint_h.is_none()
                    && !full(w, h)
                    && full(h, w)))
            && matches(h, w)
        {
            (h, w)
        } else {
            (w, h)
        };
        ensure!(matches(w, h), "frame 与 spriteSourceSize 尺寸不一致");
        let (packed_w, packed_h) = if e.rotated { (h, w) } else { (w, h) };
        ensure!(
            fits(x, packed_w, sheet_w) && fits(y, packed_h, sheet_h),
            "裁切矩形越过图集纹理边界"
        );
        let original = e.source.unwrap_or(Dimensions { w, h });
        ensure!(
            fits(ox, w, original.w) && fits(oy, h, original.h),
            "精灵偏移越过原始画布"
        );
        ensure!(
            e.trimmed != Some(false) || ((ox, oy) == (0, 0) && full(w, h)),
            "未裁切帧的原始尺寸或偏移不一致"
        );
        size(original.w, original.h)?;
        let ms = e.duration.unwrap_or(100.);
        ensure!(
            (1. ..=60_000.).contains(&ms),
            "图集帧时长必须在 1–60000 ms 之间"
        );
        Ok(Self {
            x,
            y,
            w,
            h,
            rotated: e.rotated,
            offset: (ox, oy),
            original,
            ms,
        })
    }

    fn restore(&self, sheet: &RgbaImage) -> RgbaImage {
        let mut out = RgbaImage::new(self.original.w, self.original.h);
        for y in 0..self.h {
            for x in 0..self.w {
                // Inverse of clockwise packing; write directly into the transparent canvas.
                let (sx, sy) = if self.rotated {
                    (self.h - 1 - y, x)
                } else {
                    (x, y)
                };
                out.put_pixel(
                    self.offset.0 + x,
                    self.offset.1 + y,
                    *sheet.get_pixel(self.x + sx, self.y + sy),
                );
            }
        }
        out
    }
}

fn thumb_size(w: u32, h: u32) -> (u32, u32) {
    let scale = (96. / f64::from(w.max(h))).min(1.);
    let dim = |n| (f64::from(n) * scale).round().max(1.) as u32;
    (dim(w), dim(h))
}

impl Batch {
    /// Import a local atlas. `path` is the JSON path, used solely to resolve `meta.image`.
    pub(super) fn atlas(&mut self, path: &Path, data: &[u8]) -> Result<()> {
        ensure!(data.len() <= MAX_JSON, "图集 JSON 超过 4 MiB");
        let manifest: Manifest =
            serde_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data))
                .context("无效的图集 JSON")?;
        ensure!(
            manifest.meta.related_multi_packs.is_empty(),
            "暂不支持多页图集，请导出为单页"
        );
        let groups = groups(&manifest, MAX_FRAMES.saturating_sub(self.count))?;
        let bytes = read_sheet(path, &manifest.meta.image)?;
        let format = image::guess_format(&bytes)?;
        ensure!(
            matches!(
                format,
                ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
            ),
            "图集纹理必须为 PNG、JPEG 或 WebP"
        );
        let dims = bitmap::dimensions(&bytes)?;
        ensure!(
            manifest.meta.size.is_none_or(|s| (s.w, s.h) == dims),
            "图集 meta.size 与纹理尺寸不一致"
        );
        let mut total = self.pixels;
        let crops = manifest
            .frames
            .0
            .iter()
            .map(|(name, entry)| {
                let crop =
                    Crop::new(entry, dims).with_context(|| format!("无效的图集帧 {name}"))?;
                total += size(crop.original.w, crop.original.h)?;
                ensure!(total <= 256 * MB, "素材批次过大，请分批导入");
                Ok(crop)
            })
            .collect::<Result<Vec<_>>>()?;
        let sheet = image::load_from_memory_with_format(&bytes, format)?.into_rgba8();
        drop(bytes);
        // Keep the caller's batch unmodified on any failure, including PNG encoding.
        let mut staged = Batch {
            pixels: self.pixels,
            bytes: self.bytes,
            count: self.count,
            ..Batch::default()
        };
        let mut first = vec![false; crops.len()];
        for (_, indices) in &groups {
            first[indices[0]] = true;
        }
        let pictures = crops
            .iter()
            .zip(first)
            .map(|(crop, first)| {
                let rgba = crop.restore(&sheet);
                let thumb = first.then(|| {
                    let (w, h) = thumb_size(rgba.width(), rgba.height());
                    image::imageops::thumbnail(&rgba, w, h)
                });
                Ok((staged.png(rgba)?, thumb))
            })
            .collect::<Result<Vec<(Pic, Option<RgbaImage>)>>>()?;
        drop(sheet);
        for (name, group) in groups {
            let thumb = pictures[group[0]]
                .1
                .as_ref()
                .context("缺少图集缩略图")?
                .clone();
            let frames: Vec<_> = group
                .into_iter()
                .map(|i| Frame {
                    image: pictures[i].0.clone(),
                    ms: crops[i].ms,
                })
                .collect();
            staged.count += frames.len();
            staged.items.push(Item {
                name,
                thumb,
                frames,
                checked: true,
                layer: None,
                origin: ORIGIN.into(),
            });
        }
        self.pixels = staged.pixels;
        self.bytes = staged.bytes;
        self.count = staged.count;
        self.items.append(&mut staged.items);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;
    use serde_json::{Value, json};

    fn sheet(dir: &Path) -> Result<()> {
        fs::create_dir(dir.join("art"))?;
        // Packed clockwise from [10,20; 30,40; 50,60] (upright 2 × 3).
        let pixels = [0, 50, 30, 10, 0, 60, 40, 20, 70, 80, 90, 100];
        RgbaImage::from_fn(4, 3, |x, y| Rgba([pixels[(y * 4 + x) as usize], 0, 0, 255]))
            .save(dir.join("art/sheet.png"))?;
        Ok(())
    }

    fn entry(x: u32) -> Value {
        json!({"frame":{"x":x,"y":2,"w":1,"h":1}})
    }

    fn import(batch: &mut Batch, dir: &Path, frames: Value, animations: Value) -> Result<()> {
        batch.atlas(
            &dir.join("sheet.json"),
            &serde_json::to_vec(&json!({
                "frames": frames, "meta":{"image":"art/sheet.png","size":{"w":4,"h":3}},
                "animations":animations,
            }))?,
        )
    }

    fn red(frame: &Frame) -> Result<u8> {
        Ok(image::load_from_memory(&frame.image.bytes)?.to_rgba8()[(0, 0)][0])
    }

    #[test]
    fn array_unrotates_transparent_trim_and_uses_natural_groups() -> Result<()> {
        let dir = tempfile::tempdir()?;
        sheet(dir.path())?;
        let with_name = |mut value: Value, name| {
            value["filename"] = json!(name);
            value
        };
        let rotated = json!({
            "filename":"cursor.png", "frame":{"x":1,"y":0,"w":2,"h":3},
            "rotated":true, "trimmed":true, "sourceSize":{"w":5,"h":6},
            "spriteSourceSize":{"x":1,"y":2,"w":2,"h":3}
        });
        let mut packed = rotated.clone();
        packed["filename"] = json!("packed.png");
        packed["frame"]["w"] = json!(3);
        packed["frame"]["h"] = json!(2);
        let mut batch = Batch::default();
        import(
            &mut batch,
            dir.path(),
            json!([
                with_name(entry(1), "run10.png"),
                rotated,
                packed,
                with_name(entry(0), "run2.png")
            ]),
            json!({}),
        )?;
        assert_eq!(batch.count, 4);
        for name in ["cursor", "packed"] {
            let sprite = batch.items.iter().find(|i| i.name == name).unwrap();
            assert_eq!(sprite.first().size, [5, 6]);
            let pixels = image::load_from_memory(&sprite.first().bytes)?.into_rgba8();
            let expected = [[10, 20], [30, 40], [50, 60]];
            for (x, y, p) in pixels.enumerate_pixels() {
                assert_eq!(
                    *p,
                    if (1..3).contains(&x) && (2..5).contains(&y) {
                        Rgba([expected[y as usize - 2][x as usize - 1], 0, 0, 255])
                    } else {
                        Rgba([0; 4])
                    }
                );
            }
        }
        let clip = batch.items.iter().find(|i| i.name == "run").unwrap();
        assert_eq!(clip.len(), 2);
        assert_eq!(clip.origin, ORIGIN);
        assert_eq!((red(&clip.frames[0])?, red(&clip.frames[1])?), (70, 80));
        Ok(())
    }

    #[test]
    fn pixi_hash_uses_explicit_order_durations_and_shared_frames() -> Result<()> {
        let dir = tempfile::tempdir()?;
        sheet(dir.path())?;
        let mut batch = Batch::default();
        let mut long = entry(0);
        long["duration"] = json!(140);
        import(
            &mut batch,
            dir.path(),
            json!({"a1.png":long,"a2.png":entry(1),"a3.png":entry(2)}),
            json!({"blink":["a2.png","a1.png","a2.png"],"idle":["a2.png"]}),
        )?;
        assert_eq!(batch.count, 5);
        assert_eq!(batch.pixels, 3);
        assert_eq!(
            batch
                .items
                .iter()
                .map(|item| item.name.as_str())
                .collect::<Vec<_>>(),
            ["blink", "idle", "a3"]
        );
        let clip = &batch.items[0];
        assert_eq!(
            clip.frames.iter().map(red).collect::<Result<Vec<_>>>()?,
            [80, 70, 80]
        );
        assert_eq!(clip.duration(), 340.);
        assert!(std::sync::Arc::ptr_eq(
            &clip.frames[0].image,
            &batch.items[1].frames[0].image
        ));
        Ok(())
    }

    #[test]
    fn appending_assets_preserves_play_metadata_and_zip_slots() -> Result<()> {
        let dir = tempfile::tempdir()?;
        sheet(dir.path())?;
        let mut batch = Batch::default();
        let frames = json!({"a": entry(0), "b": entry(1)});
        let animations = json!({"existing":["a","b"]});
        import(&mut batch, dir.path(), frames, animations)?;
        let plays = std::num::NonZeroU32::new(3).unwrap();
        batch.finite_plays.insert(0, plays);
        batch.zip_directories = serde_json::from_value(json!([{
            "name":"existing ZIP", "images":[{"name":"existing.png","item":0}],
            "directories":[], "as_sequence":true
        }]))?;
        import(&mut batch, dir.path(), json!({"new": entry(2)}), json!({}))?;
        batch.svg("vector".into(), br#"<svg width="1" height="1"/>"#)?;
        assert_eq!(batch.finite_plays.len(), 1);
        assert_eq!(batch.finite_plays[&0], plays);
        assert_eq!(batch.zip_directories[0].images[0].item, 0);
        assert_eq!(batch.items[0].name, "existing");
        assert_eq!(batch.items[1].name, "new");
        assert_eq!(batch.items[2].name, "vector");
        Ok(())
    }

    #[test]
    fn rejects_invalid_geometry_references_and_budgets_without_mutating_batch() -> Result<()> {
        let dir = tempfile::tempdir()?;
        sheet(dir.path())?;
        let mut batch = Batch::default();
        for (frames, animations) in [
            (json!({"a": entry(u32::MAX)}), json!({})),
            (
                json!({"a":{"frame":{"x":0,"y":0,"w":1,"h":1},"sourceSize":{"w": 16385,"h":1}}}),
                json!({}),
            ),
            (
                json!({"a":{"frame":{"x":0,"y":0,"w":1,"h":1},"sourceSize":{"w":2,"h":2},"spriteSourceSize":{"x":2,"y":0}}}),
                json!({}),
            ),
            (json!({"a": entry(0)}), json!({"bad":["missing"]})),
            (
                json!({"a": entry(0)}),
                json!({"too many":vec!["a"; MAX_FRAMES + 1]}),
            ),
        ] {
            assert!(import(&mut batch, dir.path(), frames, animations).is_err());
            assert_eq!((batch.count, batch.bytes, batch.pixels), (0, 0, 0));
            assert!(batch.items.is_empty());
        }
        batch.bytes = 384 * MB; // Fail after restoring a valid crop and encoding its PNG.
        assert!(import(&mut batch, dir.path(), json!({"a": entry(0)}), json!({})).is_err());
        assert_eq!((batch.count, batch.bytes, batch.pixels), (0, 384 * MB, 0));
        assert!(batch.items.is_empty());
        Ok(())
    }

    #[test]
    fn rejects_duplicate_hash_names_and_unsafe_paths() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("sheet.json");
        let duplicate = br#"{"frames":{"a":{"frame":{"x":0,"y":0,"w":1,"h":1}},"a":{"frame":{"x":0,"y":0,"w":1,"h":1}}},"meta":{"image":"x.png"}}"#;
        assert!(
            format!(
                "{:#}",
                Batch::default().atlas(&path, duplicate).unwrap_err()
            )
            .contains("重复")
        );
        for reference in [
            "../x.png",
            "sub/../x.png",
            "/x.png",
            "C:/x.png",
            "https://a/x.png",
            "a.png:stream",
            "a\\x.png",
            "a/%2e%2e/x.png",
            "NUL.png",
            "foo./x.png",
        ] {
            assert!(
                read_sheet(&path, reference)
                    .unwrap_err()
                    .to_string()
                    .contains("相对文件"),
                "{reference}"
            );
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_outside_manifest_directory() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let outside = tempfile::tempdir()?;
        fs::write(outside.path().join("private"), [42])?;
        std::os::unix::fs::symlink(outside.path().join("private"), dir.path().join("x.png"))?;
        assert!(
            read_sheet(&dir.path().join("sheet.json"), "x.png")
                .unwrap_err()
                .to_string()
                .contains("越过")
        );
        Ok(())
    }
}
