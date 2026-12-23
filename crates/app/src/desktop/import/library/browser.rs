use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, io::Write};

fn home() -> Result<PathBuf> {
    Ok(mounts::config()?.with_file_name("symbol-library-v1"))
}
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub(super) struct Mark {
    entry: Entry,
    start: usize,
    end: usize,
    partial: bool,
}
impl Mark {
    pub(super) fn new(entry: &Entry, start: usize, end: usize, partial: bool) -> Self {
        Self {
            entry: entry.clone(),
            start,
            end,
            partial: entry.symbol && partial,
        }
    }
    fn resolve(&self, entries: &[Entry]) -> Option<usize> {
        if self.start >= self.end || self.end > self.entry.count || self.end - self.start > 4096 {
            return None;
        }
        entries.iter().position(|e| e == &self.entry)
    }
}
#[derive(Default, Serialize, Deserialize)]
struct History {
    #[serde(default)]
    tags: std::collections::BTreeMap<String, String>,
    stars: Vec<Mark>,
    recent: Vec<Mark>,
}
impl History {
    fn used(&mut self, mark: Mark) {
        self.recent.retain(|m| m != &mark);
        self.recent.insert(0, mark);
        self.recent.truncate(32);
    }
    fn save(&self, key: &str) -> Result<()> {
        let dir = home()?;
        fs::create_dir_all(&dir)?;
        let mut file = tempfile::NamedTempFile::new_in(&dir)?;
        serde_json::to_writer(&mut file, self)?;
        ensure!(
            file.as_file().metadata()?.len() <= 4 * 1024 * 1024,
            "收藏数据过大"
        );
        file.persist(dir.join(format!("{key}.json")))?;
        Ok(())
    }
    fn load(key: &str) -> Result<Self> {
        let path = home()?.join(format!("{key}.json"));
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        ensure!(path.metadata()?.len() <= 4 * 1024 * 1024, "收藏文件过大");
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    }
}
pub(super) struct Browser {
    key: String,
    history: History,
    warning: String,
    folder: String,
    check_at: std::time::Instant,
    stale: bool,
    categories: Vec<&'static str>,
    category: &'static str,
    editing: Option<(usize, String)>,
    folders: std::collections::BTreeMap<String, BTreeSet<String>>,
    tab: usize,
    pub(super) stamp: Option<String>,
}
impl Browser {
    pub(super) fn new(path: &Path, entries: &[Entry]) -> Self {
        let key = digest(path.as_os_str().as_encoded_bytes());
        let (history, warning) = match History::load(&key) {
            Ok(h) => (h, String::new()),
            Err(e) => (History::default(), e.to_string()),
        };
        let mut folders = std::collections::BTreeMap::<String, BTreeSet<String>>::new();
        for e in entries {
            let mut prefix = String::new();
            let mut parts = e.name.split('/').peekable();
            while let Some(part) = parts.next() {
                if parts.peek().is_none() || prefix.len() > 4096 {
                    break;
                }
                if !part.is_empty() {
                    folders
                        .entry(prefix.clone())
                        .or_default()
                        .insert(part.to_owned());
                }
                prefix.push_str(part);
                prefix.push('/');
            }
        }
        let stamp = stamp(path, &key);
        Self {
            key,
            history,
            warning,
            folder: String::new(),
            check_at: std::time::Instant::now(),
            stale: false,
            categories: entries.iter().map(|e| category(&e.name)).collect(),
            category: "全部分类",
            editing: None,
            folders,
            tab: 0,
            stamp,
        }
    }
    pub(super) fn record(&mut self, mark: Mark) {
        self.history.used(mark);
        self.persist();
    }
    fn persist(&mut self) {
        if self.warning.is_empty()
            && let Err(e) = self.history.save(&self.key)
        {
            self.warning = e.to_string();
        }
    }
    pub(super) fn matches(&self, i: usize, e: &Entry, search: &str) -> bool {
        let cat = self.categories[i];
        e.name.starts_with(&self.folder)
            && (self.category == "全部分类" || cat == self.category)
            && (search.is_empty()
                || e.name.to_lowercase().contains(search)
                || cat.contains(search)
                || self
                    .history
                    .tags
                    .get(&e.name)
                    .is_some_and(|tags| tags.to_lowercase().contains(search)))
    }
    pub(super) fn changed(&mut self, path: &Path) -> bool {
        let now = std::time::Instant::now();
        if now >= self.check_at {
            self.check_at = now + std::time::Duration::from_secs(3);
            self.stale = stamp(path, &self.key) != self.stamp || self.stamp.is_none();
        }
        self.stale
    }
}
const CATEGORIES: &[(&str, &[&str])] = &[
    ("嘴型", &["嘴", "口型", "mouth", "lip sync"]),
    (
        "表情",
        &["表情", "眼", "眉", "笑", "哭", "eye", "expression"],
    ),
    ("头部", &["头", "脸", "发型", "head", "face"]),
    (
        "身体",
        &[
            "身", "手", "脚", "腿", "胳膊", "衣服", "arm", "hand", "body", "leg",
        ],
    ),
    (
        "动作",
        &[
            "动作", "走路", "跳跃", "跑步", "攻击", "walk", "run", "jump",
        ],
    ),
    ("背景", &["背景", "场景", "background"]),
    ("特效", &["特效", "爆炸", "光效", "effect"]),
];
fn category(name: &str) -> &'static str {
    let lower = name.to_lowercase();
    for part in lower.rsplit('/') {
        for &(label, words) in CATEGORIES {
            if words.iter().any(|w| part.contains(w)) {
                return label;
            }
        }
    }
    "其他"
}
fn stamp(path: &Path, key: &str) -> Option<String> {
    let m = fs::metadata(path).ok()?;
    let time = m
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    Some(format!("{key}:{}:{time}", m.len()))
}
impl Picker {
    pub(super) fn navigation(&mut self, ui: &mut Ui) {
        let b = &mut self.browser;
        ui.horizontal_wrapped(|ui| {
            for (i, label) in ["目录", "收藏", "最近"].iter().enumerate() {
                ui.selectable_value(&mut b.tab, i, *label);
            }
        });
        e::ComboBox::from_id_salt("symbol category")
            .selected_text(b.category)
            .show_ui(ui, |ui| {
                for label in std::iter::once("全部分类")
                    .chain(CATEGORIES.iter().map(|v| v.0))
                    .chain(["其他"])
                {
                    ui.selectable_value(&mut b.category, label, label);
                }
            });
        if !b.warning.is_empty() {
            ui.add(e::Label::new("收藏未能读写").truncate())
                .on_hover_text(&b.warning);
        }
        if b.tab == 0 {
            if !b.folder.is_empty() {
                ui.horizontal(|ui| {
                    if ui.small_button("根目录").clicked() {
                        b.folder.clear();
                    }
                    if ui.small_button("上级").clicked() {
                        b.folder = parent(&b.folder);
                    }
                    ui.add(e::Label::new(&b.folder).truncate())
                        .on_hover_text(&b.folder);
                });
            }
            if let Some(children) = b.folders.get(&b.folder) {
                let mut enter = None;
                e::ScrollArea::vertical()
                    .id_salt("symbol folders")
                    .max_height(80.)
                    .show(ui, |ui| {
                        for name in children {
                            if ui
                                .add(e::Button::new(format!("›  {name}")).truncate())
                                .on_hover_text(name)
                                .clicked()
                            {
                                enter = Some(name.clone());
                            }
                        }
                    });
                if let Some(name) = enter {
                    b.folder.push_str(&name);
                    b.folder.push('/');
                }
            }
            return;
        }
        let marks = if b.tab == 1 {
            &b.history.stars
        } else {
            &b.history.recent
        };
        if marks.is_empty() {
            ui.weak(if b.tab == 1 {
                "选择帧后点击「收藏选区」"
            } else {
                "插入成功后会显示在这里"
            });
        }
        let mut selected = None;
        let mut remove = None;
        e::ScrollArea::vertical()
            .id_salt(("symbol marks", b.tab))
            .max_height(108.)
            .show(ui, |ui| {
                for (i, m) in marks.iter().enumerate() {
                    ui.push_id(i, |ui| {
                        ui.horizontal(|ui| {
                            if ui.small_button("×").on_hover_text("移除此记录").clicked() {
                                remove = Some(i);
                            }
                            let label = format!("{}–{} · {}", m.start + 1, m.end, m.entry.name);
                            if ui
                                .add(e::Button::new(&label).truncate())
                                .on_hover_text(&label)
                                .clicked()
                            {
                                selected = Some(m.clone());
                            }
                        })
                    });
                }
            });
        if let Some(i) = remove {
            if b.tab == 1 {
                b.history.stars.remove(i);
            } else {
                b.history.recent.remove(i);
            }
            b.persist();
        }
        if let Some(m) = selected {
            if let Some(index) = m.resolve(&self.entries) {
                self.index = index;
                self.start = m.start + 1;
                self.end = m.end;
                self.page = m.start / PAGE;
                if m.entry.symbol {
                    self.partial = m.partial;
                }
                self.search.clear();
                self.kind = 0;
                b.category = "全部分类";
                b.folder.clear();
            } else {
                self.error = "该记录与当前元件库不匹配".into();
            }
        }
    }
    pub(super) fn star(&mut self, ui: &mut Ui) {
        let b = &mut self.browser;
        let name = &self.entries[self.index].name;
        ui.horizontal_wrapped(|ui| {
            ui.weak(b.categories[self.index]);
            if ui.small_button("编辑标签").clicked() {
                b.editing = Some((
                    self.index,
                    b.history.tags.get(name).cloned().unwrap_or_default(),
                ));
            }
            if let Some(tags) = b.history.tags.get(name) {
                ui.label(tags);
            }
        });
        if let Some((i, text)) = &mut b.editing {
            if *i != self.index {
                b.editing = None;
            } else {
                ui.add(
                    e::TextEdit::singleline(text)
                        .hint_text("标签用空格分开，留空清除")
                        .char_limit(80)
                        .desired_width(f32::INFINITY),
                );
                let mut done = false;
                ui.horizontal(|ui| {
                    if ui.button("保存标签").clicked() {
                        if text.trim().is_empty() {
                            b.history.tags.remove(name);
                        } else {
                            b.history.tags.insert(name.clone(), text.trim().to_owned());
                        }
                        done = true;
                    }
                    if ui.button("取消").clicked() {
                        done = true;
                    }
                });
                if done {
                    b.editing = None;
                    b.persist();
                }
            }
        }
        let mark = Mark::new(
            &self.entries[self.index],
            self.start - 1,
            self.end,
            self.partial,
        );
        let index = b.history.stars.iter().position(|m| m == &mark);
        if ui
            .add_enabled(
                index.is_some() || b.history.stars.len() < 256 && self.end - self.start < 4096,
                e::Button::new(if index.is_some() {
                    "取消收藏"
                } else {
                    "收藏选区"
                }),
            )
            .clicked()
        {
            if let Some(i) = index {
                b.history.stars.remove(i);
            } else {
                b.history.stars.insert(0, mark);
            }
            b.persist();
        }
    }
}
fn parent(folder: &str) -> String {
    folder
        .trim_end_matches('/')
        .rsplit_once('/')
        .map(|(p, _)| format!("{p}/"))
        .unwrap_or_default()
}

