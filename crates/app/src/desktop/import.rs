use super::*;
use crate::project::imports::media_index::{Entry, Selection, Source};
use crate::project::imports::{Batch, Item, ZipDirectory};
use std::num::NonZeroU32;
mod library;
pub(super) use library::{
    Picker,
    mounts::{Mounts, Placement, SymbolDrag},
};
pub(super) fn advanced(path: &Path) -> bool {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_lowercase()
        .as_str()
    {
        "zip" | "swf" | "psd" | "fla" | "xfl" | "apng" | "gif" | "json" | "lottie" | "svg"
        | "mp4" | "mov" | "webm" | "mkv" | "m4v" => true,
        "xml" => path
            .file_name()
            .is_some_and(|f| f.eq_ignore_ascii_case("DOMDocument.xml")),
        "png" | "webp" => {
            use std::io::Read;
            let mut header = [0; 64];
            let Ok(mut f) = std::fs::File::open(path) else {
                return false;
            };
            let Ok(n) = f.read(&mut header) else {
                return false;
            };
            if header.starts_with(b"RIFF") {
                return n >= 21 && &header[12..16] == b"VP8X" && header[20] & 2 != 0;
            }
            let Ok(mut file) = std::fs::File::open(path) else {
                return false;
            };
            use std::io::{Seek, SeekFrom};
            if file.seek(SeekFrom::Start(8)).is_err() {
                return false;
            }
            for _ in 0..1024 {
                let mut h = [0; 8];
                if file.read_exact(&mut h).is_err() {
                    break;
                }
                match &h[4..] {
                    b"acTL" => return true,
                    b"IDAT" | b"IEND" => break,
                    _ => {}
                }
                if file
                    .seek(SeekFrom::Current(
                        u32::from_be_bytes(h[..4].try_into().unwrap()) as i64 + 4,
                    ))
                    .is_err()
                {
                    break;
                }
            }
            false
        }
        _ => path.is_dir() && path.join("DOMDocument.xml").is_file(),
    }
}
struct ArtPreview {
    rows: Vec<(String, Option<bool>)>,
    choices: Vec<bool>,
    apply: Box<dyn FnOnce(&mut Document, &[bool]) -> Result<String> + Send>,
}
impl ArtPreview {
    fn show(&mut self, ui: &mut Ui) -> (bool, bool) {
        ui.set_width(550.);
        ui.heading("共享元件外观差异");
        ui.label("勾选即使用源版外观。冲突默认保留本地；不增删分件，不改名称、位置、层级及动作。");
        if self.rows.is_empty() {
            ui.label("没有外观差异。");
        }
        ui.horizontal(|ui| {
            if ui.button("仅选安全更新").clicked() {
                for (choice, (_, default)) in self.choices.iter_mut().zip(&self.rows) {
                    *choice = default.unwrap_or(false);
                }
            }
            if ui.button("清空选择").clicked() {
                self.choices.fill(false);
            }
        });
        e::ScrollArea::vertical().max_height(350.).show(ui, |ui| {
            for ((label, default), choice) in self.rows.iter().zip(&mut self.choices) {
                if default.is_some() {
                    ui.checkbox(choice, label.as_str());
                } else {
                    ui.label(label.as_str());
                }
            }
        });
        let count = self.choices.iter().filter(|&&v| v).count();
        ui.horizontal(|ui| {
            let apply = ui
                .add_enabled(count > 0, e::Button::new(format!("应用所选 {count} 项")))
                .clicked();
            (apply, ui.button("返回").clicked())
        })
        .inner
    }
}
pub(super) struct Dialog {
    preview: Option<ArtPreview>,
    batch: Batch,
    source: usize,
    scenes: bool,
    all_episodes: bool,
    settings: bool,
    place: bool,
    insert: bool,
    fps: f32,
    query: String,
    thumbs: Vec<Option<e::TextureHandle>>,
}
impl Dialog {
    pub(super) fn new(batch: Batch, source: usize) -> Self {
        let layers = batch.layered();
        Self {
            preview: None,
            all_episodes: false,
            scenes: !batch.stages.is_empty(),
            settings: false,
            insert: false,
            place: layers || batch.items.len() == 1,
            source: if layers { 0 } else { source },
            thumbs: vec![None; batch.items.len()],
            query: String::new(),
            batch,
            fps: 10.,
        }
    }
}
fn matches_item(item: &Item, query: &str) -> bool {
    item.name.to_lowercase().contains(query) || item.origin.to_lowercase().contains(query)
}

