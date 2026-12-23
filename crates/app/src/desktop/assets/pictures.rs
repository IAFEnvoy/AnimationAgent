use super::*;
use sha2::{Digest, Sha256};
use std::{fs, time::SystemTime};

const SIDE: u32 = 192;
const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "apng"];

pub(super) fn is_image(path: &Path) -> bool {
    IMAGE_EXTS.contains(&extension(path).as_str())
}

pub(super) fn extension(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}

pub(super) fn read_image(path: &Path) -> Result<image::DynamicImage> {
    let mut reader = image::ImageReader::open(path)?.with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    Ok(reader.decode()?)
}

pub(super) fn store_image(project: &Path, path: &Path) -> Result<(String, [u32; 2])> {
    let img = read_image(path)?;
    let url = crate::media::write_asset(project, &fs::read(path)?, &extension(path))?;
    Ok((url, [img.width(), img.height()]))
}

pub(super) fn pick_image() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .add_filter("图片", IMAGE_EXTS)
        .pick_file()
}

pub(super) fn cover(v: &V, expression: bool) -> &str {
    let custom = st(v, "stillFrameCustomUrl");
    if (v["type"] == "video" || v["stillFrameSource"] == "custom") && !custom.is_empty() {
        return custom;
    }
    let frames = arr(
        v,
        if expression {
            "speakingFrames"
        } else {
            "frames"
        },
    );
    if v["stillFrameSource"] == "frame"
        && let Some(frame) = frames.get(v["stillFrameIndex"].as_u64().unwrap_or(0) as usize)
    {
        return st(frame, "url");
    }
    if expression {
        return st(&v["defaultFrame"], "url");
    }
    for key in ["url", "backgroundImage", "path"] {
        let value = st(v, key);
        if !value.is_empty() {
            return value;
        }
    }
    frames.first().map_or("", |v| st(v, "url"))
}

fn modified_key(path: &Path, metadata: &fs::Metadata) -> String {
    let mut h = Sha256::new();
    h.update(b"AnimationAgent thumbnail v1 192");
    h.update(path.as_os_str().as_encoded_bytes());
    h.update(metadata.len().to_le_bytes());
    for stamp in [metadata.modified(), metadata.created()] {
        if let Ok(t) = stamp {
            h.update(format!("{:?}", t.duration_since(SystemTime::UNIX_EPOCH)));
        }
    }
    format!("{:x}", h.finalize())
}

fn cache_file(key: &str) -> Option<PathBuf> {
    let dir = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".cache")))
    }?;
    Some(
        dir.join("AnimationAgent")
            .join("asset-thumbnails-v1")
            .join(format!("{key}.png")),
    )
}

fn load_thumbnail(path: &Path, disk: Option<&Path>) -> Option<image::DynamicImage> {
    disk.and_then(|p| read_image(p).ok())
        .filter(|im| im.width() <= SIDE && im.height() <= SIDE)
        .or_else(|| {
            let im = if path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("svg"))
            {
                image::DynamicImage::ImageRgba8(
                    crate::project::imports::svg::load_scaled(path, SIDE).ok()?,
                )
            } else {
                read_image(path).ok()?.thumbnail(SIDE, SIDE)
            };
            if let Some(out) = disk
                && let Some(dir) = out.parent()
                && fs::create_dir_all(dir).is_ok()
                && let Ok(mut temp) = tempfile::NamedTempFile::new_in(dir)
                && im
                    .write_to(temp.as_file_mut(), image::ImageFormat::Png)
                    .is_ok()
            {
                let _ = temp.persist(out);
            }
            Some(im)
        })
}

pub(super) fn thumbnail(ui: &mut Ui, root: &Path, url: &str, side: f32) {
    if !url.is_empty()
        && let Ok(path) = crate::render::resolve(root, url)
    {
        file_thumbnail(ui, &path, side);
    }
}

