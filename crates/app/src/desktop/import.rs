use super::*;
use crate::project::imports::Batch;

pub(super) fn advanced(path: &Path) -> bool {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_lowercase()
        .as_str()
    {
        "zip" | "swf" | "psd" | "fla" | "xfl" | "apng" | "gif" => true,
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
pub(super) struct Dialog {
    batch: Batch,
    source: usize,
    scenes: bool,
    settings: bool,
    place: bool,
    fps: f32,
    query: String,
    thumbs: Vec<Option<e::TextureHandle>>,
}
impl Dialog {
    pub(super) fn new(batch: Batch, source: usize) -> Self {
        let layers = batch.layered();
        Self {
            scenes: !batch.stages.is_empty(),
            settings: false,
            place: layers || batch.items.len() == 1,
            source: if layers { 0 } else { source },
            thumbs: vec![None; batch.items.len()],
            query: String::new(),
            batch,
            fps: 10.,
        }
    }
}
impl Studio {
    pub(super) fn begin_import(&mut self, paths: Vec<PathBuf>, sequence: bool) {
        self.stop();
        self.status = "正在解析素材…".into();
        self.job(move || Ok(Finished::Import(Batch::load(paths, sequence)?)));
    }
    pub(super) fn import_dialog(&mut self, ui: &mut Ui) -> Result<()> {
        let Some(d) = self.importing.as_mut() else {
            return Ok(());
        };
        let mut apply = false;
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
                ui.horizontal(|ui| {
                    for (i, title) in ["道具", "背景", "表情"].iter().enumerate() {
                        ui.selectable_value(&mut d.source, i, *title);
                    }
                    ui.checkbox(&mut d.place, "同时放入当前场景");
                    if d.batch.items.iter().any(|i| i.origin == "PNG 序列") {
                        ui.add(
                            e::DragValue::new(&mut d.fps)
                                .range(1.0..=120.)
                                .suffix(" fps"),
                        );
                    }
                });
                if d.source == 2 {
                    ui.weak("表情默认显示首帧，说话时播放。要持续播放请选择道具。");
                }
                ui.horizontal(|ui| {
                    ui.add(e::TextEdit::singleline(&mut d.query).hint_text("筛选名称或格式"));
                    if ui.button("全不选").clicked() {
                        for i in &mut d.batch.items {
                            i.checked = false;
                        }
                    }
                });
                let q = d.query.to_lowercase();
                let mut filtered = d
                    .batch
                    .items
                    .iter_mut()
                    .enumerate()
                    .filter(|(_, i)| {
                        i.name.to_lowercase().contains(&q) || i.origin.to_lowercase().contains(&q)
                    })
                    .collect::<Vec<_>>();
                if ui
                    .button(format!("仅选筛选结果（{}）", filtered.len()))
                    .clicked()
                {
                    drop(filtered);
                    for i in &mut d.batch.items {
                        i.checked = i.name.to_lowercase().contains(&q)
                            || i.origin.to_lowercase().contains(&q);
                    }
                    return;
                }
                e::ScrollArea::vertical().max_height(340.).show_rows(
                    ui,
                    54.,
                    filtered.len(),
                    |ui, range| {
                        for row in range {
                            let (idx, item) = &mut filtered[row];
                            ui.push_id(*idx, |ui| {
                                ui.horizontal(|ui| {
                                    ui.checkbox(&mut item.checked, "");
                                    let t = d.thumbs[*idx].get_or_insert_with(|| {
                                        let im = &item.thumb;
                                        ui.ctx().load_texture(
                                            format!("import{idx}"),
                                            e::ColorImage::from_rgba_unmultiplied(
                                                [im.width() as usize, im.height() as usize],
                                                im.as_raw(),
                                            ),
                                            Default::default(),
                                        )
                                    });
                                    ui.add(
                                        e::Image::new(&*t)
                                            .fit_to_exact_size(vec2(50., 50.))
                                            .maintain_aspect_ratio(true),
                                    );
                                    ui.vertical(|ui| {
                                        ui.add(e::Label::new(&item.name).truncate());
                                        let [w, h] = item.first().size;
                                        let timing = if item.len() > 1 {
                                            format!(
                                                " · {} 帧 · {:.0} ms",
                                                item.len(),
                                                if item.origin == "PNG 序列" {
                                                    item.len() as f32 * 1000. / d.fps
                                                } else {
                                                    item.duration()
                                                }
                                            )
                                        } else {
                                            String::new()
                                        };
                                        ui.weak(format!("{} · {w}×{h}{timing}", item.origin));
                                    });
                                })
                            });
                        }
                    },
                );
                ui.horizontal(|ui| {
                    let count = d.batch.items.iter().filter(|i| i.checked).count();
                    apply = ui
                        .add_enabled(count > 0, e::Button::new(format!("导入所选 {count} 项")))
                        .clicked();
                    cancel = ui.button("取消").clicked();
                });
            });
        if apply && d.scenes {
            self.doc.save()?;
            let count = d.batch.commit_stages(&mut self.doc, d.settings)?;
            self.status = format!("已追加 {count} 个可编辑场景");
            self.time = 0.;
            self.workspace.request(PanelId::Layers);
            self.workspace.request(PanelId::Properties);
            self.setup = true;
            self.render_key.clear();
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
            self.render_key.clear();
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