fn preview_item(
    ui: &mut Ui,
    index: usize,
    item: &mut Item,
    thumb: &mut Option<e::TextureHandle>,
    label: &str,
    fps: f32,
    total_plays: Option<NonZeroU32>,
) {
    ui.push_id(index, |ui| {
        ui.horizontal(|ui| {
            ui.checkbox(&mut item.checked, "");
            let size = vec2(50., 50.);
            if ui.is_rect_visible(e::Rect::from_min_size(ui.next_widget_position(), size)) {
                let t = thumb.get_or_insert_with(|| {
                    let im = &item.thumb;
                    ui.ctx().load_texture(
                        format!("import{index}"),
                        e::ColorImage::from_rgba_unmultiplied(
                            [im.width() as usize, im.height() as usize],
                            im.as_raw(),
                        ),
                        Default::default(),
                    )
                });
                ui.add(
                    e::Image::new(&*t)
                        .fit_to_exact_size(size)
                        .maintain_aspect_ratio(true),
                );
            } else {
                ui.allocate_space(size);
            }
            ui.vertical(|ui| {
                ui.add(e::Label::new(label).truncate());
                let [w, h] = item.first().size;
                let mut details = format!("{} · {w}×{h}", item.origin);
                if matches!(item.origin.as_str(), "视频" | "透明视频") {
                    details.push_str(&format!(" · {:.2} 秒", item.duration() / 1000.));
                }
                if item.len() > 1 {
                    let duration = if item.origin == "PNG 序列" {
                        item.len() as f32 * 1000. / fps
                    } else {
                        item.duration()
                    };
                    details.push_str(&format!(" · {} 帧 · 每轮 {duration:.0} ms", item.len()));
                    if let Some(plays) = total_plays {
                        details.push_str(&format!(" · 共播放 {plays} 次"));
                    } else if matches!(item.origin.as_str(), "GIF" | "APNG" | "WebP") {
                        details.push_str(" · 无限循环");
                    }
                }
                ui.weak(details);
            });
        });
    });
}

struct ZipPreview<'a> {
    items: &'a mut [Item],
    plays: &'a std::collections::BTreeMap<usize, NonZeroU32>,
    thumbs: &'a mut [Option<e::TextureHandle>],
    matches: &'a [bool],
    fps: f32,
}
impl ZipPreview<'_> {
    fn filter_directory(
        dir: &ZipDirectory,
        query: &str,
        parent_match: bool,
        matches: &mut [bool],
        in_zip: &mut [bool],
    ) {
        let matched = parent_match || dir.name.to_lowercase().contains(query);
        for image in &dir.images {
            in_zip[image.item] = true;
            matches[image.item] |= matched || image.name.to_lowercase().contains(query);
        }
        for child in &dir.directories {
            Self::filter_directory(child, query, matched, matches, in_zip);
        }
    }

    fn directory(&mut self, ui: &mut Ui, dir: &mut ZipDirectory, id: usize, searching: bool) {
        if searching {
            let mut matched = false;
            dir.visit(&mut |d| matched |= d.images.iter().any(|i| self.matches[i.item]));
            if !matched {
                return;
            }
        }
        e::CollapsingHeader::new(format!("📁 {}", dir.name))
            .id_salt(("zip_dir", id))
            .default_open(true)
            .show(ui, |ui| {
                if !dir.images.is_empty() {
                    let candidates = dir.sequence_candidates(self.items).count();
                    ui.horizontal_wrapped(|ui| {
                        if ui.small_button("选本目录").clicked() {
                            for image in &dir.images {
                                if self.matches[image.item] {
                                    self.items[image.item].checked = true;
                                }
                            }
                        }
                        if ui.small_button("取消本目录").clicked() {
                            for image in &dir.images {
                                if self.matches[image.item] {
                                    self.items[image.item].checked = false;
                                }
                            }
                        }
                        if candidates >= 2 {
                            ui.selectable_value(&mut dir.as_sequence, false, "单图");
                            ui.selectable_value(&mut dir.as_sequence, true, "目录序列");
                        }
                    });
                    if dir.as_sequence {
                        let frames = dir
                            .sequence_candidates(self.items)
                            .filter(|&i| self.items[i].checked)
                            .count();
                        ui.weak(if frames >= 2 {
                            format!(
                                "{frames} 帧 · {:.0} ms · 只合并本目录选中的静态图",
                                frames as f32 * 1000. / self.fps
                            )
                        } else {
                            "至少选择 2 张静态图；动态图始终单独导入".into()
                        });
                    }
                    for image in &dir.images {
                        let index = image.item;
                        if self.matches[index] {
                            preview_item(
                                ui,
                                index,
                                &mut self.items[index],
                                &mut self.thumbs[index],
                                &image.name,
                                self.fps,
                                self.plays.get(&index).copied(),
                            );
                        }
                    }
                }
                for (index, child) in dir.directories.iter_mut().enumerate() {
                    self.directory(ui, child, index, searching);
                }
            });
    }
}

