//! ZIP paths are catalog labels only. Nothing is extracted onto the filesystem.
use super::*;
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, collections::HashSet};
use zip::ZipArchive;

pub(crate) const ZIP_SEQUENCE: &str = "ZIP 目录序列";

#[derive(Serialize, Deserialize)]
pub(crate) struct ZipImage {
    pub name: String,
    pub item: usize,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct ZipDirectory {
    pub name: String,
    pub images: Vec<ZipImage>,
    pub directories: Vec<ZipDirectory>,
    #[serde(default)]
    pub as_sequence: bool,
}

impl ZipDirectory {
    fn new(name: String) -> Self {
        Self {
            name,
            images: vec![],
            directories: vec![],
            as_sequence: false,
        }
    }

    fn insert(&mut self, path: &str, item: usize) {
        if let Some((name, rest)) = path.split_once('/') {
            let idx = self
                .directories
                .iter()
                .position(|dir| dir.name == name)
                .unwrap_or_else(|| {
                    self.directories.push(Self::new(name.into()));
                    self.directories.len() - 1
                });
            self.directories[idx].insert(rest, item);
        } else {
            self.images.push(ZipImage {
                name: path.into(),
                item,
            });
        }
    }

    fn sort(&mut self) {
        self.images
            .sort_by_cached_key(|i| (bitmap::natural(Path::new(&i.name)), i.name.clone()));
        self.directories
            .sort_by_cached_key(|d| (bitmap::natural(Path::new(&d.name)), d.name.clone()));
        for dir in &mut self.directories {
            dir.sort();
        }
    }

    pub(crate) fn visit<'a>(&'a self, f: &mut impl FnMut(&'a Self)) {
        f(self);
        for dir in &self.directories {
            dir.visit(f);
        }
    }

    pub(crate) fn sequence_candidates<'a>(
        &'a self,
        items: &'a [Item],
    ) -> impl Iterator<Item = usize> + 'a {
        self.images
            .iter()
            .map(|i| i.item)
            .filter(|&i| items[i].origin == bitmap::STILL_IMAGE && items[i].len() == 1)
    }

    fn selected_sequence<'a>(&'a self, items: &'a [Item]) -> impl Iterator<Item = usize> + 'a {
        self.sequence_candidates(items)
            .filter(|&i| self.as_sequence && items[i].checked)
    }
}

pub(super) struct Selected<'a> {
    pub(super) thumb: Option<&'a image::RgbaImage>,
    pub(super) name: &'a str,
    pub(super) origin: &'a str,
    pub(super) frames: Cow<'a, [Frame]>,
    pub(super) layer: Option<&'a Layer>,
    pub(super) total_plays: Option<NonZeroU32>,
}

fn entry_path(name: &str) -> Option<Cow<'_, str>> {
    let path = animate::library_key(name);
    (path.len() <= 4096
        && !path.contains([':', '\0'])
        && path.split('/').count() <= 32
        && !path
            .split('/')
            .any(|c| matches!(c, "" | "." | ".." | "__MACOSX") || c.starts_with("._")))
    .then_some(path)
}