type ThumbnailJob = (String, PathBuf, e::Context);
struct ThumbnailQueue {
    send: std::sync::mpsc::SyncSender<ThumbnailJob>,
    done: std::sync::mpsc::Receiver<(String, Option<e::ColorImage>)>,
    pending: std::collections::HashSet<String>,
    ready: Vec<(String, Option<e::TextureHandle>)>,
}
impl Default for ThumbnailQueue {
    fn default() -> Self {
        let (send, jobs) = std::sync::mpsc::sync_channel::<ThumbnailJob>(32);
        let (results, done) = std::sync::mpsc::channel();
        let _ = std::thread::Builder::new()
            .name("aa-thumbnails".into())
            .spawn(move || {
                while let Ok((key, path, ctx)) = jobs.recv() {
                    let image = load_thumbnail(&path, cache_file(&key).as_deref()).map(|im| {
                        let rgba = im.into_rgba8();
                        e::ColorImage::from_rgba_unmultiplied(
                            [rgba.width() as usize, rgba.height() as usize],
                            rgba.as_raw(),
                        )
                    });
                    if results.send((key, image)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
        Self {
            send,
            done,
            pending: Default::default(),
            ready: Vec::new(),
        }
    }
}
#[derive(Clone, Default)]
struct Textures(std::sync::Arc<std::sync::Mutex<ThumbnailQueue>>);

pub(super) fn file_thumbnail(ui: &mut Ui, path: &Path, side: f32) {
    let Ok(meta) = fs::metadata(path) else {
        ui.weak("图片不可用");
        return;
    };
    let key = modified_key(path, &meta);
    let id = e::Id::unique("asset-thumbnails-v1");
    let textures = ui.data_mut(|d| {
        if let Some(t) = d.get_temp::<Textures>(id) {
            return t;
        }
        let t = Textures::default();
        d.insert_temp(id, t.clone());
        t
    });
    let mut queue = textures.0.lock().unwrap();
    while let Ok((name, image)) = queue.done.try_recv() {
        queue.pending.remove(&name);
        let texture = image.map(|im| ui.ctx().load_texture(&name, im, e::TextureOptions::LINEAR));
        queue.ready.push((name, texture));
        if queue.ready.len() > 256 {
            queue.ready.remove(0);
        }
    }
    if let Some(i) = queue.ready.iter().position(|(k, _)| *k == key) {
        let entry = queue.ready.remove(i);
        let cached = entry.1.clone();
        queue.ready.push(entry);
        drop(queue);
        if let Some(tex) = cached {
            let size = tex.resolution_vec2();
            ui.image((tex.id(), size * (side / size.x.max(size.y)).min(1.)));
        } else {
            ui.weak("图片不可用");
        }
        return;
    }
    if !queue.pending.contains(&key) {
        match queue
            .send
            .try_send((key.clone(), path.to_owned(), ui.ctx().clone()))
        {
            Ok(()) => {
                queue.pending.insert(key);
            }
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                ui.weak("图片不可用");
                return;
            }
            Err(std::sync::mpsc::TrySendError::Full(_)) => {} // Retry visible rows on the worker's next repaint.
        }
    }
    ui.allocate_space(e::vec2(side, side));
}

pub(super) fn set_still(item: &mut V, expression: bool, index: Option<usize>, url: &str) {
    if let Some(i) = index {
        item["stillFrameSource"] = json!("frame");
        item["stillFrameIndex"] = json!(i);
        item.as_object_mut().unwrap().remove("stillFrameCustomUrl");
    } else {
        item["stillFrameSource"] = json!("custom");
        item["stillFrameCustomUrl"] = json!(url);
        item.as_object_mut().unwrap().remove("stillFrameIndex");
    }
    if expression {
        item["defaultFrame"] = json!({"id":uid(),"url":url});
    } else {
        item["url"] = json!(url);
    }
}

pub(super) fn editor(
    ui: &mut Ui,
    project: &Path,
    root: &Path,
    item: &mut V,
    expression: bool,
) -> Result<()> {
    if item["type"] == "video" {
        let mut repeat = item["loop"] != false;
        if ui.checkbox(&mut repeat, "循环视频").changed() {
            item["loop"] = json!(repeat);
        }
        ui.weak(format!(
            "视频 · {:.2} 秒 · 在对象属性中设置原声",
            item["durationMs"].as_f64().unwrap_or_default() / 1000.
        ));
        return Ok(());
    }
    let frames = if expression {
        "speakingFrames"
    } else {
        "frames"
    };
    if expression {
        inspector::choice(ui, item, "blendMode", "混合", batch::BLENDS);
    }
    if ui.small_button("替换独立静止图").clicked()
        && let Some(path) = pick_image()
    {
        let (url, size) = store_image(project, &path)?;
        set_still(item, expression, None, &url);
        if !expression {
            item["aaSize"] = json!(size);
        }
    }
    if ui.small_button("追加序列帧").clicked()
        && let Some(mut paths) = rfd::FileDialog::new()
            .add_filter("序列帧", IMAGE_EXTS)
            .pick_files()
    {
        paths.sort();
        let mut added = Vec::new();
        for path in paths {
            let (url, size) = store_image(project, &path)?;
            if cover(item, expression).is_empty() {
                set_still(item, expression, Some(0), &url);
                if !expression {
                    item["aaSize"] = json!(size);
                }
            }
            added.push(json!({"id":uid(),"url":url}));
        }
        for frame in added {
            push(item, frames, frame);
        }
        if !expression && !arr(item, frames).is_empty() {
            item["type"] = json!("animation");
        }
    }
    if !arr(item, frames).is_empty() {
        inspector::num(
            ui,
            item,
            if expression { "speakingFps" } else { "fps" },
            "帧率",
            if expression { 12. } else { 25. },
            1.,
            120.,
            1.,
        );
        inspector::check(
            ui,
            item,
            if expression { "speakingLoop" } else { "loop" },
            "循环",
            true,
        );
    }
    let mut edit = None;
    e::ScrollArea::vertical().max_height(140.).show(ui, |ui| {
        for (i, frame) in arr(item, frames).iter().enumerate() {
            ui.push_id(i, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("帧 {}", i + 1))
                        .on_hover_text(st(frame, "url"));
                    if ui.small_button("设为静止帧").clicked() {
                        edit = Some((i, 0));
                    }
                    if i > 0 && ui.small_button("上移").clicked() {
                        edit = Some((i, 1));
                    }
                    if ui.small_button("移除帧").clicked() {
                        edit = Some((i, 2));
                    }
                })
            });
        }
    });
    if let Some((i, op)) = edit {
        let still = cover(item, expression).to_owned();
        if op == 0 {
            let url = st(&item[frames][i], "url").to_owned();
            set_still(item, expression, Some(i), &url);
        } else {
            let list = item[frames].as_array_mut().unwrap();
            if op == 1 {
                list.swap(i, i - 1);
            } else {
                list.remove(i);
            }
            if item["stillFrameSource"] == "frame" {
                let new = arr(item, frames).iter().position(|f| f["url"] == still);
                set_still(item, expression, new, &still);
            }
            if !expression && arr(item, frames).is_empty() {
                item["type"] = json!("static");
            }
        }
    }
    preview(ui, root, item, expression);
    Ok(())
}

