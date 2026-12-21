use super::*;
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
};

const ENTRY_LIMIT: usize = 1024;
const DISCOVERY_LIMIT: usize = 256;
const DEPTH_LIMIT: usize = 12;
const THUMB_LIMIT: usize = 96;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Folder,
    Project,
    Image,
    Video,
    Audio,
    Other,
}

fn file_kind(path: &Path) -> Kind {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "aaproj" | "anime" | "aapack" => Kind::Project,
        "png" | "jpg" | "jpeg" | "gif" | "webp" => Kind::Image,
        "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v" => Kind::Video,
        "wav" | "mp3" | "flac" | "m4a" | "aac" | "ogg" | "opus" => Kind::Audio,
        _ => Kind::Other,
    }
}

#[derive(Clone)]
struct Entry {
    path: PathBuf,
    kind: Kind,
}

#[derive(Clone, Default)]
struct Listing {
    entries: Vec<Entry>,
    warning: Option<String>,
}

fn read_dir(dir: &Path) -> Listing {
    let mut listing = Listing::default();
    let read = match fs::read_dir(dir) {
        Ok(read) => read,
        Err(err) => {
            return Listing {
                warning: Some(format!("无法读取目录：{err}")),
                ..listing
            };
        }
    };
    for (i, entry) in read.enumerate() {
        if i == ENTRY_LIMIT {
            listing.warning = Some(format!("目录仅扫描前 {ENTRY_LIMIT} 项"));
            break;
        }
        let result = entry.and_then(|entry| {
            let meta = entry.metadata()?;
            if meta.is_symlink() {
                return Ok(None);
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & 0x400 != 0 {
                    // FILE_ATTRIBUTE_REPARSE_POINT (including junctions)
                    return Ok(None);
                }
            }
            let path = entry.path();
            let kind = if meta.is_dir() {
                Kind::Folder
            } else if meta.is_file() {
                file_kind(&path)
            } else {
                return Ok(None);
            };
            Ok(Some(Entry { path, kind }))
        });
        match result {
            Ok(Some(entry)) => listing.entries.push(entry),
            Ok(None) => {}
            Err(err) => listing.warning = Some(format!("部分条目无法读取：{err}")),
        }
    }
    listing.entries.sort_by_cached_key(|entry| {
        (
            entry.kind != Kind::Folder,
            name(&entry.path).to_lowercase(),
            entry.path.clone(),
        )
    });
    listing
}