impl Batch {
    pub(super) fn zip_images(&mut self, name: String, data: Vec<u8>) -> Result<()> {
        let mut archive = ZipArchive::new(Cursor::new(data))?;
        ensure!(archive.len() <= 8192, "ZIP 条目过多");
        let mut budget = 256 * MB;
        let mut seen = HashSet::new();
        let mut root = ZipDirectory::new(name);
        let (mut images, mut animations) = (0, 0);
        for i in 0..archive.len() {
            let entry = archive.by_index_raw(i)?;
            if !entry.is_file() {
                continue;
            }
            let raw = entry.name_raw();
            let decoded = std::str::from_utf8(raw)
                .map(Cow::Borrowed)
                .unwrap_or_else(|_| encoding_rs::GBK.decode(raw).0);
            let Some(path) = entry_path(&decoded) else {
                continue;
            };
            let suffix = ext(Path::new(path.as_ref()));
            if !matches!(
                suffix.as_str(),
                "fla" | "swf" | "png" | "apng" | "gif" | "webp" | "jpg" | "jpeg"
            ) {
                continue;
            }
            let path = path.into_owned();
            ensure!(seen.insert(path.clone()), "重复的 ZIP 文件：{path}");
            ensure!(entry.size() <= budget as u64, "ZIP 解压总量超过 256 MiB");
            drop(entry);
            let mut bytes = Vec::new();
            archive
                .by_index(i)?
                .take(budget as u64 + 1)
                .read_to_end(&mut bytes)?;
            ensure!(bytes.len() <= budget, "ZIP 解压总量超过 256 MiB");
            budget -= bytes.len();
            let stem = stem(Path::new(&path));
            match suffix.as_str() {
                "fla" => self.fla(&bytes),
                "swf" => self.swf(stem, &bytes),
                _ => {
                    let index = self.items.len();
                    self.bitmap(stem, &bytes)
                        .with_context(|| format!("ZIP: {path}"))?;
                    root.insert(&path, index);
                    images += 1;
                    continue;
                }
            }
            .with_context(|| format!("ZIP: {path}"))?;
            animations += 1;
        }
        self.notices.push(format!(
            "ZIP {}：{images} 张图片，{animations} 个 FLA/SWF；不解包嵌套压缩包。",
            root.name
        ));
        if images > 0 {
            root.sort();
            self.zip_directories.push(root);
        }
        Ok(())
    }

    pub(crate) fn selected_count(&self) -> usize {
        let mut count = self.items.iter().filter(|i| i.checked).count();
        for archive in &self.zip_directories {
            archive.visit(&mut |d| {
                count -= d.selected_sequence(&self.items).count().saturating_sub(1)
            });
        }
        count
    }