pub(super) fn preview_url(v: &V, expression: bool, elapsed: Option<f32>) -> &str {
    let Some(time) = elapsed else {
        return cover(v, expression);
    };
    let key = if expression {
        "speakingFrames"
    } else {
        "frames"
    };
    let frames = arr(v, key);
    if frames.is_empty() {
        return cover(v, expression);
    }
    let fps = n(
        v,
        if expression { "speakingFps" } else { "fps" },
        if expression { 12. } else { 25. },
    );
    let repeat = v[if expression { "speakingLoop" } else { "loop" }] != false;
    let index = crate::render::animation_frame(v, frames, time, fps, repeat, true);
    st(&frames[index], "url")
}

pub(super) fn preview(ui: &mut Ui, root: &Path, item: &V, expression: bool) {
    let r = ui.add_enabled(
        !arr(
            item,
            if expression {
                "speakingFrames"
            } else {
                "frames"
            },
        )
        .is_empty(),
        e::Button::new("按住播放"),
    );
    let id = r.id.with("held-since");
    let elapsed = if r.is_pointer_button_down_on() {
        let time = ui.input(|i| i.time);
        let start = ui.data_mut(|d| *d.get_temp_mut_or_insert_with(id, || time));
        ui.ctx().request_repaint();
        Some(((time - start) * 1000.) as f32)
    } else {
        ui.data_mut(|d| d.remove::<f64>(id));
        None
    };
    thumbnail(ui, root, preview_url(item, expression, elapsed), 150.);
}