fn discover(root: &Path) -> Listing {
    let mut queue = VecDeque::from([(root.to_path_buf(), 0)]);
    let mut result = Listing::default();
    let mut partial = false;
    for _ in 0..DISCOVERY_LIMIT {
        let Some((dir, depth)) = queue.pop_front() else {
            break;
        };
        let listing = read_dir(&dir);
        partial |= listing.warning.is_some();
        for entry in listing.entries {
            if entry.kind == Kind::Project {
                result.entries.push(entry);
                if result.entries.len() == DISCOVERY_LIMIT {
                    partial = true;
                    break;
                }
            } else if entry.kind == Kind::Folder {
                if depth < DEPTH_LIMIT && queue.len() < DISCOVERY_LIMIT {
                    queue.push_back((entry.path, depth + 1));
                } else {
                    partial = true;
                }
            }
        }
        if result.entries.len() == DISCOVERY_LIMIT {
            break;
        }
    }
    result.entries.sort_by(|a, b| a.path.cmp(&b.path));
    if partial || !queue.is_empty() {
        result.warning = Some(format!(
            "搜索结果可能不完整（最多 {DISCOVERY_LIMIT} 个目录／工程、{DEPTH_LIMIT} 层；也可能有目录不可读）"
        ));
    }
    result
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Filter {
    #[default]
    All,
    Images,
    Video,
    Audio,
    Projects,
}

impl Filter {
    fn accepts(self, kind: Kind) -> bool {
        kind == Kind::Folder
            || match self {
                Self::All => true,
                Self::Images => kind == Kind::Image,
                Self::Video => kind == Kind::Video,
                Self::Audio => kind == Kind::Audio,
                Self::Projects => kind == Kind::Project,
            }
    }
}

#[derive(Clone, Default)]
struct Browser {
    project: Option<PathBuf>,
    directory: Option<PathBuf>,
    candidates: Listing,
    tree_open: bool,
    filter: Filter,
    dirs: BTreeMap<PathBuf, Listing>,
    previews: BTreeMap<PathBuf, (u64, Option<e::TextureHandle>)>,
    clock: u64,
}

pub(super) fn show(app: &mut Studio, ui: &mut Ui) -> Result<()> {
    let id = ui.make_persistent_id("project-file-browser");
    let mut state = ui
        .data_mut(|data| data.remove_temp::<Browser>(id))
        .unwrap_or_default();
    let mut open = None;
    ui.horizontal_wrapped(|ui| {
        if ui.button("打开工程文件…").clicked() {
            open = rfd::FileDialog::new()
                .add_filter("动画工程", &["aaproj", "anime", "aapack"])
                .pick_file();
        }
        if ui.button("发现目录中的工程…").clicked() {
            let mut picker = rfd::FileDialog::new();
            if let Some(dir) = &state.directory {
                picker = picker.set_directory(dir);
            }
            if let Some(dir) = picker.pick_folder() {
                state.candidates = discover(&dir);
                state.directory = Some(dir);
            }
        }
        if !app.doc.path.as_os_str().is_empty() && ui.button("工程文件树").clicked() {
            state.tree_open = true;
        }
    });
    if let Some(root) = &state.directory {
        ui.horizontal_wrapped(|ui| {
            ui.weak(root.display().to_string());
            if ui.button("重新扫描").clicked() {
                state.candidates = discover(root);
            }
            if ui.button("收起结果").clicked() {
                state.candidates = Listing::default();
            }
        });
        if let Some(msg) = &state.candidates.warning {
            ui.weak(msg);
        }
        e::ScrollArea::vertical()
            .id_salt("found-projects")
            .max_height(144.)
            .show(ui, |ui| {
                if state.candidates.entries.is_empty() {
                    ui.weak("无工程结果");
                }
                for entry in &state.candidates.entries {
                    let relative = entry.path.strip_prefix(root).unwrap_or(&entry.path);
                    if ui
                        .link(relative.display().to_string())
                        .on_hover_text(entry.path.display().to_string())
                        .clicked()
                    {
                        open = Some(entry.path.clone());
                    }
                }
            });
    }
    let project = (!app.doc.path.as_os_str().is_empty()).then_some(&app.doc.path);
    if state.project.as_ref() != project {
        state.project = project.cloned();
        state.dirs.clear();
        state.previews.clear();
    }
    let mut tree_open = state.tree_open;
    if tree_open && project.is_some() {
        e::Window::new("工程文件树")
            .id(id.with("window"))
            .open(&mut tree_open)
            .default_width(525.)
            .show(ui.ctx(), |ui| {
                ui.weak(app.doc.root().display().to_string());
                ui.horizontal_wrapped(|ui| {
                    for (filter, label) in [
                        (Filter::All, "全部"),
                        (Filter::Images, "图片"),
                        (Filter::Video, "视频"),
                        (Filter::Audio, "音频"),
                        (Filter::Projects, "工程"),
                    ] {
                        ui.selectable_value(&mut state.filter, filter, label);
                    }
                    if ui.button("刷新目录和预览").clicked() {
                        state.dirs.clear();
                        state.previews.clear();
                    }
                });
                e::ScrollArea::vertical().max_height(490.).show(ui, |ui| {
                    let mut decode_budget = 2;
                    let mut read_budget = 4;
                    tree(
                        ui,
                        &mut state,
                        app.doc.root(),
                        0,
                        &mut decode_budget,
                        &mut read_budget,
                        &mut open,
                    );
                });
            });
    }
    state.tree_open = tree_open;
    ui.data_mut(|data| data.insert_temp(id, state));
    if let Some(path) = open {
        app.open(&path, false)?;
        app.confirm = false;
    }
    Ok(())
}

fn tree(
    ui: &mut Ui,
    state: &mut Browser,
    dir: &Path,
    depth: usize,
    decodes: &mut usize,
    reads: &mut usize,
    open: &mut Option<PathBuf>,
) {
    if depth > DEPTH_LIMIT {
        ui.weak("已到展开深度上限");
        return;
    }
    if !state.dirs.contains_key(dir) {
        if state.dirs.len() >= DISCOVERY_LIMIT {
            ui.weak("已到目录缓存上限，请刷新后继续浏览");
            return;
        }
        if *reads == 0 {
            ui.ctx().request_repaint();
            return;
        }
        *reads -= 1;
        state.dirs.insert(dir.to_owned(), read_dir(dir));
    }
    let listing = state.dirs[dir].clone();
    if let Some(warning) = listing.warning {
        ui.weak(warning);
    }
    let mut matches = false;
    for entry in listing.entries {
        if !state.filter.accepts(entry.kind) {
            continue;
        }
        matches = true;
        let label = name(&entry.path);
        if entry.kind == Kind::Folder {
            e::CollapsingHeader::new(format!("▸ {label}"))
                .id_salt(&entry.path)
                .show(ui, |ui| {
                    tree(ui, state, &entry.path, depth + 1, decodes, reads, open);
                });
        } else {
            ui.horizontal(|ui| match entry.kind {
                Kind::Project => {
                    if ui
                        .link(label)
                        .on_hover_text(entry.path.display().to_string())
                        .clicked()
                    {
                        *open = Some(entry.path.clone());
                    }
                }
                Kind::Image => {
                    let (space, _) = ui.allocate_exact_size(vec2(64., 48.), Sense::hover());
                    if ui.is_rect_visible(space) {
                        if let Some(texture) = preview(ui, state, &entry.path, decodes) {
                            let size = texture.resolution_vec2();
                            let scale = (space.width() / size.x)
                                .min(space.height() / size.y)
                                .min(1.);
                            ui.painter().image(
                                texture.id(),
                                Rect::from_center_size(space.center(), size * scale),
                                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                                C::WHITE,
                            );
                        } else {
                            ui.painter()
                                .rect_filled(space, 4., ui.visuals().faint_bg_color);
                        }
                    }
                    ui.label(label)
                        .on_hover_text(entry.path.display().to_string());
                }
                kind => {
                    let tag = match kind {
                        Kind::Video => "视频",
                        Kind::Audio => "音频",
                        _ => "文件",
                    };
                    ui.label(format!("{tag} · {label}"))
                        .on_hover_text(entry.path.display().to_string());
                }
            });
        }
    }
    if !matches {
        ui.weak("此目录无匹配文件");
    }
}

fn preview(
    ui: &Ui,
    state: &mut Browser,
    path: &Path,
    budget: &mut usize,
) -> Option<e::TextureHandle> {
    state.clock = state.clock.wrapping_add(1);
    if let Some((used, texture)) = state.previews.get_mut(path) {
        *used = state.clock;
        return texture.clone();
    }
    if *budget == 0 {
        ui.ctx().request_repaint();
        return None;
    }
    *budget -= 1;
    if state.previews.len() >= THUMB_LIMIT
        && let Some(key) = state
            .previews
            .iter()
            .min_by_key(|(_, (used, _))| *used)
            .map(|(key, _)| key.clone())
    {
        state.previews.remove(&key);
    }
    let texture = thumbnail(path).map(|img| {
        ui.ctx()
            .load_texture(path.display().to_string(), img, e::TextureOptions::LINEAR)
    });
    state
        .previews
        .insert(path.to_owned(), (state.clock, texture.clone()));
    texture
}

fn thumbnail(path: &Path) -> Option<e::ColorImage> {
    if fs::metadata(path).ok()?.len() > 32 * 1024 * 1024 {
        return None;
    }
    let mut reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?.thumbnail(64, 48).into_rgba8();
    Some(e::ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_nested_projects_and_filters_media_case_insensitively() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        fs::create_dir(root.join("nested"))?;
        for name in [
            "nested/clip.ANIME",
            "other.aaproj",
            "pic.PNG",
            "sound.FLAC",
            "video.MP4",
            "ignore.txt",
        ] {
            fs::write(root.join(name), [])?;
        }
        let projects = discover(root);
        assert!(projects.warning.is_none());
        assert_eq!(
            projects
                .entries
                .iter()
                .map(|p| name(&p.path))
                .collect::<Vec<_>>(),
            ["clip.ANIME", "other.aaproj"]
        );
        let images = read_dir(root)
            .entries
            .into_iter()
            .filter(|o| Filter::Images.accepts(o.kind))
            .map(|o| name(&o.path))
            .collect::<Vec<_>>();
        assert_eq!(images, ["nested", "pic.PNG"]);
        assert!(Filter::Audio.accepts(file_kind(Path::new("sound.FLAC"))));
        assert!(Filter::Video.accepts(file_kind(Path::new("video.MP4"))));
        assert!(!Filter::Projects.accepts(Kind::Video));
        Ok(())
    }

    #[test]
    fn thumbnails_are_bounded_and_invalid_images_do_not_break_browsing() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let picture = dir.path().join("wide.png");
        image::RgbaImage::from_pixel(160, 80, image::Rgba([255, 0, 0, 255])).save(&picture)?;
        assert_eq!(thumbnail(&picture).unwrap().resolution(), [64, 32]);
        fs::write(&picture, b"not an image")?;
        assert!(thumbnail(&picture).is_none());
        Ok(())
    }
}
