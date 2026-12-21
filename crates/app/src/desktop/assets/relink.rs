use super::*;
use crate::project::asset_links::{self, Match, Plan, Problem};
use std::sync::Mutex;

#[derive(Clone, Default)]
struct State {
    open: bool,
    problems: Vec<Problem>,
    plan: Option<Arc<Plan>>,
    chosen: BTreeSet<String>,
    error: Option<String>,
    job: Option<Arc<Mutex<Option<Result<Report>>>>>,
}

enum Report {
    Checked(Vec<Problem>),
    Matched(Plan),
}

impl State {
    fn scan(&mut self, ctx: &e::Context, doc: &Document, directory: Option<PathBuf>) {
        let p = doc.p.clone();
        let root = doc.root().to_owned();
        let ctx = ctx.clone();
        let job: Arc<Mutex<Option<Result<Report>>>> = Arc::default();
        self.error = None;
        self.plan = None;
        self.chosen.clear();
        self.job = Some(job.clone());
        std::thread::spawn(move || {
            let result = if let Some(dir) = directory {
                Plan::build(&p, &root, &dir).map(Report::Matched)
            } else {
                asset_links::inspect(&p, &root).map(Report::Checked)
            };
            *job.lock().unwrap() = Some(result);
            ctx.request_repaint();
        });
    }

    fn poll(&mut self) {
        let result = self.job.as_ref().and_then(|job| job.lock().unwrap().take());
        if let Some(result) = result {
            self.job = None;
            match result {
                Ok(Report::Checked(problems)) => self.problems = problems,
                Ok(Report::Matched(plan)) => {
                    self.problems = plan.rows.iter().map(|row| row.problem.clone()).collect();
                    self.chosen = plan
                        .rows
                        .iter()
                        .filter(|row| matches!(row.matched, Match::Ready(_)))
                        .map(|row| row.problem.raw.clone())
                        .collect();
                    self.plan = Some(Arc::new(plan));
                }
                Err(err) => self.error = Some(format!("{err:#}")),
            }
        }
    }
}

pub(super) fn controls(ui: &mut Ui, scope: e::Id, doc: &mut Document, status: &mut String) {
    let id = scope.with("asset-relink");
    let mut state = ui
        .data_mut(|d| d.remove_temp::<State>(id))
        .unwrap_or_default();
    if ui.button("素材缺失检查 / 重新定位…").clicked() {
        state.open = true;
        if state.job.is_none() {
            state.scan(ui.ctx(), doc, None);
        }
    }
    if !state.open {
        return;
    }
    state.poll();
    let mut open = true;
    e::Window::new("素材缺失检查与重新定位")
        .id(id)
        .open(&mut open)
        .default_width(540.)
        .show(ui.ctx(), |ui| {
            if state.job.is_some() {
                ui.spinner();
                ui.label("正在扫描素材…");
                return;
            }
            ui.horizontal_wrapped(|ui| {
                if ui.button("重新检查").clicked() {
                    state.scan(ui.ctx(), doc, None);
                }
                if ui.button("选目录并预览匹配…").clicked()
                    && let Some(dir) = rfd::FileDialog::new().set_directory(doc.root()).pick_folder()
                {
                    state.scan(ui.ctx(), doc, Some(dir));
                }
            });
            if state.job.is_some() {
                return;
            }
            if let Some(err) = &state.error {
                ui.colored_label(C::LIGHT_RED, err);
            }
            if state.problems.is_empty() && state.error.is_none() {
                ui.label("未发现缺失或不可读的素材引用");
            }
            let mut confirm = false;
            if let Some(plan) = state.plan.as_ref() {
                ui.label(format!("扫描目录：{}", plan.directory.display()));
                ui.weak("按文件名与路径后缀匹配。仅可确认无歧义且无冲突的项；只改工程引用，不移动或覆盖文件。");
                e::ScrollArea::vertical().max_height(360.).show(ui, |ui| {
                    for row in &plan.rows {
                        let raw = &row.problem.raw;
                        let label = format!("{}（{} 处引用）", raw, row.problem.locations.len());
                        match &row.matched {
                            Match::Ready(candidate) => {
                                let mut checked = state.chosen.contains(raw);
                                if ui.checkbox(&mut checked, label).changed() {
                                    if checked {
                                        state.chosen.insert(raw.clone());
                                    } else {
                                        state.chosen.remove(raw);
                                    }
                                }
                                ui.label(format!("→ {}", candidate.url));
                            }
                            Match::Ambiguous(paths) => {
                                ui.collapsing(format!("{label} · {} 个同优先级候选", paths.len()), |ui| {
                                    for path in paths {
                                        ui.label(path.display().to_string());
                                    }
                                });
                            }
                            Match::Conflict(path) => {
                                ui.label(format!("{label} · 候选已被占用或被多项匹配"))
                                    .on_hover_text(path.display().to_string());
                            }
                            Match::NoMatch => { ui.label(format!("{label} · 未找到匹配")); }
                            Match::Unavailable => { ui.label(format!("{label} · 路径无效、不可读或无法作为候选链接")); }
                        }
                        ui.separator();
                    }
                });
                confirm = ui.add_enabled(!state.chosen.is_empty(), e::Button::new(format!("确认重新定位 {} 项", state.chosen.len()))).clicked();
                if ui.button("取消本次预览").clicked() {
                    state.plan = None;
                    state.chosen.clear();
                    state.error = None;
                }
            } else {
                e::ScrollArea::vertical().max_height(360.).show(ui, |ui| {
                    for issue in &state.problems {
                        let reason = if issue.missing { "缺失" } else { "无效或不可读" };
                        ui.label(format!("{reason} · {}（{} 处引用）", issue.raw, issue.locations.len()))
                            .on_hover_text(issue.locations.iter().take(10).cloned().collect::<Vec<_>>().join("\n"));
                    }
                });
            }
            if confirm && let Some(plan) = state.plan.as_ref() {
                let root = doc.root().to_owned();
                match plan.apply(&mut doc.p, &root, &state.chosen) {
                    Ok(count) => {
                        *status = format!("已重新定位 {count} 处素材引用，未改动磁盘素材");
                        state.scan(ui.ctx(), doc, None);
                    }
                    Err(err) => {
                        state.error = Some(format!("未应用任何更改：{err:#}"));
                        state.plan = None;
                        state.chosen.clear();
                    }
                }
            }
        });
    if open {
        ui.data_mut(|d| d.insert_temp(id, state));
    }
}