pub(super) fn remove_materials(
    symbol: &mut V,
    selected: &BTreeSet<String>,
    used: &BTreeSet<String>,
) -> (usize, usize) {
    let Some(list) = symbol.get_mut("materials").and_then(V::as_array_mut) else {
        return (0, 0);
    };
    let mut blocked = 0;
    let before = list.len();
    list.retain(|item| {
        let id = st(item, "id");
        if !selected.contains(id) {
            return true;
        }
        if used.contains(id) {
            blocked += 1;
            return true;
        }
        false
    });
    let removed = before - list.len();
    let current = symbol["currentMaterialId"].clone();
    if !arr(symbol, "materials").iter().any(|m| m["id"] == current) {
        symbol["currentMaterialId"] = arr(symbol, "materials")
            .first()
            .map_or(V::Null, |m| m["id"].clone());
    }
    (removed, blocked)
}

pub(super) fn symbols(ui: &mut Ui, d: &mut Document, status: &mut String) -> Result<()> {
    let Some(i) = d.selected().filter(|i| d.objs()[*i]["type"] == "symbol") else {
        return Ok(());
    };
    let root = d.root().to_owned();
    let project = d.asset_path();
    let key = d.object.clone();
    let used = arr(d.scene(), "script")
        .iter()
        .flat_map(|b| arr(b, "actions"))
        .filter(|a| a["target"] == key && a["type"] == "set_material")
        .map(|a| st(&a["params"], "materialId").to_owned())
        .collect();
    let symbol = &mut d.scene_mut()["setup"]["objects"][i];
    e::CollapsingHeader::new("选中元件 · 素材管理")
        .id_salt(&key)
        .show(ui, |ui| -> Result<()> {
            let scope = ui.make_persistent_id(&key);
            if ui.small_button("添加元件素材").clicked()
                && let Some(path) = pick_image()
            {
                let (url, size) = store_image(&project, &path)?;
                let id = uid();
                let name = path.file_stem().unwrap_or_default().to_string_lossy();
                push(
                    symbol,
                    "materials",
                    json!({"id":id,"name":name,"type":"static","url":url,"aaSize":size}),
                );
                symbol["currentMaterialId"] = json!(id);
            }
            let current = st(symbol, "currentMaterialId").to_owned();
            let ids = arr(symbol, "materials")
                .iter()
                .map(|m| st(m, "id").to_owned())
                .collect::<Vec<_>>();
            let mut selected = ui
                .data(|d| d.get_temp::<BTreeSet<String>>(scope))
                .unwrap_or_default();
            selected.retain(|id| ids.contains(id));
            ui.horizontal_wrapped(|ui| {
                if ui.small_button("全选").clicked() {
                    selected.extend(ids.iter().cloned());
                }
                if ui.small_button("反选").clicked() {
                    invert(&mut selected, &ids);
                }
                if ui
                    .add_enabled(
                        !selected.is_empty(),
                        e::Button::new(format!("移除选中 ({})", selected.len())),
                    )
                    .clicked()
                    && confirm_remove(selected.len())
                {
                    let (removed, blocked) = remove_materials(symbol, &selected, &used);
                    *status = format!("已移除 {removed} 项；{blocked} 项仍被剧本动作引用");
                }
            });
            for id in ids {
                let Some(mat) = symbol["materials"]
                    .as_array_mut()
                    .and_then(|v| v.iter_mut().find(|m| m["id"] == id))
                else {
                    selected.remove(&id);
                    continue;
                };
                let mut activate = false;
                ui.push_id(&id, |ui| -> Result<()> {
                    ui.horizontal_wrapped(|ui| {
                        let mut mark = selected.contains(&id);
                        ui.checkbox(&mut mark, "");
                        if mark {
                            selected.insert(id.clone());
                        } else {
                            selected.remove(&id);
                        }
                        thumbnail(ui, &root, cover(mat, false), 36.);
                        activate = ui
                            .selectable_label(id == current, st(mat, "name"))
                            .clicked();
                    });
                    ui.collapsing("编辑 / 播放", |ui| {
                        inspector::text(ui, mat, "name", "名称", false);
                        editor(ui, &project, &root, mat, false)
                    })
                    .body_returned
                    .transpose()?;
                    Ok(())
                })
                .inner?;
                if activate {
                    symbol["currentMaterialId"] = json!(id);
                }
            }
            ui.data_mut(|d| d.insert_temp(scope, selected));
            Ok(())
        })
        .body_returned
        .transpose()?;
    Ok(())
}