impl Studio {
    pub(super) fn begin_import(&mut self, paths: Vec<PathBuf>, sequence: bool) {
        self.stop();
        self.status = "正在解析素材…".into();
        self.job(move || {
            let mut batch = Batch::load(paths.clone(), sequence)?;
            if let [path] = paths.as_slice() {
                batch.bind_xfl_source(path);
            }
            Ok(Finished::Import(batch))
        });
    }
    pub(super) fn import_dialog(&mut self, ui: &mut Ui) -> Result<()> {
        self.media_dialog(ui);
        let Some(d) = self.importing.as_mut() else {
            return Ok(());
        };
        let mut apply = false;
        if let Some(preview) = &mut d.preview {
            let mut back = false;
            let resp = e::Modal::new(e::Id::unique("art preview")).show(ui.ctx(), |ui| {
                (apply, back) = preview.show(ui);
            });
            if apply {
                let preview = d.preview.take().unwrap();
                self.status = (preview.apply)(&mut self.doc, &preview.choices)?;
                self.invalidate_stage();
                self.importing = None;
            } else if back || resp.should_close() {
                d.preview = None;
            }
            return Ok(());
        }
        let mut refresh = false;
        let mut cancel = false;
        let resp = e::Modal::new(e::Id::unique("media import"))
            .frame(egui::Frame::window(&ui.ctx().global_style()))
            .show(ui.ctx(), |ui| {
                ui.set_width(550.);
                if !d.batch.stages.is_empty() {
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut d.scenes, true, "导入为新场景");
                        if !d.batch.items.is_empty() {
                            ui.selectable_value(&mut d.scenes, false, "仅导入素材库");
                        }
                    });
                }
                if d.scenes {
                    ui.heading("追加至当前分集");
                    if d.batch.stages.iter().any(|s| {
                        s.selected
                            && arr(&s.scene["setup"], "objects")
                                .iter()
                                .any(|o| o["aaSymbol"].is_string())
                    }) {
                        ui.horizontal(|ui| {
                            refresh = ui
                                .button("预览共享元件更新…")
                                .on_hover_text(
                                    "按来源、元件标识及图层路径匹配。建议从原路径单文件重导入，不追加场景。",
                                )
                                .clicked();
                            ui.checkbox(&mut d.all_episodes, "跨全部分集（默认本集）");
                        });
                    }
                    let compatible = d
                        .batch
                        .stages
                        .iter()
                        .find(|s| s.selected)
                        .is_some_and(|s| s.exportable());
                    if !compatible {
                        d.settings = false;
                    }
                    ui.label("每个实例可单独编辑，位图资源共享。原场景保留。");
                    ui.add_enabled(
                        compatible,
                        e::Checkbox::new(
                            &mut d.settings,
                            "使用首个所选场景的尺寸与帧率（影响整个工程）",
                        ),
                    );
                    if !d.settings {
                        ui.weak("保留工程分辨率时，宽高比不同可能导致画面拉伸。");
                    }
                    e::ScrollArea::vertical()
                        .id_salt("animate_scenes")
                        .max_height(330.)
                        .show(ui, |ui| {
                            for (idx, stage) in d.batch.stages.iter_mut().enumerate() {
                                ui.push_id(idx, |ui| {
                                    ui.checkbox(&mut stage.selected, &stage.title)
                                });
                                ui.label(format!(
                                    "{} × {} · {} fps · {} 帧 · {} 个对象",
                                    stage.width,
                                    stage.height,
                                    stage.fps,
                                    stage.frames,
                                    arr(&stage.scene["setup"], "objects").len()
                                ));
                                for note in &stage.notes {
                                    ui.weak(note);
                                }
                                ui.separator();
                            }
                        });
                    ui.horizontal(|ui| {
                        let count = d.batch.stages.iter().filter(|s| s.selected).count();
                        apply = ui
                            .add_enabled(count > 0, e::Button::new(format!("导入 {count} 个场景")))
                            .clicked();
                        cancel = ui.button("取消").clicked();
                    });
                    return;
                }
                ui.heading(format!("导入素材 · 共 {} 项", d.batch.items.len()));
                if !d.batch.notices.is_empty() {
                    e::ScrollArea::vertical()
                        .id_salt("import_notes")
                        .max_height(66.)
                        .show(ui, |ui| {
                            for note in &d.batch.notices {
                                ui.weak(note);
                            }
                        });
                }
                if d.batch.items.iter().any(|i| i.origin == "SWF") {
                    ui.weak("SWF 按单层位图切换导入，仅保留整像素填充位移，忽略舞台裁切和背景。");
                }
                let single_video = d.batch.items.len() == 1
                    && matches!(d.batch.items[0].origin.as_str(), "视频" | "透明视频");
                if single_video {
                    ui.checkbox(&mut d.insert, "独立插播 · 插在当前场景之后，保留原声");
                    if d.source == 2 {
                        d.source = 0;
                    }
                }
                if d.insert {
                    ui.weak("后续场景自动顺延。插入后可在视频属性中调整入点、出点和音量。");
                }
                ui.add_enabled_ui(!d.insert, |ui| {
                    ui.horizontal(|ui| {
                        for (i, title) in ["道具", "背景", "表情"].iter().enumerate() {
                            ui.add_enabled_ui(!single_video || i != 2, |ui| {
                                ui.selectable_value(&mut d.source, i, *title);
                            });
                        }
                        ui.checkbox(&mut d.place, "同时放入当前场景");
                        if !d.batch.zip_directories.is_empty()
                            || d.batch.items.iter().any(|i| i.origin == "PNG 序列")
                        {
                            ui.add(
                                e::DragValue::new(&mut d.fps)
                                    .range(1.0..=120.)
                                    .suffix(" fps"),
                            );
                        }
                    })
                });
                if d.source == 2 {
                    ui.weak("表情默认显示首帧，说话时播放。要持续播放请选择道具。");
                }
                ui.horizontal(|ui| {
                    ui.add(e::TextEdit::singleline(&mut d.query).hint_text("筛选名称、目录或格式"));
                    if ui.button("全不选").clicked() {
                        for i in &mut d.batch.items {
                            i.checked = false;
                        }
                    }
                });
                if d.batch
                    .items
                    .iter()
                    .filter(|item| item.origin == "Lottie")
                    .take(2)
                    .count()
                    == 2
                {
                    ui.horizontal_wrapped(|ui| {
                        let selected = d
                            .batch
                            .items
                            .iter()
                            .filter(|item| item.origin == "Lottie" && item.checked)
                            .count();
                        ui.label(format!("Lottie 已选 {selected} 个动画"));
                        for (label, checked) in [("全选动画", true), ("取消动画选择", false)]
                        {
                            if ui.button(label).clicked() {
                                for item in d
                                    .batch
                                    .items
                                    .iter_mut()
                                    .filter(|item| item.origin == "Lottie")
                                {
                                    item.checked = checked;
                                }
                            }
                        }
                    });
                }
                let q = d.query.trim().to_lowercase();
                let mut matches = d
                    .batch
                    .items
                    .iter()
                    .map(|i| matches_item(i, &q))
                    .collect::<Vec<_>>();
                let mut in_zip = vec![false; matches.len()];
                for root in &d.batch.zip_directories {
                    ZipPreview::filter_directory(root, &q, false, &mut matches, &mut in_zip);
                }
                let found = matches.iter().filter(|&&m| m).count();
                if ui.button(format!("仅选筛选结果（{found}）")).clicked() {
                    for (item, &matched) in d.batch.items.iter_mut().zip(&matches) {
                        item.checked = matched;
                    }
                }
                let flat = (0..matches.len())
                    .filter(|&i| matches[i] && !in_zip[i])
                    .collect::<Vec<_>>();
                e::ScrollArea::vertical()
                    .id_salt("import_items")
                    .max_height(340.)
                    .show(ui, |ui| {
                        for index in flat {
                            let plays = d.batch.total_plays(index);
                            let item = &mut d.batch.items[index];
                            let label = item.name.clone();
                            preview_item(
                                ui,
                                index,
                                item,
                                &mut d.thumbs[index],
                                &label,
                                d.fps,
                                plays,
                            );
                        }
                        let mut preview = ZipPreview {
                            items: &mut d.batch.items,
                            plays: &d.batch.finite_plays,
                            thumbs: &mut d.thumbs,
                            matches: &matches,
                            fps: d.fps,
                        };
                        for (index, root) in d.batch.zip_directories.iter_mut().enumerate() {
                            preview.directory(ui, root, index, !q.is_empty());
                        }
                    });
                ui.horizontal(|ui| {
                    let count = d.batch.selected_count();
                    apply = ui
                        .add_enabled(count > 0, e::Button::new(format!("导入所选 {count} 项")))
                        .clicked();
                    cancel = ui.button("取消").clicked();
                });
            });
        if refresh {
            let (rows, apply) = d.batch.preview_art(&self.doc, d.all_episodes)?;
            let choices = rows
                .iter()
                .map(|(_, default)| default.unwrap_or(false))
                .collect();
            d.preview = Some(ArtPreview {
                rows,
                choices,
                apply: Box::new(apply),
            });
            return Ok(());
        }
        if apply && d.scenes {
            self.doc.save()?;
            let count = d.batch.commit_stages(&mut self.doc, d.settings)?;
            self.status = format!("已追加 {count} 个可编辑场景");
            self.time = 0.;
            self.workspace.request(PanelId::Layers);
            self.workspace.request(PanelId::Properties);
            self.setup = true;
            self.invalidate_stage();
        } else if apply && d.insert {
            self.doc.save()?;
            d.batch.commit(&mut self.doc, "prop", false, d.fps)?;
            let asset = arr(&self.doc.p["assets"], "props")
                .last()
                .context("视频导入失败")?
                .clone();
            let mut clip = VideoClip::read(&V::Null, &asset);
            clip.audio_enabled = true;
            assets::insert_video_scene(&mut self.doc, &asset, &clip)?;
            self.reset();
            self.status = "已插入独立视频场景".into();
            self.workspace.request(PanelId::Properties);
            self.invalidate_stage();
        } else if apply {
            let count = d.batch.commit(
                &mut self.doc,
                ["prop", "background", "expression"][d.source],
                d.place,
                d.fps,
            )?;
            self.status = format!("已导入 {count} 项素材");
            self.source = d.source;
            self.workspace.request(PanelId::Assets);
            self.workspace.request(PanelId::Properties);
            self.setup = true;
            self.invalidate_stage();
        }
        if apply || cancel || resp.should_close() {
            self.importing = None;
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn import_picker_cancel_preserves_project() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let project = dir.path().join("test.aaproj");
    create(&project)?;
    let image = dir.path().join("frame.png");
    image::RgbaImage::new(2, 2).save(&image)?;
    let mut batch = Batch::load(vec![image.clone(), image], false)?;
    batch.items[1].checked = false;
    let mut app = Studio {
        doc: Document::open(&project)?,
        importing: Some(Dialog::new(batch, 0)),
        ..Default::default()
    };
    let before = app.doc.p.clone();
    let ctx = e::Context::default();
    for i in 0..3 {
        let mut input = e::RawInput::default();
        if i == 2 {
            input.events.push(e::Event::Key {
                key: e::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: e::Modifiers::NONE,
            });
        }
        ctx.run_ui(input, |ui| {
            app.import_dialog(ui).unwrap();
        })
        .drop_without_applying_deltas();
        if i == 1 {
            let d = app.importing.as_ref().unwrap();
            assert!(!d.place);
            assert!(d.thumbs[0].is_some());
        }
    }
    assert!(app.importing.is_none());
    assert_eq!(app.doc.p, before);
    assert!(!dir.path().join("assets").exists());
    Ok(())
}

#[cfg(test)]
#[test]
fn new_media_extensions_use_import_preview() {
    for name in [
        "sheet.JSON",
        "shape.svg",
        "sample.mp4",
        "sample.MOV",
        "sample.webm",
        "sample.mkv",
    ] {
        assert!(advanced(Path::new(name)), "{name}");
    }
}
