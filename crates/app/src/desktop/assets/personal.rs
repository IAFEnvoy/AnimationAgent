use super::*;
use crate::project::personal::{self as catalog, Plan, Store};
#[derive(Default)]
pub(in crate::desktop) struct Panel {
    quick: Option<(V, V)>,
    active: bool,
    pub(in crate::desktop) welcome: bool,
    pub(in crate::desktop) error: String,
    filter: String,
    query: String,
    page: usize,
    covers: std::collections::BTreeMap<String, PathBuf>,
    cache: Option<(String, Vec<V>)>,
    comparison: Option<String>,
    selected: Option<(V, i64, V)>,
    plan: Option<Plan>,
    prior: Option<(String, i64)>,
    job: Option<std::thread::JoinHandle<Result<Done>>>,
}
enum Done {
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
        store: Store,
    },
}
impl Panel {
    fn start(&mut self, worker: impl FnOnce() -> Result<Done> + Send + 'static) {
        if self.job.is_none() {
            self.error.clear();
            self.job = Some(std::thread::spawn(worker));
        }
    }
    fn reset(&mut self) {
        self.cache = None;
        self.page = 0;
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
        let filter = if templates { "project" } else { &self.filter };
        let token = format!("{filter}:{}:{}", self.page, self.query);
        if self.cache.as_ref().is_none_or(|(s, _)| s != &token) {
            let store = Store::current()?;
            let rows = store.list(self.query.trim(), filter, self.page * 50)?;
            self.covers = store.covers(&rows)?;
            self.cache = Some((token, rows));
        }
        let rows = self.cache.as_ref().unwrap().1.clone();
        if rows.is_empty() {
            ui.weak("暂无条目。可从本工程收录素材或保存工程模板。");
        }
        for row in &rows {
            let id = st(row, "id");
            let kind = st(row, "kind");
            let label =
                FIELDS
                    .iter()
                    .find(|f| f.0 == kind)
                    .map(|f| f.1)
                    .unwrap_or(if kind == "actors" {
                        "人物"
                    } else {
                        "工程模板"
                    });
            ui.push_id(id, |ui| -> Result<()> {
                ui.horizontal_wrapped(|ui| -> Result<()> {
                    if self.filter == "trash" && !templates {
                        if ui.small_button("恢复").clicked() {
                            Store::current()?.flag(id, "trash")?;
                            self.reset()
                        }
                        ui.label(st(row, "title"));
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
                        self.cache = None;
                    }
                    if let Some(path) = self.covers.get(id) {
                        let rect = e::Rect::from_min_size(ui.cursor().min, vec2(34., 34.));
                        if ui.is_rect_visible(rect) {
                            pictures::file_thumbnail(ui, path, 34.)
                        } else {
                            ui.allocate_space(rect.size());
                        }
                    }
                    let r = ui
                        .button(format!(
                            "{} · {}  v{}",
                            label,
                            st(row, "title"),
                            row["version"]
                        ))
                        .on_hover_text(st(row, "tags"));
                    if r.clicked() || r.double_clicked() {
                        let v = row["version"].as_i64().unwrap();
                        let m = Store::current()?.get(id, v)?;
                        if r.double_clicked() && kind != "project" {
                            self.quick = Some((row.clone(), m));
                            self.selected = None;
                        } else {
                            self.comparison = None;
                            self.selected = Some((row.clone(), v, m));
                        }
                    }
                    Ok(())
                })
                .inner
            })
            .inner?;
        }
        ui.horizontal(|ui| {
            if ui
                .add_enabled(self.page > 0, e::Button::new("上一页"))
                .clicked()
            {
                self.page -= 1
            }
            ui.label(format!("{}", self.page + 1));
            if ui
                .add_enabled(rows.len() == 50, e::Button::new("下一页"))
                .clicked()
            {
                self.page += 1
            }
            if ui.button("刷新").clicked() {
                self.reset()
            }
        });
        Ok(())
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
            ui.selectable_value(&mut self.personal.active, false, "本工程");
            ui.selectable_value(&mut self.personal.active, true, "我的素材库");
        });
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
        let path = self.doc.path.clone();
        ensure!(crate::package::native(&path), "请先另存为 .aaproj");
        let mut next = self.doc.p.clone();
        let id = st(row, "id").to_owned();
        let kind = st(row, "kind").to_owned();
        self.personal.selected = None;
        self.personal.start(move || {
            let hash = project_hash(&next);
            let store = Store::current()?;
            let item = store.import(m, &crate::package::parent(&path)?, &mut next)?;
            Ok(Done::Import {
                path,
                hash,
                next,
                kind,
                item,
                id,
                place,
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
                        ui.label("正在校验并处理素材…");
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
            match done {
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
                    store,
                } => {
                    ensure!(
                        self.doc.path == path && project_hash(&self.doc.p) == hash,
                        "工程已变更，请重新导入"
                    );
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
                        self.doc.save()
                    })();
                    if let Err(e) = result {
                        self.doc.p = old;
                        self.doc.object = selected;
                        return Err(e);
                    }
                    let _ = store.flag(&id, "used");
                    self.status = "已导入独立副本".into();
                }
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
                .open(&mut open)
                .show(ctx, |ui| -> Result<()> {
                    details(ui, &m);
                    let mut version = v;
                    if ui
                        .add(
                            e::DragValue::new(&mut version)
                                .range(1..=latest)
                                .prefix("版本 v"),
                        )
                        .changed()
                    {
                        self.personal.comparison = None;
                        self.personal.selected =
                            Some((row.clone(), version, Store::current()?.get(id, version)?));
                        return Ok(());
                    }
                    if latest > 1 {
                        let other = if v == latest { v - 1 } else { latest };
                        if ui.button(format!("对比 v{other} → v{v}")).clicked() {
                            let prev = Store::current()?.get(id, other)?;
                            self.personal.comparison = Some(catalog::changes(&prev, &m));
                        }
                        if let Some(summary) = &self.personal.comparison {
                            ui.label(summary);
                        }
                    }
                    if kind == "project" {
                        if ui.button("选择新工程路径…").clicked()
                            && let Some(p) =
                                save_dialog().set_file_name("新工程.aaproj").save_file()
                        {
                            self.personal.load(&row, m.clone(), Some(p))?;
                        }
                    } else {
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
    let bytes: u64 = files.values().filter_map(|v| v["size"].as_u64()).sum();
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