#[cfg(test)]
#[test]
fn thumbnail_persists_and_replacement_uses_a_new_key() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let old = dir.path().join("old.png");
    let new = dir.path().join("replacement.png");
    let black = image::RgbaImage::from_pixel(400, 200, image::Rgba([0, 0, 0, 255]));
    let red = image::RgbaImage::from_pixel(400, 200, image::Rgba([255, 0, 0, 255]));
    black.save(&old)?;
    red.save(&new)?;
    let old_key = modified_key(&old, &fs::metadata(&old)?);
    let new_key = modified_key(&new, &fs::metadata(&new)?);
    assert_ne!(old_key, new_key);
    let out = dir.path().join(format!("{old_key}.png"));
    let thumb = load_thumbnail(&old, Some(&out)).context("缺少缩略图")?;
    assert_eq!([thumb.width(), thumb.height()], [192, 96]);
    assert!(out.is_file());
    fs::remove_file(&old)?;
    assert_eq!(
        load_thumbnail(&old, Some(&out)).unwrap().into_rgba8(),
        thumb.into_rgba8()
    );
    let out = dir.path().join(format!("{new_key}.png"));
    let thumb = load_thumbnail(&new, Some(&out)).context("缺少替换图缩略图")?;
    assert_eq!(thumb.into_rgba8().get_pixel(0, 0).0, [255, 0, 0, 255]);
    Ok(())
}

#[test]
fn thumbnail_worker_decodes_and_survives_bad_input() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("preview.png");
    image::RgbaImage::new(384, 192).save(&file)?;
    let queue = ThumbnailQueue::default();
    for (path, valid) in [(dir.path().join("missing"), false), (file, true)] {
        let key = format!("{:x}", Sha256::digest(path.as_os_str().as_encoded_bytes()));
        queue
            .send
            .try_send((key.clone(), path, e::Context::default()))
            .map_err(|_| anyhow::anyhow!("thumbnail worker unavailable"))?;
        let (actual, result) = queue
            .done
            .recv_timeout(std::time::Duration::from_secs(10))?;
        assert_eq!(actual, key);
        assert_eq!(result.map(|im| im.resolution()), valid.then_some([192, 96]));
        if let Some(cache) = cache_file(&key) {
            let _ = fs::remove_file(cache);
        }
    }
    Ok(())
}
