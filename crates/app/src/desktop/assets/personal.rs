use super::*;
use crate::project::personal::{self as catalog, Plan, Store};
pub(in crate::desktop) mod placement;
use placement::{DropPoint, LibraryDrag};
#[derive(Default)]
pub(in crate::desktop) struct Panel {
    progress: Arc<catalog::Progress>,
    started: Option<Instant>,
    migration: Option<PathBuf>,
    health: Option<catalog::health::Report>,
    updates: Vec<catalog::update::Target>,
    source: PathBuf,
    quick: Option<(V, V)>,
    active: bool,
    pub(in crate::desktop) welcome: bool,
    pub(in crate::desktop) error: String,
    filter: String,
    query: String,
    total: Option<(String, usize)>,
    first: usize,
    oldest: i64,
    reclaim: Option<catalog::reclaim::Preview>,
    covers: std::collections::BTreeMap<String, PathBuf>,
    cache: Option<(String, Vec<V>)>,
    comparison: Option<String>,
    selected: Option<(V, i64, V)>,
    plan: Option<Plan>,
    prior: Option<(String, i64)>,
    job: Option<std::thread::JoinHandle<Result<Done>>>,
}
enum Done {
    Migrated,
    Reclaim(catalog::reclaim::Preview),
    Reclaimed,
    Health(catalog::health::Report),
    Plan(Plan),
    Saved,
    New(PathBuf),
    Import {
        path: PathBuf,
        hash: String,
        next: V,
        kind: String,
        item: V,
        id: String,
        place: bool,
        drop_point: Option<DropPoint>,
        store: Store,
    },
}
impl Panel {
    fn start(&mut self, worker: impl FnOnce() -> Result<Done> + Send + 'static) {
        if self.job.is_none() {
            self.error.clear();
            self.progress = Arc::default();
            self.started = Some(Instant::now());
            let token = self.progress.clone();
            self.job = Some(std::thread::spawn(move || token.run(worker)));
        }
    }
    fn reset(&mut self) {
        self.cache = None;
        self.total = None;
        self.reclaim = None;
        self.covers.clear();
        self.health = None;
        self.updates.clear();
        self.selected = None;
        self.prior = None;
        self.error.clear()
    }
    fn directory(&mut self, ui: &mut Ui) -> Result<()> {
        ui.menu_button("库位置", |ui| -> Result<()> {
            ui.set_max_width(300.);
            ui.label(
                catalog::location()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|e| e.to_string()),
            );
            ui.weak("所选目录下使用 library-v1。切换不会搬移或删除旧库。");
            if ui.button("选择存放目录…").clicked()
                && let Some(p) = rfd::FileDialog::new().pick_folder()
            {
                catalog::switch(Some(&p))?;
                self.reset();
                ui.close()
            }
            if ui.button("迁移到新目录…").clicked()
                && let Some(parent) = rfd::FileDialog::new().pick_folder()
            {
                self.migration = Some(parent);
                ui.close();
            }
            if ui.button("健康检查与空间管理…").clicked() {
                self.start(|| {
                    let store = Store::current()?;
                    let _guard = store.exclusive()?;
                    Ok(Done::Health(catalog::health::scan(&store)?))
                });
                ui.close();
            }
            if ui.button("恢复用户目录").clicked() {
                catalog::switch(None)?;
                self.reset();
                ui.close()
            }
            Ok(())
        })
        .inner
        .transpose()?;
        Ok(())
    }
    fn browser(&mut self, ui: &mut Ui, templates: bool) -> Result<()> {
        self.directory(ui)?;
        if !templates {
            ui.horizontal_wrapped(|ui| {
                for (s, title) in [
                    ("", "全部"),
                    ("favorites", "收藏"),
                    ("recent", "最近"),
                    ("trash", "回收站"),
                ] {
                    if ui
                        .selectable_value(&mut self.filter, s.into(), title)
                        .changed()
                    {
                        self.reset()
                    }
                }
            });
        }
        if ui
            .add(
                e::TextEdit::singleline(&mut self.query)
                    .hint_text("搜索名称或标签")
                    .desired_width(ui.available_width()),
            )
            .changed()
        {
            self.reset()
        }
        let filter = if templates {
            "project".to_owned()
        } else {
            self.filter.clone()
        };
        let token = format!("{filter}:{}", self.query);
        if self.total.as_ref().is_none_or(|(s, _)| s != &token) {
            let db = Store::current()?;
            self.source = catalog::location()?;
            self.total = Some((token.clone(), db.count(self.query.trim(), &filter)?));
            self.cache = None;
        }
        let total = self.total.as_ref().unwrap().1;
        ui.horizontal(|ui| {
            ui.weak(format!("{total} 条"));
            if ui.small_button("刷新").clicked() {
                self.reset();
            }
        });
        if self.total.is_none() {
            return Ok(());
        }
        if total == 0 {
            ui.weak("暂无条目。可从本工程收录素材或保存工程模板。");
            return Ok(());
        }
        let height = ui.available_height().clamp(120., 1200.);
        e::ScrollArea::vertical()
            .id_salt(("catalog-rows", &token, &self.source.clone()))
            .max_height(height)
            .auto_shrink([false, true])
            .show_rows(ui, 38., total, |ui, range| -> Result<()> {
                if range.is_empty() {
                    return Ok(());
                }
                // Keep one bounded read-ahead window, not the entire catalog or its covers.
                if self.cache.as_ref().is_none_or(|(key, rows)| {
                    key != &token || range.start < self.first || range.end > self.first + rows.len()
                }) {
                    let db = Store::current()?;
                    ensure!(self.source == catalog::location()?, "素材库已切换，请刷新");
                    let first = range.start.saturating_sub(32);
                    let rows = db.window(self.query.trim(), &filter, first, 128)?;
                    if rows.len() != 128.min(total.saturating_sub(first)) {
                        self.total = None;
                        return Ok(());
                    }
                    self.covers = db.covers(&rows)?;
                    self.first = first;
                    self.cache = Some((token.clone(), rows));
                }
                let rows = self
                    .cache
                    .as_ref()
                    .and_then(|(_, rows)| {
                        rows.get(
                            range.start.checked_sub(self.first)?
                                ..range.end.checked_sub(self.first)?,
                        )
                    })
                    .context("素材窗口已变化，请刷新")?
                    .to_vec();
                for row in &rows {
                    let id = st(row, "id");
                    let kind = st(row, "kind");
                    let label = FIELDS.iter().find(|f| f.0 == kind).map(|f| f.1).unwrap_or(
                        if kind == "actors" {
                            "人物"
                        } else {
                            "工程模板"
                        },
                    );
                    ui.push_id(id, |ui| -> Result<()> {
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), 38.),
                            e::Layout::left_to_right(e::Align::Center),
                            |ui| -> Result<()> {
                                if self.filter == "trash" && !templates {
                                    if ui.small_button("恢复").clicked() {
                                        Store::current()?.flag(id, "trash")?;
                                        self.reset()
                                    }
                                    if ui.small_button("永久删除…").clicked() {
                                        self.preview_reclaim(id, true);
                                    }
                                    ui.add(e::Label::new(st(row, "title")).truncate());
                                    return Ok(());
                                }
                                if ui
                                    .selectable_label(
                                        row["favorite"] == true,
                                        if row["favorite"] == true {
                                            "★"
                                        } else {
                                            "☆"
                                        },
                                    )
                                    .on_hover_text("收藏")
                                    .clicked()
                                {
                                    Store::current()?.flag(id, "favorite")?;
                                    self.total = None;
                                    self.cache = None;
                                }
                                if let Some(path) = self.covers.get(id) {
                                    let rect =
                                        e::Rect::from_min_size(ui.cursor().min, vec2(34., 34.));
                                    if ui.is_rect_visible(rect) {
                                        pictures::file_thumbnail(ui, path, 34.)
                                    } else {
                                        ui.allocate_space(rect.size());
                                    }
                                }
                                let draggable =
                                    !templates && !matches!(kind, "project" | "sounds" | "musics");
                                let mut button = e::Button::new(format!(
                                    "{} · {}  v{}",
                                    label,
                                    st(row, "title"),
                                    row["version"]
                                ));
                                if draggable {
                                    button = button.sense(Sense::click_and_drag());
                                }
                                let r = ui.add(button.truncate()).on_hover_text(format!(
                                    "{}\n{}",
                                    st(row, "title"),
                                    st(row, "tags")
                                ));
                                if draggable {
                                    if r.drag_started_by(e::PointerButton::Primary) {
                                        r.dnd_set_drag_payload(LibraryDrag {
                                            row: row.clone(),
                                            source: self.source.clone(),
                                        });
                                    }
                                    let _ =
                                        r.clone().on_hover_text("拖到舞台指定位置，或双击直接插入");
                                }
                                if r.clicked() || r.double_clicked() {
                                    let v = row["version"].as_i64().unwrap();
                                    let db = Store::current()?;
                                    let m = db.get(id, v)?;
                                    self.oldest = db.oldest(id)?;
                                    if r.double_clicked() && kind != "project" {
                                        self.quick = Some((row.clone(), m));
                                        self.selected = None;
                                    } else {
                                        self.comparison = None;
                                        self.updates.clear();
                                        self.selected = Some((row.clone(), v, m));
                                    }
                                }
                                Ok(())
                            },
                        )
                        .inner
                    })
                    .inner?;
                }
                Ok(())
            })
            .inner
    }
    fn preview_reclaim(&mut self, id: &str, trash: bool) {
        let id = id.to_owned();
        let root = self.source.clone();
        self.start(move || {
            ensure!(root == catalog::location()?, "素材库已切换，请刷新");
            Ok(Done::Reclaim(
                Store::current()?.preview_reclaim(&id, trash)?,
            ))
        });
    }
    fn load(&mut self, row: &V, m: V, target: Option<PathBuf>) -> Result<()> {
        let id = st(row, "id").to_owned();
        let kind = st(row, "kind").to_owned();
        ensure!(kind == "project", "请从工程素材面板导入");
        let path = target.context("未选择目标")?;
        ensure!(
            crate::package::native(&path) && !path.try_exists()?,
            "请选择尚不存在的 .aaproj 文件"
        );
        self.selected = None;
        self.start(move || {
            let store = Store::current()?;
            let mut p = V::Null;
            store.import(m, &crate::package::parent(&path)?, &mut p)?;
            p["meta"]["name"] = json!(path.file_stem().unwrap().to_string_lossy());
            crate::package::write(&path, &p, None, false)?;
            let _ = store.flag(&id, "used");
            Ok(Done::New(path))
        });
        Ok(())
    }
}
impl Studio {
    pub(super) fn collect_personal(&mut self, kind: &str, key: &str) {
        let result = catalog::capture(&self.doc.p, kind, key);
        let base = self.doc.root().to_owned();
        self.personal
            .start(move || Ok(Done::Plan(Store::current()?.prepare(result?, &base)?)))
    }
    pub(in crate::desktop) fn personal_controls(&mut self, ui: &mut Ui) -> Result<bool> {
        ui.horizontal_wrapped(|ui| {
            for (personal, label) in [(false, "本工程"), (true, "我的素材库")] {
                if ui
                    .selectable_label(
                        !self.mounts.active && self.personal.active == personal,
                        label,
                    )
                    .clicked()
                {
                    self.mounts.active = false;
                    self.personal.active = personal;
                }
            }
            if ui.selectable_label(self.mounts.active, "元件库").clicked() {
                self.mounts.active = true;
            }
        });
        if self.mounts.active {
            self.mount_panel(ui)?;
            return Ok(true);
        }
        if self.personal.job.is_some() {
            ui.spinner();
            return Ok(true);
        }
        if self.personal.prior.is_some() && ui.button("取消保存新版本").clicked() {
            self.personal.prior = None;
        }
        if self.personal.active {
            if let Err(err) = self.personal.browser(ui, false) {
                ui.label(err.to_string());
            }
            if let Some((row, m)) = self.personal.quick.take() {
                self.import_personal(&row, m, true)?
            }
            return Ok(true);
        }
        ui.horizontal_wrapped(|ui| {
            if ui.small_button("保存为工程模板").clicked() {
                self.collect_personal("project", "")
            }
            ui.menu_button("收录人物 ▾", |ui| {
                let actors = arr(&self.doc.p, "actors").to_vec();
                if actors.is_empty() {
                    ui.weak("暂无人物");
                }
                for actor in actors {
                    if ui.button(st(&actor, "name")).clicked() {
                        self.collect_personal("actors", st(&actor, "id"));
                        ui.close()
                    }
                }
            });
        });
        Ok(false)
    }
    fn import_personal(&mut self, row: &V, m: V, place: bool) -> Result<()> {
        self.apply_personal(row, m, place, None, None)
    }
    fn apply_personal(
        &mut self,
        row: &V,
        m: V,
        place: bool,
        update: Option<catalog::update::Target>,
        drop_point: Option<DropPoint>,
    ) -> Result<()> {
        ensure!(self.personal.job.is_none(), "素材库正忙，请稍后重试");
        let path = self.doc.path.clone();
        ensure!(crate::package::native(&path), "请先另存为 .aaproj");
        let mut next = self.doc.p.clone();
        let id = st(row, "id").to_owned();
        let kind = st(row, "kind").to_owned();
        self.personal.selected = None;
        self.personal.start(move || {
            let hash = project_hash(&next);
            let store = if let Some(point) = &drop_point {
                Store::open(&point.source)?
            } else {
                Store::current()?
            };
            let root = crate::package::parent(&path)?;
            let item = if let Some(target) = update {
                store.update(m, &root, &mut next, &target, true)?
            } else {
                store.import(m, &root, &mut next)?
            };
            Ok(Done::Import {
                path,
                hash,
                next,
                kind,
                item,
                id,
                place,
                drop_point,
                store,
            })
        });
        Ok(())
    }
    pub(in crate::desktop) fn personal_windows(&mut self, ui: &mut Ui) -> Result<()> {
        let ctx = ui.ctx();
        if let Some(handle) = &self.personal.job {
            if !handle.is_finished() {
                ctx.request_repaint_after(Duration::from_millis(80));
                e::Window::new("素材库任务")
                    .collapsible(false)
                    .show(ctx, |ui| {
                        ui.spinner();
                        let bytes = self.personal.progress.bytes() as f64 / 1048576.;
                        let seconds = self
                            .personal
                            .started
                            .map(|t| t.elapsed().as_secs_f64())
                            .unwrap_or(0.)
                            .max(0.1);
                        ui.label(format!(
                            "校验与复制 · 已处理 {bytes:.1} MiB · {:.1} MiB/s",
                            bytes / seconds
                        ));
                        if ui
                            .add_enabled(
                                !self.personal.progress.committing(),
                                e::Button::new("请求取消"),
                            )
                            .on_hover_text("在下一个可中断步骤停止，提交期间无法撤回")
                            .clicked()
                        {
                            self.personal.progress.cancel();
                        }
                    });
                return Ok(());
            }
            let done = self
                .personal
                .job
                .take()
                .unwrap()
                .join()
                .map_err(|_| anyhow::anyhow!("任务异常结束"))??;
            self.personal.cache = None;
            self.personal.total = None;
            match done {
                Done::Reclaim(preview) => self.personal.reclaim = Some(preview),
                Done::Reclaimed => {
                    self.personal.reset();
                    self.status = "版本已回收。请运行健康检查，复核后再清理孤立文件。".into();
                }
                Done::Health(report) => self.personal.health = Some(report),
                Done::Migrated => {
                    self.personal.reset();
                    self.status = "迁移完成，旧库已保留".into();
                }
                Done::Plan(plan) => self.personal.plan = Some(plan),
                Done::Saved => {
                    self.personal.prior = None;
                    self.status = "已收进我的素材库".into()
                }
                Done::New(p) => {
                    self.personal.welcome = false;
                    self.open(&p, false)?
                }
                Done::Import {
                    path,
                    hash,
                    next,
                    kind,
                    item,
                    id,
                    place,
                    drop_point,
                    store,
                } => {
                    ensure!(
                        self.doc.path == path && project_hash(&self.doc.p) == hash,
                        "工程已变更，请重新导入"
                    );
                    if let Some(point) = &drop_point {
                        point.validate(&self.doc)?;
                    }
                    let before = self.doc.objs().len();
                    let previous_setup = self.setup;
                    let old = std::mem::replace(&mut self.doc.p, next);
                    let selected = self.doc.object.clone();
                    let result = (|| -> Result<()> {
                        if place && kind == "actors" {
                            let models = crate::project::cast::models(&item);
                            if let Some(first) = models.first() {
                                self.doc.cast_model(st(&item, "id"), st(first, "id"))?;
                            }
                        } else if place && let Some(f) = FIELDS.iter().find(|f| f.0 == kind) {
                            self.insert_asset(f.2, &item);
                        }
                        if let Some(point) = drop_point {
                            point.position(&mut self.doc, before)?;
                            self.setup = previous_setup;
                        }
                        self.save_with_recovery()
                    })();
                    if let Err(e) = result {
                        self.doc.p = old;
                        self.setup = previous_setup;
                        self.doc.object = selected;
                        return Err(e);
                    }
                    let _ = store.flag(&id, "used");
                    self.status = "已应用素材库变更，可撤销".into();
                }
            }
        }
        if let Some(parent) = self.personal.migration.clone() {
            let mut open = true;
            e::Window::new("迁移素材库").open(&mut open).show(ctx, |ui| {
                ui.set_max_width(460.);
                if let Ok(source) = catalog::location() {
                    ui.label(format!("来源：{}",source.display()));
                }
                ui.label(format!("目标：{}",parent.join("library-v1").display()));
                ui.label("复制所有版本和回收站引用的文件，逐个校验后再切换。不会删除旧库，也不会覆盖已有目标库。");
                if ui.button("确认复制并切换").clicked() {
                    self.personal.migration = None;
                    self.personal.start(move || {
                        Store::current()?.migrate(&parent)?;
                        Ok(Done::Migrated)
                    });
                }
            });
            if !open {
                self.personal.migration = None;
            }
        }
        if let Some(preview) = &self.personal.reclaim {
            let mut confirm = false;
            let mut cancel = false;
            let modal = e::Modal::new(e::Id::unique("library-reclaim-confirm")).show(ctx, |ui| {
                ui.set_max_width(460.);
                ui.heading("回收预览 · 不可撤销");
                ui.label(&preview.summary);
                ui.weak("本次仅删除版本记录。释放文件空间需另行执行健康检查并确认清理。 ");
                ui.horizontal(|ui| {
                    cancel = ui.button("取消").clicked();
                    confirm = ui.button("确认永久删除上述版本").clicked();
                });
            });
            if cancel || modal.should_close() {
                self.personal.reclaim = None;
            } else if confirm {
                let preview = self.personal.reclaim.take().unwrap();
                self.personal.start(move || {
                    Store::current()?.reclaim(preview)?;
                    Ok(Done::Reclaimed)
                });
            }
            return Ok(());
        }
        if let Some(report) = &self.personal.health {
            let mut open = true;
            let mut clean = false;
            e::Window::new("健康检查与空间管理")
                .open(&mut open)
                .vscroll(true)
                .show(ctx, |ui| {
                    ui.set_max_width(480.);
                    ui.label(&report.summary);
                    if report.orphan_count > 0 {
                        ui.weak("仅删除未被任何版本或回收站引用的文件。操作不可撤销。");
                        clean = ui
                            .button(format!("确认清理 {} 个孤立文件", report.orphan_count))
                            .clicked();
                    }
                });
            if clean {
                let previous = self.personal.health.take().unwrap();
                self.personal.start(move || {
                    let db = Store::current()?;
                    let _guard = db.exclusive()?;
                    Ok(Done::Health(catalog::health::clean(&db, &previous)?))
                });
            } else if !open {
                self.personal.health = None;
            }
        }
        if !self.personal.error.is_empty() {
            e::Window::new("素材库提示").show(ctx, |ui| {
                ui.label(&self.personal.error);
                if ui.button("知道了").clicked() {
                    self.personal.error.clear()
                }
            });
        }
        if self.personal.welcome {
            let mut open = true;
            e::Window::new("从模板新建")
                .open(&mut open)
                .default_width(410.)
                .vscroll(true)
                .show(ctx, |ui| {
                    if let Err(e) = self.personal.browser(ui, true) {
                        ui.label(e.to_string());
                    }
                });
            self.personal.welcome = open;
        }
        if let Some(plan) = &self.personal.plan {
            let mut open = true;
            let mut save = false;
            e::Window::new("确认收录").open(&mut open).show(ctx, |ui| {
                details(ui, &plan.manifest);
                ui.label(format!("预计新增 {:.2} MiB", plan.added as f64 / 1048576.));
                ui.weak("仅收录有权使用的素材。工程模板不保留剧本、录音或语音配置。");
                if let Some((_, v)) = &self.personal.prior {
                    ui.label(format!("保存为新版本 v{}，旧版本保留", v + 1));
                }
                save = ui.button("确认收录").clicked()
            });
            if save {
                let plan = self.personal.plan.take().unwrap();
                let prior = self.personal.prior.take();
                self.personal.start(move || {
                    Store::current()?
                        .publish(plan, prior.as_ref().map(|(s, v)| (s.as_str(), *v)))?;
                    Ok(Done::Saved)
                })
            } else if !open {
                self.personal.plan = None;
                self.personal.prior = None;
            }
        }
        if let Some((row, v, m)) = self.personal.selected.clone() {
            let mut open = true;
            let id = st(&row, "id");
            let kind = st(&row, "kind");
            let latest = row["version"].as_i64().unwrap();
            e::Window::new("素材版本")
                .vscroll(true)
                .open(&mut open)
                .show(ctx, |ui| -> Result<()> {
                    details(ui, &m);
                    let mut version = v;
                    if ui
                        .add(
                            e::DragValue::new(&mut version)
                                .range(self.personal.oldest..=latest)
                                .prefix("版本 v"),
                        )
                        .changed()
                    {
                        self.personal.comparison = None;
                        self.personal.updates.clear();
                        self.personal.selected =
                            Some((row.clone(), version, Store::current()?.get(id, version)?));
                        return Ok(());
                    }
                    if latest > self.personal.oldest {
                        if ui.button("回收历史版本…").clicked() {
                            self.personal.preview_reclaim(id, false);
                        }
                        let other = if v == latest { v - 1 } else { latest };
                        if ui.button(format!("对比 v{other} → v{v}")).clicked() {
                            let prev = Store::current()?.get(id, other)?;
                            self.personal.comparison = Some(catalog::changes(&prev, &m));
                        }
                    }
                    if let Some(summary) = &self.personal.comparison {
                        ui.label(summary);
                    }
                    if kind == "project" {
                        if ui.button("选择新工程路径…").clicked()
                            && let Some(p) =
                                save_dialog().set_file_name("新工程.aaproj").save_file()
                        {
                            self.personal.load(&row, m.clone(), Some(p))?;
                        }
                    } else {
                        if ui.button("检查本工程可更新的副本").clicked() {
                            self.personal.updates = catalog::update::targets(&self.doc.p, &m);
                            self.personal.comparison =
                                self.personal.updates.is_empty().then(|| {
                                    "没有可替换的其他版本，旧素材不会按名称自动匹配。".into()
                                });
                        }
                        let mut selected = None;
                        for (i, t) in self.personal.updates.iter_mut().enumerate() {
                            ui.push_id(i, |ui| {
                                ui.separator();
                                ui.label(&t.summary);
                                ui.weak("保留定义 ID、旧依赖、舞台位置和动作，不重建图层结构。");
                                if t.can_merge {
                                    ui.checkbox(
                                        &mut t.merge_layers,
                                        "同时合并未在舞台修改的图层属性",
                                    );
                                }
                                let label = if t.conflicts > 0 {
                                    "确认覆盖本地改动并更新"
                                } else {
                                    "更新这个副本"
                                };
                                if ui.button(label).clicked() {
                                    selected = Some(t.clone());
                                }
                            });
                        }
                        if let Some(target) = selected {
                            self.apply_personal(&row, m.clone(), false, Some(target), None)?;
                            return Ok(());
                        }
                        if ui.button("仅导入").clicked() {
                            self.import_personal(&row, m.clone(), false)?;
                        }
                        if ui
                            .button(if kind == "actors" {
                                "导入并放置首个模型"
                            } else {
                                "导入并放置"
                            })
                            .clicked()
                        {
                            self.import_personal(&row, m.clone(), true)?;
                        }
                    }
                    if !self.personal.welcome {
                        ui.separator();
                        if ui.button("从本工程保存新版本…").clicked() {
                            self.personal.prior = Some((id.to_owned(), latest));
                            self.personal.selected = None;
                            self.personal.active = false;
                            if kind == "project" {
                                self.collect_personal(kind, "")
                            } else {
                                self.status = "请对同类型素材点击「收进库」".into()
                            }
                        }
                        if ui.button("移入回收站").clicked() {
                            Store::current()?.flag(id, "trash")?;
                            self.personal.reset()
                        }
                    }
                    Ok(())
                })
                .and_then(|x| x.inner)
                .transpose()?;
            if !open {
                self.personal.selected = None;
            }
        }
        Ok(())
    }
}
fn details(ui: &mut Ui, m: &V) {
    ui.heading(st(m, "title"));
    if !st(m, "tags").is_empty() {
        ui.weak(st(m, "tags"));
    }
    if m["kind"] == "project" {
        let meta = &m["data"]["base"]["meta"];
        ui.label(format!(
            "{} × {} · {} fps · {} 集",
            meta["resolution"]["w"],
            meta["resolution"]["h"],
            meta["fps"],
            arr(&m["data"]["base"], "episodes").len()
        ));
    }
    let Some(files) = m["files"].as_object() else {
        ui.label("清单损坏");
        return;
    };
    let bytes: u128 = files
        .values()
        .filter_map(|v| v["size"].as_u64())
        .map(u128::from)
        .sum();
    ui.label(format!(
        "{} 项素材 · {} 个文件 · {:.2} MiB",
        arr(&m["data"], "entries").len(),
        files.len(),
        bytes as f64 / 1048576.
    ));
    e::ScrollArea::vertical().max_height(130.).show(ui, |ui| {
        for e in arr(&m["data"], "entries") {
            ui.label(st(&e["item"], "name"));
        }
    });
}