    pub(super) fn selected_items(&self) -> Vec<Selected<'_>> {
        // A grouped sequence occupies its first source slot; all pictures remain shared.
        let mut grouped = HashMap::new();
        let mut consumed = HashSet::new();
        for archive in &self.zip_directories {
            archive.visit(&mut |dir| {
                let slots: Vec<_> = dir.selected_sequence(&self.items).collect();
                if slots.len() > 1 {
                    grouped.insert(
                        *slots.iter().min().unwrap(),
                        (
                            dir.name.as_str(),
                            slots
                                .iter()
                                .map(|&i| self.items[i].frames[0].clone())
                                .collect::<Vec<_>>(),
                        ),
                    );
                    consumed.extend(slots);
                }
            });
        }
        self.items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| {
                if let Some((name, frames)) = grouped.remove(&i) {
                    Some(Selected {
                        thumb: None,
                        name,
                        origin: ZIP_SEQUENCE,
                        frames: Cow::Owned(frames),
                        layer: None,
                        total_plays: None,
                    })
                } else if item.checked && !consumed.contains(&i) {
                    Some(Selected {
                        thumb: Some(&item.thumb),
                        name: &item.name,
                        origin: &item.origin,
                        frames: Cow::Borrowed(&item.frames),
                        layer: item.layer.as_ref(),
                        total_plays: self.total_plays(i),
                    })
                } else {
                    None
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{editor::create, timeline::arr};

    #[test]
    fn zip_tree_roundtrip_single_or_natural_sequence() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("散图.zip");
        let mut zip = zip::ZipWriter::new(fs::File::create(&path)?);
        let options = zip::write::SimpleFileOptions::default();
        for (name, color) in [
            ("动作/走/frame10.PNG", 10),
            ("动作\\走\\frame2.png", 2),
            ("动作/走/frame1.png", 1),
            ("动作/走/子目录/frame3.png", 3),
            ("动作/跑/frame1.png", 4),
            ("root.png", 5),
        ] {
            zip.start_file(name, options)?;
            let mut bytes = Cursor::new(Vec::new());
            RgbaImage::from_pixel(2, 2, image::Rgba([color, 0, 0, 255]))
                .write_to(&mut bytes, image::ImageFormat::Png)?;
            zip.write_all(bytes.get_ref())?;
        }
        zip.start_file("动作/走/blink.gif", options)?;
        zip.write_all(&bitmap::loop_tests::gif(None)?)?;
        zip.start_file("../outside.png", options)?;
        zip.write_all(b"ignore invalid traversal entry")?;
        zip.start_file("more.zip", options)?;
        zip.write_all(b"ignore nested archive")?;
        zip.add_symlink("link.png", "root.png", options)?;
        zip.finish()?;

        let mut batch = Batch::load(vec![path], false)?;
        assert_eq!(batch.items.len(), 7);
        assert_eq!(batch.selected_count(), 7);
        let project = dir.path().join("zip.aaproj");
        create(&project)?;
        let mut doc = Document::open(&project)?;
        assert_eq!(batch.commit(&mut doc, "background", false, 24.)?, 7);
        assert_eq!(
            arr(&doc.p["assets"], "backgrounds")
                .iter()
                .filter(|a| a["type"] == "static")
                .count(),
            6
        );
        let root = &mut batch.zip_directories[0];
        assert_eq!(root.name, "散图");
        assert_eq!(root.images[0].name, "root.png");
        let movement = &mut root.directories[0];
        assert_eq!(movement.name, "动作");
        let walk = movement
            .directories
            .iter_mut()
            .find(|d| d.name == "走")
            .unwrap();
        let order: Vec<_> = walk.images.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(
            order,
            ["blink.gif", "frame1.png", "frame2.png", "frame10.PNG"]
        );
        assert_eq!(walk.directories[0].name, "子目录");
        assert_eq!(walk.directories[0].images.len(), 1);
        assert_eq!(
            batch
                .finite_plays
                .get(&walk.images[0].item)
                .map(|n| n.get()),
            Some(1)
        );
        walk.as_sequence = true;
        let middle = walk.images[2].item;
        assert_eq!(batch.selected_count(), 5);
        batch.items[middle].checked = false;
        assert_eq!(batch.selected_count(), 5);

        assert_eq!(batch.commit(&mut doc, "prop", false, 24.)?, 5);
        let props = arr(&doc.p["assets"], "props");
        let seq = props
            .iter()
            .find(|p| p["aaSource"] == ZIP_SEQUENCE)
            .unwrap();
        assert_eq!(seq["name"], "走");
        assert_eq!(seq["fps"], 24.);
        let red: Vec<_> = arr(seq, "frames")
            .iter()
            .map(|f| {
                assert!(f.get("aaDurationMs").is_none());
                let file = dir.path().join(st(f, "url"));
                image::open(file).unwrap().into_rgba8()[(0, 0)][0]
            })
            .collect();
        assert_eq!(red, [1, 10]);
        assert_eq!(
            props.iter().find(|p| p["name"] == "blink").unwrap()["aaLoopCount"],
            1
        );
        assert!(!dir.path().join("动作").exists());
        assert!(!dir.path().join("outside.png").exists());
        Ok(())
    }

    #[test]
    fn zip_entry_paths_are_bounded_and_relative() {
        for invalid in [
            "/root.png",
            "a/../b.png",
            "C:/a.png",
            "a//b.png",
            "a/./b.png",
            "a\\..\\b.png",
            "__MACOSX/a.png",
            "x/._a.png",
            "a\0b.png",
        ] {
            assert!(entry_path(invalid).is_none(), "{invalid}");
        }
        assert!(entry_path(&format!("{}a.png", "x/".repeat(32))).is_none());
        assert_eq!(
            entry_path("动画\\闪光.png").as_deref(),
            Some("动画/闪光.png")
        );
    }
}
