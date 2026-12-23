use super::*;
use std::fs;

// Persist only paths. One live source bounds temporary FLA copies and GPU previews.
#[derive(Default)]
pub(in crate::desktop) struct Mounts {
    pub(in crate::desktop) active: bool,
    loaded: bool,
    paths: Vec<PathBuf>,
    current: Option<(PathBuf, Picker)>,
}
#[derive(Clone)]
pub(in crate::desktop) struct SymbolDrag {
    pub(super) source: Arc<Source>,
    pub(super) index: usize,
    pub(super) entry: Entry,
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) partial: bool,
}
pub(in crate::desktop) struct Placement {
    project: PathBuf,
    scene: String,
    point: [f32; 2],
    batch: Batch,
    source: Arc<Source>,
    mark: browser::Mark,
    pending: Vec<SymbolDrag>,
    total: usize,
}
pub(super) fn config() -> Result<PathBuf> {
    Ok(PathBuf::from(
        std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("HOME"))
            .context("找不到用户目录")?,
    )
    .join("AnimationAgent/symbol-mounts-v1.json"))
}
impl Mounts {
    fn save(&self) -> Result<()> {
        let path = config()?;
        let dir = path.parent().context("配置目录无效")?;
        fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&mut tmp, &self.paths)?;
        tmp.persist(path)?;
        Ok(())
    }
    fn load(&mut self) -> Result<()> {
        if self.loaded {
            return Ok(());
        }
        self.loaded = true;
        let file = config()?;
        if file.try_exists()? {
            ensure!(file.metadata()?.len() <= 1024 * 1024, "元件库列表过大");
            self.paths = serde_json::from_slice(&fs::read(file)?)?;
            self.paths.truncate(64);
        }
        Ok(())
    }
}
impl Studio {
    pub(in crate::desktop) fn mounted(&mut self, path: PathBuf, mut picker: Picker) -> Result<()> {
        self.mounts.paths.retain(|p| p != &path);
        self.mounts.paths.insert(0, path.clone());
        if !picker.entries[0].sequence && !picker.entries[0].symbol {
            picker.end = 1;
        }
        self.status = format!("元件库就绪 · {} 项", picker.entries.len());
        self.mounts.current = Some((path, picker));
        self.mounts.save()
    }
    pub(in crate::desktop) fn mount_panel(&mut self, ui: &mut Ui) -> Result<()> {
        self.mounts.load()?;
        let busy = self.worker.is_some();
        let mut open = None;
        let mut remove = None;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!busy, e::Button::new("＋ 挂载 FLA / ZIP"))
                .clicked()
            {
                open = rfd::FileDialog::new()
                    .add_filter("元件库", &["fla", "zip"])
                    .pick_file();
            }
            if let Some((path, _)) = &self.mounts.current
                && ui.add_enabled(!busy, e::Button::new("刷新")).clicked()
            {
                open = Some(path.clone());
            }
        });
        if self.mounts.paths.is_empty() {
            ui.weak("挂载后按需读取元件、图片和序列。只记录路径，不复制整包到工程。");
        }
        e::ScrollArea::vertical()
            .id_salt("mounted archives")
            .max_height(96.)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for path in &self.mounts.paths {
                    let active = self.mounts.current.as_ref().is_some_and(|(p, _)| p == path);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!busy, e::Button::new("×"))
                            .on_hover_text("取消挂载，不删除源文件")
                            .clicked()
                        {
                            remove = Some(path.clone());
                        }
                        let label = path.file_name().unwrap_or_default().to_string_lossy();
                        if ui
                            .add_enabled(
                                !busy,
                                e::Button::selectable(active, label.as_ref()).truncate(),
                            )
                            .on_hover_text(path.display().to_string())
                            .clicked()
                            && !active
                        {
                            open = Some(path.clone());
                        }
                    });
                }
            });
        if let Some(path) = remove {
            self.mounts.paths.retain(|p| p != &path);
            if self
                .mounts
                .current
                .as_ref()
                .is_some_and(|(p, _)| p == &path)
            {
                self.mounts.current = None;
            }
            self.mounts.save()?;
        }
        if let Some(path) = open {
            ensure!(
                self.mounts.paths.len() < 64 || self.mounts.paths.contains(&path),
                "最多挂载 64 个文件，请先移除不需要的挂载"
            );
            self.status = "正在建立元件库索引…".into();
            self.job(move || {
                let picker = Picker::open(path.clone())
                    .with_context(|| format!("无法挂载 {}", path.display()))?;
                Ok(Finished::Mounted(path, picker))
            });
            return Ok(());
        }
        let Some((path, picker)) = &mut self.mounts.current else {
            if !self.mounts.paths.is_empty() {
                ui.weak("点击文件名重新加载元件库。");
            }
            return Ok(());
        };
        ui.separator();
        if picker.browser.changed(path) {
            ui.label("源文件已更改或不可用，请刷新或重新挂载后再插入。");
            return Ok(());
        }
        picker.show(ui, true);
        if picker.no_match {
            return Ok(());
        }
        picker.star(ui);
        let entry = &picker.entries[picker.index];
        let multi = !entry.sequence && !entry.symbol && picker.start != picker.end;
        if multi {
            ui.weak("独立图片请单选一张后插入。");
        }
        let ready = !busy && !multi && picker.preview.is_none() && picker.end - picker.start < 4096;
        let drag = SymbolDrag {
            source: picker.source.clone(),
            index: picker.index,
            entry: entry.clone(),
            start: picker.start - 1,
            end: picker.end,
            partial: picker.partial,
        };
        let duplicate = picker
            .queue
            .iter()
            .any(|d| d.index == drag.index && d.start == drag.start && d.end == drag.end);
        let mut launch = false;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    ready && !duplicate && picker.queue.len() < 16,
                    e::Button::new(if duplicate {
                        "已加入"
                    } else {
                        "加入批量"
                    }),
                )
                .on_hover_text("最多 16 个选区，按顺序逐项插入；失败停止，保留已插入项")
                .clicked()
            {
                picker.queue.push(drag.clone());
            }
            if !picker.queue.is_empty() {
                launch = ui
                    .add_enabled(
                        !busy,
                        e::Button::new(format!("批量插入 ({})", picker.queue.len())),
                    )
                    .clicked();
                if ui.add_enabled(!busy, e::Button::new("清空")).clicked() {
                    picker.queue.clear();
                }
            }
        });
        if !picker.queue.is_empty() {
            ui.collapsing("待插入选区", |ui| {
                picker.queue.retain(|d| {
                    ui.horizontal(|ui| {
                        let keep = !ui.add_enabled(!busy, e::Button::new("×")).clicked();
                        ui.add(
                            e::Label::new(format!("{}–{} · {}", d.start + 1, d.end, d.entry.name))
                                .truncate(),
                        )
                        .on_hover_text(&d.entry.name);
                        keep
                    })
                    .inner
                });
            });
        }
        if launch && !picker.queue.is_empty() {
            let mut pending = picker.queue.clone();
            let total = pending.len();
            pending.reverse();
            let first = pending.pop().unwrap();
            self.place_next(&first, vec2(0.5, 0.5), pending, total)?;
            return Ok(());
        }
        let response = ui.add_enabled(
            ready,
            e::Button::new("拖到舞台 · 点击居中插入")
                .sense(Sense::click_and_drag())
                .truncate(),
        );
        if response.clicked() || response.drag_started_by(e::PointerButton::Primary) {
            if response.clicked() {
                self.place_symbol(&drag, vec2(0.5, 0.5))?;
            } else {
                response.dnd_set_drag_payload(drag);
            }
        }
        Ok(())
    }
    fn can_place(&self) -> Result<()> {
        ensure!(
            self.edit.record.is_none() && self.path_editor.is_none() && !self.doc.scene().is_null(),
            "请打开场景并结束录制或路径编辑"
        );
        Ok(())
    }
    pub(in crate::desktop) fn place_symbol(
        &mut self,
        drag: &SymbolDrag,
        uv: e::Vec2,
    ) -> Result<()> {
        self.place_next(drag, uv, vec![], 0)
    }
    fn place_next(
        &mut self,
        drag: &SymbolDrag,
        uv: e::Vec2,
        pending: Vec<SymbolDrag>,
        total: usize,
    ) -> Result<()> {
        self.can_place()?;
        ensure!(self.worker.is_none(), "正在处理其他任务");
        self.stop();
        let camera = evaluate(
            self.doc.root(),
            &self.doc.p,
            self.doc.scene(),
            self.time,
            self.setup,
        )
        .camera;
        let point = crate::render::Aff::camera(&camera).inv().xy(uv.x, uv.y);
        let project = self.doc.path.clone();
        let scene = st(self.doc.scene(), "id").to_owned();
        let source = drag.source.clone();
        let req = Selection {
            path: source.path.clone(),
            entry: drag.entry.clone(),
            index: drag.index,
            start: drag.start,
            end: drag.end,
            partial: drag.partial,
        };
        let progress = if total > 0 {
            format!("{}/{} · ", total - pending.len(), total)
        } else {
            String::new()
        };
        self.status = format!("{progress}正在读取 {}…", drag.entry.name);
        self.job(move || {
            let batch = Batch::extract_media(&req)
                .with_context(|| format!("{progress}读取 {} 失败", req.entry.name))?;
            let mark = browser::Mark::new(&req.entry, req.start, req.end, req.partial);
            Ok(Finished::Placed(Placement {
                project,
                scene,
                point,
                batch,
                source,
                mark,
                pending,
                total,
            }))
        });
        Ok(())
    }
    pub(in crate::desktop) fn finish_placement(&mut self, mut item: Placement) -> Result<()> {
        self.can_place()?;
        ensure!(
            self.doc.path == item.project && self.doc.scene()["id"] == item.scene,
            "目标工程或场景已切换，已取消插入"
        );
        self.doc.save()?;
        item.batch.place_symbol(&mut self.doc, item.point)?;
        if let Some((_, picker)) = &mut self.mounts.current
            && Arc::ptr_eq(&item.source, &picker.source)
        {
            if item.total > 0 && !picker.queue.is_empty() {
                picker.queue.remove(0);
            }
            picker.browser.record(item.mark);
        }
        self.status = format!("已插入 {}", item.batch.title);
        self.setup = true;
        self.invalidate_stage();
        if let Some(next) = item.pending.pop() {
            let offset = (item.total - item.pending.len() - 1) as f32;
            self.place_next(
                &next,
                vec2(
                    0.5 + 0.06 * (offset % 4.),
                    0.5 + 0.06 * (offset / 4.).floor(),
                ),
                item.pending,
                item.total,
            )?;
        } else if item.total > 0 {
            self.status = format!("已插入 {} 个选区", item.total);
        }
        Ok(())
    }
}
#[test]
#[ignore = "AA_ANIMATE_SAMPLE and AA_SYMBOL: real mounted library placement"]
fn mounted_sample_roundtrip() -> Result<()> {
    let path = PathBuf::from(std::env::var_os("AA_ANIMATE_SAMPLE").unwrap());
    let name = std::env::var("AA_SYMBOL")?;
    let dir = tempfile::tempdir()?;
    let target = dir.path().join("test.aaproj");
    crate::editor::create(&target)?;
    let doc = Document::open(&target)?;
    let count = doc.objs().len();
    let scene = doc.scene()["id"].clone();
    let camera = doc.scene()["setup"]["camera"].clone();
    let picker = Picker::open(path)?;
    let (index, entry) = picker
        .entries
        .iter()
        .enumerate()
        .find(|(_, e)| e.name == name)
        .context("没有指定元件")?;
    let first = SymbolDrag {
        source: picker.source.clone(),
        partial: true,
        index,
        entry: entry.clone(),
        start: 0,
        end: 1,
    };
    let mut second = first.clone();
    if entry.count > 1 {
        second.start = 1;
        second.end = 2;
    }
    let mut studio = Studio {
        doc,
        ..Default::default()
    };
    studio.place_next(&first, vec2(0.5, 0.5), vec![second], 2)?;
    for _ in 0..2 {
        let result = studio
            .worker
            .as_ref()
            .context("未启动元件任务")?
            .recv_timeout(std::time::Duration::from_secs(90))??;
        studio.finish_task();
        let Finished::Placed(item) = result else {
            anyhow::bail!("非插入任务")
        };
        studio.finish_placement(item)?;
    }
    assert!(studio.worker.is_none());
    assert_eq!(studio.status, "已插入 2 个选区");
    let mut doc = studio.doc;
    drop(picker);
    doc.save()?;
    drop(doc);
    let doc = Document::open(&target)?;
    assert_eq!(doc.scene()["id"], scene);
    assert_eq!(doc.scene()["setup"]["camera"], camera);
    assert!(doc.objs().len() > count);
    let ids = doc
        .objs()
        .iter()
        .map(|o| st(o, "id"))
        .collect::<BTreeSet<_>>();
    assert_eq!(ids.len(), doc.objs().len());
    for o in &doc.objs()[count..] {
        let parent = st(o, "parentId");
        assert!(parent.is_empty() || ids.contains(parent));
    }
    let mut gpu = Renderer::headless(640, 360)?;
    gpu.draw_scene(doc.root(), &doc.p, doc.scene(), 0., false);
    ensure!(gpu.warning.is_empty(), "{}", gpu.warning);
    let px = gpu.pixels()?;
    ensure!(px.chunks_exact(4).any(|p| p != &px[..4]), "画面为空");
    println!("{} objects added", doc.objs().len() - count);
    Ok(())
}
