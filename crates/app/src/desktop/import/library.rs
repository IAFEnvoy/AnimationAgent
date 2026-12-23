mod browser;
pub(in crate::desktop) mod mounts;
use super::*;
pub(in crate::desktop) struct Picker {
    browser: browser::Browser,
    queue: Vec<mounts::SymbolDrag>,
    source: std::sync::Arc<Source>,
    partial: bool,
    no_match: bool,
    search: String,
    kind: usize,
    page: usize,
    preview: Option<(
        (usize, usize),
        std::thread::JoinHandle<Result<Vec<image::RgbaImage>>>,
    )>,
    loaded: Option<(usize, usize)>,
    textures: Vec<e::TextureHandle>,
    error: String,
    entries: Vec<Entry>,
    index: usize,
    start: usize,
    end: usize,
}
impl Studio {
    pub(in crate::desktop) fn pick_media(&mut self, path: PathBuf) {
        self.stop();
        self.status = "正在建立媒体索引，不展开场景…".into();
        self.job(move || Ok(Finished::MediaIndex(Picker::open(path)?)));
    }
    pub(super) fn media_dialog(&mut self, ui: &mut Ui) {
        let Some(p) = self.media_picker.as_mut() else {
            return;
        };
        let mut apply = false;
        let mut cancel = false;
        let response = e::Modal::new(e::Id::unique("indexed media")).show(ui.ctx(), |ui| {
            ui.set_width(640.);
            ui.heading("FLA 元件库 / 帧选择器");
            ui.separator();
            p.show(ui, false);
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                apply = ui
                    .add_enabled(
                        !p.no_match
                            && self.worker.is_none()
                            && p.preview.is_none()
                            && p.end - p.start < 4096,
                        e::Button::new("读取所选范围"),
                    )
                    .clicked();
                cancel = ui.button("取消").clicked();
            });
        });
        if apply {
            let p = self.media_picker.take().unwrap();
            self.status = "正在读取选中资源…".into();
            self.job(move || {
                let req = Selection {
                    partial: p.partial,
                    path: p.source.path.clone(),
                    index: p.index,
                    entry: p.entries[p.index].clone(),
                    start: p.start - 1,
                    end: p.end,
                };
                let batch = Batch::extract_media(&req)?;
                drop(p.source);
                Ok(Finished::Import(batch))
            });
        } else if cancel || response.should_close() {
            self.media_picker = None;
        }
    }
}