// Cache only small RGBA thumbnail pages. Never decode an arbitrary image from disk.
const LIMIT: u64 = 128 * 1024 * 1024;
fn read_page(path: &Path, count: usize) -> Option<Vec<image::RgbaImage>> {
    use std::io::Read;
    let mut f = fs::File::open(path).ok()?;
    if f.metadata().ok()?.len() > PAGE as u64 * (192 * 108 * 4 + 8) {
        return None;
    }
    let mut images = vec![];
    for _ in 0..count {
        let mut header = [0u8; 8];
        f.read_exact(&mut header).ok()?;
        let w = u32::from_le_bytes(header[..4].try_into().ok()?);
        let h = u32::from_le_bytes(header[4..].try_into().ok()?);
        if !(1..=192).contains(&w) || !(1..=108).contains(&h) {
            return None;
        }
        let mut data = vec![0; (w * h * 4) as usize];
        f.read_exact(&mut data).ok()?;
        images.push(image::RgbaImage::from_raw(w, h, data)?);
    }
    (f.read(&mut [0]).ok()? == 0).then_some(images)
}
fn store(dir: &Path, key: &str, images: &[image::RgbaImage]) -> Result<()> {
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    for im in images {
        tmp.write_all(&im.width().to_le_bytes())?;
        tmp.write_all(&im.height().to_le_bytes())?;
        tmp.write_all(im.as_raw())?;
    }
    tmp.persist(dir.join(format!("{key}.rgba")))?;
    let mut files = vec![];
    let mut total = 0u64;
    for f in fs::read_dir(dir)?.flatten() {
        let path = f.path();
        if path.extension().is_none_or(|e| e != "rgba")
            || path
                .file_stem()
                .and_then(|v| v.to_str())
                .is_none_or(|v| v.len() != 64 || !v.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            continue;
        }
        let Ok(m) = f.metadata() else { continue };
        if !m.is_file() {
            continue;
        }
        total = total.saturating_add(m.len());
        files.push((m.modified().ok(), path, m.len()));
    }
    files.sort_unstable();
    let mut remaining = files.len();
    for (_, path, size) in files {
        if total <= LIMIT && remaining <= 1024 {
            break;
        }
        if fs::remove_file(path).is_ok() {
            total = total.saturating_sub(size);
            remaining -= 1;
        }
    }
    Ok(())
}
pub(super) fn cached(req: Selection, stamp: Option<String>) -> Result<Vec<image::RgbaImage>> {
    let (Some(stamp), Ok(home)) = (stamp, home()) else {
        return thumbnails(req);
    };
    let dir = home.join("pages");
    let key = digest(&serde_json::to_vec(&(
        stamp, req.index, &req.entry, req.start, req.end,
    ))?);
    if let Some(images) = read_page(&dir.join(format!("{key}.rgba")), req.end - req.start) {
        return Ok(images);
    }
    let images = thumbnails(req)?;
    let _ = store(&dir, &key, &images);
    Ok(images)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn category_and_legacy_history() {
        assert_eq!(category("身体/HEAD/嘴型 2"), "嘴型");
        assert_eq!(category("表情/元件 1"), "表情");
        assert_eq!(category("元件 1"), "其他");
        let old: History = serde_json::from_str(r#"{"recent":[],"stars":[]}"#).unwrap();
        assert!(old.tags.is_empty());
    }
    #[test]
    fn ranges_and_navigation() {
        let e = Entry {
            name: "a/b/动作".into(),
            count: 40,
            symbol: true,
            sequence: false,
        };
        let mut h = History::default();
        for i in 0..40 {
            h.used(Mark::new(&e, i, i + 1, true));
        }
        h.used(Mark::new(&e, 32, 33, true));
        assert_eq!(h.recent.len(), 32);
        assert_eq!(h.recent[0].start, 32);
        assert_eq!(h.recent[0].resolve(&[e.clone()]), Some(0));
        assert_eq!(h.recent[0].resolve(&[]), None);
        assert_eq!(parent("a/b/"), "a/");
        assert_eq!(parent("a/"), "");
    }
    #[test]
    fn cached_page_validation() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let key = digest(b"test");
        let images = vec![
            image::RgbaImage::new(96, 82),
            image::RgbaImage::new(192, 108),
        ];
        store(dir.path(), &key, &images)?;
        let p = dir.path().join(format!("{key}.rgba"));
        assert_eq!(read_page(&p, 2), Some(images));
        assert!(read_page(&p, 1).is_none());
        fs::write(&p, [255; 8])?;
        assert!(read_page(&p, 1).is_none());
        Ok(())
    }
}
