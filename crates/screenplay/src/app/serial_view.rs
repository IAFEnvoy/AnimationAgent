use super::*;
use serial::{Book, Mode, Options};
#[derive(Default)]
pub(super) struct Panel {
    open: bool,
    id: String,
    opt: Options,
    plan: Option<Book>,
    saved: bool,
    error: String,
    rows: Vec<Row>,
    page: usize,
    pending: Option<std::sync::mpsc::Receiver<Vec<Row>>>,
}
struct Row {
    label: String,
    done: bool,
}
enum Action {
    Preview,
    Save,
    Create(usize),
    Open(String),
    Back,
    Refresh,
}
impl Panel {
    pub(super) fn show(&mut self, d: &Aascript) {
        *self = Self {
            open: true,
            id: d.header().id.clone(),
            ..Default::default()
        };
        match serial::book(d) {
            Ok(Some(p)) => {
                self.opt = p.options.clone();
                self.plan = Some(p);
                self.saved = true;
            }
            Err(e) => self.error = e.to_string(),
            _ => {}
        }
    }
    fn refresh(&mut self, path: &Path, d: &Aascript) {
        self.rows.clear();
        self.pending = None;
        let Some(plan) = self.plan.clone() else {
            return;
        };
        let path = path.to_owned();
        let parent = d.header().id.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let mut rows = vec![];
            let mut previous = None;
            for (i, s) in plan.slots.iter().enumerate() {
                let mut next = None;
                let mut done = false;
                let label = if let Some(file) = s.drafts.last() {
                    let result = (|| -> Result<String> {
                        let doc = package::read(&serial::sibling(&path, file)?)?;
                        let b = serial::binding(&doc)?.context("非连载稿")?;
                        ensure!(
                            b.parent == parent
                                && b.hash == plan.hash
                                && b.start == s.start
                                && b.end == s.end
                                && b.number as usize == i + 1,
                            "分集不匹配"
                        );
                        if i > 0
                            && plan.options.continuity
                            && previous.as_ref() != Some(&b.previous)
                        {
                            return Ok("上集已变化 · 待重写".into());
                        }
                        let count = doc
                            .scenes
                            .iter()
                            .filter(|s| s.accepted.is_some() && !s.stale)
                            .count();
                        done = serial::accepted(&doc);
                        if done {
                            next = Some(serial::digest(&doc)?);
                        }
                        let mapped = doc
                            .scenes
                            .iter()
                            .filter(|s| s.project_scene_id.is_some())
                            .count();
                        Ok(format!(
                            "{} {count}/{} 场 · {}",
                            if done { "已采纳" } else { "创作中" },
                            doc.scenes.len(),
                            if mapped == 0 {
                                "导入未确认".to_string()
                            } else {
                                format!("已映射 {mapped} 场")
                            }
                        ))
                    })();
                    result.unwrap_or_else(|_| "文件缺失或不匹配".into())
                } else {
                    "未开始".into()
                };
                rows.push(Row { label, done });
                previous = next;
            }
            let _ = tx.send(rows);
        });
    }
    fn draw(&mut self, ui: &mut Ui, d: &Aascript, enabled: bool) -> Option<Action> {
        let mut action = None;
        if !self.error.is_empty() {
            ui.colored_label(theme::DANGER, &self.error);
        }
        if d.header().extra.contains_key(serial::CHILD) {
            if let Ok(Some(b)) = serial::binding(d) {
                ui.heading(format!("第 {} 集 · {}", b.number, d.title()));
                ui.label(format!(
                    "原文字符 [{}–{}) · 总稿 {}",
                    b.start, b.end, b.file
                ));
                ui.label("保存后回到总稿，可以继续下一集或为本集另开新版本。");
                if ui
                    .add_enabled(enabled, e::Button::new("保存并返回连载总稿"))
                    .clicked()
                {
                    action = Some(Action::Back)
                }
                if !b.recap.is_empty() {
                    ui.separator();
                    ui.strong("上集连续性摘要（会随创作请求发送）");
                    ui.label(b.recap);
                }
            }
            return action;
        }
        let before = self.opt.clone();
        let opt = &mut self.opt;
        ui.horizontal_wrapped(|ui| {
            for (mode, name) in [
                (Mode::Free, "自由改编"),
                (Mode::Chapter, "每章一集"),
                (Mode::Group, "合并章节"),
                (Mode::Timed, "目标时长"),
                (Mode::Custom, "自定义"),
            ] {
                ui.selectable_value(&mut opt.mode, mode, name);
            }
        });
        if opt.mode == Mode::Free {
            ui.label("关闭此窗口即可沿用自由改编。已保存的连载计划不会删除。");
            return None;
        }
        let idx = &d.sources.index;
        let selected = idx.range_chapters();
        let mut range = selected.iter().filter(|c| c.chunk_count > 0);
        if let Some(first) = range.next() {
            let last = range.next_back().unwrap_or(first);
            ui.label(format!(
                "取材：{} → {}（在小说取材页更改范围）",
                first.title, last.title
            ));
        }
        ui.horizontal_wrapped(|ui| {
            if opt.mode == Mode::Group {
                ui.label("每集");
                ui.add(e::DragValue::new(&mut opt.n).range(1..=9999).suffix(" 章"));
            }
            ui.label("目标");
            ui.add(
                e::DragValue::new(&mut opt.minutes)
                    .range(1..=600)
                    .suffix(" 分钟"),
            );
            ui.add(
                e::DragValue::new(&mut opt.rate)
                    .range(30..=5000)
                    .suffix(" 原文字/分钟"),
            );
        });
        if opt.mode == Mode::Custom {
            ui.label("按取材页的章节序号填写，每段一集，须连续覆盖所选范围");
            ui.add(
                TextEdit::singleline(&mut opt.custom)
                    .hint_text("例如 1-3,4,5-7")
                    .desired_width(f32::INFINITY),
            );
        }
        ui.horizontal_wrapped(|ui| {
            if opt.mode == Mode::Timed {
                ui.checkbox(&mut opt.merge, "合并短章");
                ui.checkbox(&mut opt.split, "拆分长章");
            }
            ui.checkbox(&mut opt.title, "沿用章节标题");
            ui.checkbox(&mut opt.sequential, "要求按原文顺序叙事");
            ui.checkbox(&mut opt.continuity, "承接上集人物与剧情");
        });
        ui.weak("防剧透始终开启 · 只索引本集原文。时长是估算值，不代表配音实长。新稿保存在总稿旁，创建时会读取原文件并建立本集索引，不自动外发。\n开启承接时需依次采纳；重写另存版本，后续依赖旧版的集将提示重写。");
        if before != *opt {
            self.plan = None;
            self.saved = false;
            self.rows.clear();
            self.pending = None;
            self.error.clear();
            self.page = 0;
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("预览编排").clicked() {
                action = Some(Action::Preview)
            }
            if self.plan.is_some()
                && !self.saved
                && ui
                    .add_enabled(enabled, e::Button::new("保存为当前计划"))
                    .clicked()
            {
                action = Some(Action::Save)
            }
            if self.saved && ui.button("刷新进度").clicked() {
                action = Some(Action::Refresh)
            }
        });
        let Some(plan) = &self.plan else {
            return action;
        };
        if !self.saved {
            ui.weak(
                "保存将替换当前编排。仅同配置、同集号且范围未变的版本保留关联；旧稿文件不会删除。",
            );
        }
        let total = plan.slots.len();
        if total == 0 {
            return action;
        }
        let outdated = self.saved
            && (!idx.status.is_usable()
                || !d.sources.materials.iter().any(|m| {
                    m.id == plan.source
                        && d.references.files.iter().any(|r| {
                            Some(&r.id) == m.external_reference.as_ref() && r.sha256 == plan.hash
                        })
                }));
        if outdated {
            ui.colored_label(
                theme::DANGER,
                "来源已变更或索引不可用。以下仅为历史进度，请核对原文后重新预览。",
            );
        }
        let done = self.rows.iter().filter(|r| r.done).count();
        ui.add(
            e::ProgressBar::new(done as f32 / total as f32)
                .text(format!("已采纳 {done} / {total} 集")),
        );
        if self.saved && !outdated && self.pending.is_none() {
            if let Some(i) = self.rows.iter().position(|r| !r.done) {
                if ui
                    .add_enabled(
                        enabled,
                        e::Button::new(format!("继续改编 · 第 {} 集", i + 1)),
                    )
                    .clicked()
                {
                    self.page = i / 20;
                    action = Some(if let Some(f) = plan.slots[i].drafts.last() {
                        Action::Open(f.clone())
                    } else {
                        Action::Create(i)
                    });
                }
            }
        }
        if total > 20 {
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(self.page > 0, e::Button::new("上一页"))
                    .clicked()
                {
                    self.page -= 1;
                }
                ui.label(format!("{} / {}", self.page + 1, total.div_ceil(20)));
                if ui
                    .add_enabled((self.page + 1) * 20 < total, e::Button::new("下一页"))
                    .clicked()
                {
                    self.page += 1;
                }
            });
        }
        for (i, s) in plan.slots.iter().enumerate().skip(self.page * 20).take(20) {
            ui.push_id(i, |ui| {
                ui.separator();
                ui.strong(format!("第 {} 集 · {}", i + 1, s.title));
                ui.weak(format!(
                    "第 {}–{} 章 · 原文 [{}–{}) · {} 字 ≈ {:.1} 分钟",
                    s.first,
                    s.last,
                    s.start,
                    s.end,
                    s.chars,
                    s.chars as f32 / opt.rate.max(1) as f32
                ));
                if self.saved {
                    ui.horizontal_wrapped(|ui| {
                        if let Some(row) = self.rows.get(i) {
                            ui.label(&row.label);
                        }
                        let allow = enabled
                            && !outdated
                            && (!opt.continuity
                                || i == 0
                                || self.rows.get(i - 1).is_some_and(|r| r.done));
                        if ui
                            .add_enabled(
                                allow,
                                e::Button::new(if s.drafts.is_empty() {
                                    "新建分集"
                                } else {
                                    "重写为新稿"
                                }),
                            )
                            .clicked()
                        {
                            action = Some(Action::Create(i));
                        }
                        for (j, f) in s.drafts.iter().enumerate().rev() {
                            if ui
                                .add_enabled(enabled, e::Button::new(format!("打开 v{}", j + 1)))
                                .on_hover_text(f)
                                .clicked()
                            {
                                action = Some(Action::Open(f.clone()));
                            }
                        }
                    });
                }
            });
        }
        action
    }
}
impl ScreenplayApp {
    pub(super) fn serial_panel(&mut self, ctx: &e::Context) {
        if !self.serial_ui.open {
            return;
        }
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let d = session.document();
        let panel = &mut self.serial_ui;
        if panel.id != d.header().id {
            panel.open = false;
            return;
        }
        if panel.saved
            && panel
                .plan
                .as_ref()
                .is_some_and(|p| p.slots.is_empty() || p.slots.len() > 9999)
        {
            panel.saved = false;
            panel.plan = None;
            panel.error = "无效的分集数量，请重新预览".into();
        }
        if panel.saved
            && panel.rows.is_empty()
            && panel.pending.is_none()
            && let Some(path) = session.path()
        {
            panel.refresh(path, d);
        }
        if let Some(rx) = &panel.pending {
            match rx.try_recv() {
                Ok(rows) => {
                    panel.rows = rows;
                    panel.pending = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100))
                }
                Err(_) => {
                    panel.pending = None;
                    panel.error = "读取进度失败".into();
                }
            }
        }
        let enabled = !self.library.running()
            && !self.workflow.has_active()
            && !session.is_read_only()
            && self.library.open_consent.is_none()
            && self.workflow_confirm.is_none();
        let mut open = true;
        let mut action = None;
        e::Window::new("章节编排与连载")
            .open(&mut open)
            .resizable(true)
            .default_width(620.)
            .max_height((ctx.content_rect().height() - 100.).max(200.))
            .vscroll(true)
            .show(ctx, |ui| {
                action = panel.draw(ui, d, enabled);
            });
        panel.open = open;
        if let Some(a) = action {
            self.serial_ui.error.clear();
            if let Err(e) = self.serial_action(a, ctx) {
                self.serial_ui.error = format!("{e:#}");
            }
        }
    }
    fn preview_serial(&self) -> Result<Book> {
        let d = self.session.as_ref().unwrap().document();
        let rt = self
            .library
            .runtime
            .as_ref()
            .context("请先在小说取材页建立或载入索引")?;
        let mut plan = serial::plan(d, rt, self.serial_ui.opt.clone())?;
        if let Some(old) = serial::book(d)?
            && old.hash == plan.hash
            && old.source == plan.source
            && old.options == plan.options
        {
            for (s, o) in plan.slots.iter_mut().zip(old.slots) {
                if s.start == o.start && s.end == o.end {
                    s.drafts = o.drafts;
                }
            }
        }
        Ok(plan)
    }
    fn serial_action(&mut self, a: Action, ctx: &e::Context) -> Result<()> {
        if matches!(a, Action::Preview) {
            let plan = self.preview_serial()?;
            self.serial_ui.plan = Some(plan);
            self.serial_ui.saved = false;
            self.serial_ui.rows.clear();
            self.serial_ui.pending = None;
            self.serial_ui.page = 0;
            return Ok(());
        }
        if matches!(a, Action::Refresh) {
            self.serial_ui.rows.clear();
            self.serial_ui.pending = None;
            return Ok(());
        }
        if (self.dirty || self.session.as_ref().unwrap().path().is_none())
            && !self.save_current()?
        {
            return Ok(());
        }
        let session = self.session.as_ref().unwrap();
        let d = session.document();
        let path = session.path().context("请先保存总稿")?.to_owned();
        let mut created = false;
        let mut back = false;
        let target = match a {
            Action::Back => {
                let b = serial::binding(d)?.context("缺少总稿记录")?;
                let p = serial::sibling(&path, &b.file)?;
                ensure!(package::read(&p)?.header().id == b.parent, "总稿标识不匹配");
                back = true;
                p
            }
            Action::Open(file) => {
                let p = serial::sibling(&path, &file)?;
                let plan = serial::book(d)?.context("没有计划")?;
                let i = plan
                    .slots
                    .iter()
                    .position(|s| s.drafts.contains(&file))
                    .context("版本未登记")?;
                plan.check(d, &package::read(&p)?, i)?;
                p
            }
            Action::Create(_) | Action::Save => {
                let mut plan = self.preview_serial()?;
                ensure!(
                    self.serial_ui.plan.as_ref() == Some(&plan),
                    "范围、索引或设置已变更，请重新预览"
                );
                let mut next = d.clone();
                let mut new_file = None;
                if let Action::Create(i) = a {
                    ensure!(serial::book(d)?.as_ref() == Some(&plan), "请先保存计划");
                    let prev = if i > 0 && plan.options.continuity {
                        let f = plan.slots[i - 1].drafts.last().context("请先改编上一集")?;
                        Some(package::read(&serial::sibling(&path, f)?)?)
                    } else {
                        None
                    };
                    let child = plan.child(d, &path, i, prev.as_ref())?;
                    let file = format!(
                        "EP{:04}-v{}-{}.aascript",
                        i + 1,
                        plan.slots[i].drafts.len() + 1,
                        &source_index::sha256_hex(child.header().id.as_bytes())[..12]
                    );
                    let p = serial::sibling(&path, &file)?;
                    package::write(&p, &child, false)?;
                    plan.slots[i].drafts.push(file);
                    new_file = Some(p);
                }
                next.header_mut()
                    .extra
                    .insert(serial::BOOK.into(), serde_json::to_value(&plan)?);
                self.session
                    .as_mut()
                    .unwrap()
                    .commit_prepared(next)
                    .with_context(|| {
                        format!(
                            "总稿未更新；已写出的独立新稿：{}",
                            new_file
                                .as_ref()
                                .map_or("无".to_string(), |p| p.display().to_string())
                        )
                    })?;
                self.dirty = false;
                self.serial_ui.plan = Some(plan);
                self.serial_ui.saved = true;
                self.serial_ui.rows.clear();
                self.serial_ui.pending = None;
                let Some(p) = new_file else { return Ok(()) };
                created = true;
                p
            }
            _ => unreachable!(),
        };
        self.open_path(&target);
        let session = self.session.as_ref().unwrap();
        ensure!(session.path() == Some(target.as_path()), "无法切换剧本");
        self.left_tab = LeftTab::Library;
        self.serial_ui.open = false;
        if back {
            self.serial_ui.show(session.document());
        }
        if created {
            self.agent_mode = AgentMode::Create;
            self.request_local_index(ctx);
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn sp07_workbench_create_return_rewrite() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let ctx = e::Context::default();
    let mut app = ScreenplayApp::new(crate::Cli::default(), ctx.clone());
    app.library.store = Some(crate::index_store::IndexStore::open(
        dir.path().join("test.db"),
    )?);
    let txt = dir.path().join("原创.txt");
    std::fs::write(
        &txt,
        "第一章 纸鸢\n风吹过山谷。\n第二章 大海\n鱼儿游过礁石。",
    )?;
    let mut d = Aascript::new("总稿", InputKind::Novel);
    d.attach_external_source(&txt, &fingerprint_file(&txt)?)?;
    let path = dir.path().join("总稿.aascript");
    package::write(&path, &d, false)?;
    app.open_path(&path);
    app.request_local_index(&ctx);
    let wait = |app: &mut ScreenplayApp| -> Result<()> {
        let start = std::time::Instant::now();
        while app.library.running() && start.elapsed().as_secs() < 8 {
            app.poll_source_library(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        ensure!(app.library.runtime.is_some(), "{:?}", app.library.error);
        Ok(())
    };
    wait(&mut app)?;
    app.serial_ui.show(app.session.as_ref().unwrap().document());
    app.serial_ui.opt.mode = Mode::Chapter;
    app.serial_action(Action::Preview, &ctx)?;
    app.serial_action(Action::Save, &ctx)?;
    let _ = ctx.run_ui(Default::default(), |ui| app.serial_panel(ui.ctx()));
    for version in 1..=2 {
        app.serial_action(Action::Create(0), &ctx)?;
        wait(&mut app)?;
        let rt = app.library.runtime.as_ref().unwrap();
        assert_eq!(rt.chapters.len(), 1);
        assert_eq!(rt.chapters[0].title, "第一章 纸鸢");
        app.serial_action(Action::Back, &ctx)?;
        wait(&mut app)?;
        let saved = serial::book(&package::read(&path)?)?.unwrap();
        assert_eq!(saved.slots[0].drafts.len(), version);
        assert!(
            saved.slots[0]
                .drafts
                .iter()
                .all(|f| dir.path().join(f).is_file())
        );
    }
    assert!(app.serial_action(Action::Create(1), &ctx).is_err());
    Ok(())
}