const PAGE: usize = 8;
fn thumbnails(req: Selection) -> Result<Vec<image::RgbaImage>> {
    let batch = Batch::extract_media(&req)?;
    if !req.entry.symbol {
        if req.entry.sequence {
            return batch.items.first().context("序列为空")?.frame_thumbs();
        }
        return Ok(batch.items.into_iter().map(|v| v.thumb).collect());
    }
    let stage = batch.stages.first().context("元件为空")?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("preview.aaproj");
    crate::editor::create(&path)?;
    let mut doc = Document::open(&path)?;
    batch.commit_stages(&mut doc, stage.exportable())?;
    let mut gpu = crate::render::Renderer::headless(192, 108)?;
    (0..req.end - req.start)
        .map(|i| {
            gpu.draw_scene(
                doc.root(),
                &doc.p,
                doc.scene(),
                i as f32 * 1000. / stage.fps,
                false,
            );
            anyhow::ensure!(gpu.warning.is_empty(), "{}", gpu.warning);
            image::RgbaImage::from_raw(192, 108, gpu.pixels()?).context("预览像素数据无效")
        })
        .collect()
}
impl Picker {
    fn open(path: PathBuf) -> Result<Self> {
        let source = Source::open(path.clone())?;
        let entries = Batch::list_media(&source.path)?;
        let end = entries.first().context("没有可选媒体")?.count.min(32);
        Ok(Picker {
            queue: Vec::new(),
            browser: browser::Browser::new(&path, &entries),
            source: std::sync::Arc::new(source),
            partial: true,
            no_match: false,
            search: String::new(),
            kind: 0,
            page: 0,
            preview: None,
            loaded: None,
            textures: vec![],
            error: String::new(),
            entries,
            index: 0,
            start: 1,
            end,
        })
    }
    fn show(&mut self, ui: &mut Ui, mounted: bool) {
        if mounted {
            self.navigation(ui);
        }
        let narrow = ui.available_width() < 600.;
        ui.horizontal_wrapped(|ui| {
            ui.add(
                e::TextEdit::singleline(&mut self.search)
                    .hint_text("搜索名称、标签或分类")
                    .desired_width(220_f32.min(ui.available_width())),
            );
            for (i, label) in ["全部", "元件", "序列", "图片"].iter().enumerate() {
                ui.selectable_value(&mut self.kind, i, *label);
            }
        });
        let search = self.search.trim().to_lowercase();
        let visible: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(i, v)| {
                self.browser.matches(*i, v, &search)
                    && (self.kind == 0
                        || self.kind
                            == if v.symbol {
                                1
                            } else if v.sequence {
                                2
                            } else {
                                3
                            })
            })
            .map(|(i, _)| i)
            .collect();
        let old = self.index;
        if !visible.contains(&old)
            && let Some(i) = visible.first()
        {
            self.index = *i;
        }
        e::ScrollArea::vertical()
            .id_salt("media list")
            .max_height(118.)
            .auto_shrink([false, false])
            .show_rows(ui, 24., visible.len(), |ui, range| {
                for row in range {
                    let i = visible[row];
                    let v = &self.entries[i];
                    let kind = if v.symbol {
                        "元件"
                    } else if v.sequence {
                        "序列"
                    } else {
                        "图片"
                    };
                    if ui
                        .add_sized(
                            [ui.available_width(), 24.],
                            e::Button::selectable(
                                self.index == i,
                                format!("{kind}  ·  {}  ·  {}", v.count, v.name),
                            )
                            .truncate(),
                        )
                        .on_hover_text(&v.name)
                        .clicked()
                    {
                        self.index = i;
                    }
                }
            });
        let entry = &self.entries[self.index];
        let count = entry.count;
        if old != self.index {
            self.page = 0;
            self.start = 1;
            self.end = if mounted && !entry.sequence && !entry.symbol {
                1
            } else {
                count.min(32)
            };
        }
        self.no_match = visible.is_empty();
        if self.no_match {
            ui.weak("没有匹配项");
            return;
        }
        ui.separator();
        ui.add(
            e::Label::new(format!(
                "{}  ·  共 {} {}",
                entry.name,
                count,
                if entry.symbol {
                    "帧"
                } else if entry.sequence {
                    "个关键帧"
                } else {
                    "张图片"
                }
            ))
            .truncate(),
        );
        ui.horizontal_wrapped(|ui| {
            ui.label("范围");
            if ui
                .add(e::DragValue::new(&mut self.start).range(1..=count))
                .changed()
            {
                self.page = (self.start - 1) / PAGE;
            }
            self.end = self.end.max(self.start);
            ui.label("至");
            ui.add(e::DragValue::new(&mut self.end).range(self.start..=count));
            if ui.button("单帧").clicked() {
                self.end = self.start;
            }
            if ui.button("全部").clicked() {
                self.start = 1;
                self.end = count;
            }
            if ui
                .add_enabled(self.page > 0, e::Button::new("上一页"))
                .clicked()
            {
                self.page -= 1;
            }
            ui.label(format!("{} / {}", self.page + 1, count.div_ceil(PAGE)));
            if ui
                .add_enabled(
                    self.page + 1 < count.div_ceil(PAGE),
                    e::Button::new("下一页"),
                )
                .clicked()
            {
                self.page += 1;
            }
        });
        let key = (self.index, self.page);
        let start = self.page * PAGE;
        let end = (start + PAGE).min(count);
        if self.loaded != Some(key) {
            self.textures.clear();
            self.error.clear();
            self.loaded = None;
        }
        if self.preview.as_ref().is_some_and(|(_, h)| h.is_finished()) {
            let (which, h) = self.preview.take().unwrap();
            let result = h.join();
            if which == key {
                self.loaded = Some(key);
                match result.unwrap_or_else(|_| Err(anyhow::anyhow!("预览线程中断"))) {
                    Ok(images) => {
                        for im in images {
                            self.textures.push(ui.ctx().load_texture(
                                "media-page",
                                e::ColorImage::from_rgba_unmultiplied(
                                    [im.width() as usize, im.height() as usize],
                                    im.as_raw(),
                                ),
                                Default::default(),
                            ));
                        }
                    }
                    Err(e) => self.error = e.to_string(),
                }
            }
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(self.preview.is_none(), e::Button::new("预览本页"))
                .clicked()
            {
                let source = self.source.clone();
                let req = Selection {
                    partial: true,
                    path: source.path.clone(),
                    entry: entry.clone(),
                    index: self.index,
                    start,
                    end,
                };
                let stamp = self.browser.stamp.clone();
                self.preview = Some((
                    key,
                    std::thread::spawn(move || {
                        let result = browser::cached(req, stamp);
                        drop(source);
                        result
                    }),
                ));
                self.error.clear();
                self.textures.clear();
            }
            if self.preview.is_some() {
                ui.spinner();
                ui.weak("正在生成缩略图…");
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(80));
            } else {
                ui.weak("点击选单帧，Shift + 点击选择连续范围");
            }
        });
        if !self.error.is_empty() {
            ui.add(e::Label::new(&self.error).truncate())
                .on_hover_text(&self.error);
        }
        let cols = if narrow { 2 } else { 4 };
        let width = ((ui.available_width() - 6. * (cols - 1) as f32) / cols as f32)
            .floor()
            .min(151.);
        e::Grid::new("frame tiles")
            .num_columns(cols)
            .spacing([6., 6.])
            .show(ui, |ui| {
                for i in start..end {
                    let frame = i + 1;
                    let button = if let Some(t) = self.textures.get(i - start) {
                        e::Button::image_and_text(
                            e::Image::new(t)
                                .fit_to_exact_size(e::vec2((width - 52.).clamp(20., 94.), 54.))
                                .maintain_aspect_ratio(true),
                            frame.to_string(),
                        )
                    } else {
                        e::Button::new(frame.to_string())
                    };
                    let button = button.selected((self.start..=self.end).contains(&frame));
                    let tile = ui.add_sized(
                        [width, 62.],
                        if mounted {
                            button.sense(Sense::click_and_drag())
                        } else {
                            button
                        },
                    );
                    if mounted && self.textures.len() > 1 && !tile.dragged() {
                        tile.clone().on_hover_ui(|ui| {
                            let n = self.textures.len();
                            let index = (i - start + (ui.input(|i| i.time) * 10.) as usize) % n;
                            ui.add(
                                e::Image::new(&self.textures[index])
                                    .fit_to_exact_size(vec2(180., 135.))
                                    .maintain_aspect_ratio(true),
                            );
                            ui.weak(format!("本页预览 · 第 {} 帧", start + index + 1));
                            ui.ctx()
                                .request_repaint_after(std::time::Duration::from_millis(100));
                        });
                    }
                    if mounted && tile.drag_started_by(e::PointerButton::Primary) {
                        tile.dnd_set_drag_payload(mounts::SymbolDrag {
                            source: self.source.clone(),
                            entry: entry.clone(),
                            index: self.index,
                            start: i,
                            end: i + 1,
                            partial: self.partial,
                        });
                    }
                    if tile.clicked() {
                        let anchor = if ui.input(|v| v.modifiers.shift) {
                            self.start
                        } else {
                            frame
                        };
                        self.start = anchor.min(frame);
                        self.end = anchor.max(frame);
                    }
                    if (i + 1) % cols == 0 {
                        ui.end_row();
                    }
                }
            });
        if entry.symbol {
            ui.checkbox(
                &mut self.partial,
                "仅展开所选区间（取消勾选以保留完整元件）",
            );
        }
        ui.weak(if self.end - self.start >= 4096 {
            "一次最多读取 4096 项，请缩短范围。"
        } else if mounted {
            "拖动帧格插入单帧，或用下方按钮插入所选范围。"
        } else if entry.symbol {
            "新场景 · 注册点居中，保留动作时序；不含原舞台变换及声音。"
        } else {
            "原图素材 · 保留序列关键帧时长，不应用舞台变换或滤镜。"
        });
    }
}

#[test]
#[ignore = "set AA_ANIMATE_SAMPLE and AA_SYMBOL for local media"]
fn symbol_page_sample() -> Result<()> {
    let source = Source::open(PathBuf::from(
        std::env::var_os("AA_ANIMATE_SAMPLE").unwrap(),
    ))?;
    let entries = Batch::list_media(&source.path)?;
    let name = std::env::var("AA_SYMBOL")?;
    let (index, entry) = entries
        .iter()
        .enumerate()
        .find(|(_, e)| e.symbol && e.name == name)
        .context("没有目标元件")?;
    let images = thumbnails(Selection {
        partial: true,
        path: source.path.clone(),
        index,
        entry: entry.clone(),
        start: 0,
        end: entry.count.min(PAGE),
    })?;
    assert_eq!(images.len(), entry.count.min(PAGE));
    assert!(
        images
            .iter()
            .any(|im| im.pixels().any(|p| p != im.get_pixel(0, 0)))
    );
    println!(
        "{} / {} frames, {} changes",
        images.len(),
        entry.count,
        images.windows(2).filter(|w| w[0] != w[1]).count()
    );
    Ok(())
}
