use super::*;
use crate::project::asset_links::organization::{self, Key, Report};
use std::sync::{Arc, Mutex};

enum Outcome {
    Scan(Report, Option<String>),
    Clean(V, usize),
}

type Job = Arc<Mutex<mpsc::Receiver<anyhow::Result<Outcome>>>>;

#[derive(Default, Clone)]
struct State {
    path: PathBuf,
    snapshot: Option<Arc<V>>,
    report: Option<Arc<Report>>,
    selected: BTreeSet<Key>,
    job: Option<Job>,
    confirming: bool,
    unused_only: bool,
    message: String,
    error: String,
}

pub(super) fn tab(ui: &mut Ui) -> bool {
    let id = ui.scope_id().with("resource-tab");
    let mut stats = ui.data(|data| data.get_temp::<bool>(id)).unwrap_or(false);
    ui.horizontal(|ui| {
        ui.selectable_value(&mut stats, false, "文件与重关联");
        ui.selectable_value(&mut stats, true, "统计与整理");
    });
    ui.data_mut(|data| data.insert_temp(id, stats));
    ui.separator();
    stats
}

pub(super) fn show(ui: &mut Ui, doc: &mut Document) {
    let id = ui.scope_id().with("resource-organization");
    let mut state = ui
        .data_mut(|data| data.remove_temp::<State>(id))
        .unwrap_or_default();
    if state.path != doc.path {
        state = State {
            path: doc.path.clone(),
            ..State::default()
        };
    }
    state.show(ui, doc);
    ui.data_mut(|data| data.insert_temp(id, state));
}

impl State {
    fn run(&mut self, ui: &Ui, work: impl FnOnce() -> anyhow::Result<Outcome> + Send + 'static) {
        let (sender, receiver) = mpsc::channel();
        let ctx = ui.ctx().clone();
        self.error.clear();
        self.job = Some(Arc::new(Mutex::new(receiver)));
        std::thread::spawn(move || {
            let _ = sender.send(work());
            ctx.request_repaint();
        });
    }

    fn scan(&mut self, ui: &Ui, doc: &Document) {
        let p = Arc::new(doc.p.clone());
        let path = doc.path.clone();
        let root = doc.root().to_owned();
        self.snapshot = Some(p.clone());
        self.report = None;
        self.selected.clear();
        self.confirming = false;
        self.run(ui, move || {
            let mut warning = None;
            let index = if crate::package::native(&path) && path.is_file() {
                crate::package::index(&path).unwrap_or_else(|err| {
                    warning = Some(format!("无法读取已保存的素材清单：{err:#}"));
                    Default::default()
                })
            } else {
                Default::default()
            };
            Ok(Outcome::Scan(
                organization::scan(&p, &root, &index)?,
                warning,
            ))
        });
    }

    fn show(&mut self, ui: &mut Ui, doc: &mut Document) {
        if self.snapshot.is_none() {
            self.scan(ui, doc);
        }
        let result = self
            .job
            .as_ref()
            .filter(|_| ui.is_enabled())
            .and_then(|job| match job.lock().unwrap().try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err(anyhow::anyhow!("后台任务中断，请重新检查")))
                }
            });
        let current = self.snapshot.as_deref() == Some(&doc.p);
        if let Some(result) = result {
            self.job = None;
            if current {
                match result {
                    Ok(Outcome::Scan(report, warning)) => {
                        self.report = Some(Arc::new(report));
                        self.error = warning.unwrap_or_default();
                    }
                    Ok(Outcome::Clean(project, count)) => {
                        doc.p = project;
                        self.message = format!("已移除 {count} 个库条目，磁盘素材已保留。");
                        self.scan(ui, doc);
                    }
                    Err(err) => self.error = format!("{err:#}"),
                }
            }
        }
        if !self.message.is_empty() {
            ui.label(&self.message);
        }
        if self.job.is_some() {
            ui.spinner();
            return;
        }
        if !self.error.is_empty() {
            ui.colored_label(e::Color32::LIGHT_RED, &self.error);
        }
        if !current {
            self.confirming = false;
            self.selected.clear();
            ui.weak("工程已变更，请重新检查。");
        }
        if ui.button("重新检查").clicked() {
            self.message.clear();
            self.scan(ui, doc);
            return;
        }
        let Some(report) = self.report.clone().filter(|_| current) else {
            return;
        };
        if self.confirming {
            ui.heading("确认移除所选库条目");
            ui.label(
                "请核对依赖动态寻址的插件和外部工作流。清理范围仅为工程库条目，磁盘素材会保留。",
            );
            e::ScrollArea::vertical()
                .id_salt("cleanup-selection")
                .max_height(240.)
                .show(ui, |ui| {
                    for row in report
                        .entries
                        .iter()
                        .filter(|row| self.selected.contains(&row.key))
                    {
                        ui.label(format!("{} · {} ({})", row.category, row.name, row.key.id));
                    }
                });
            ui.horizontal(|ui| {
                if ui
                    .button(format!("确认移除 {} 项", self.selected.len()))
                    .clicked()
                {
                    let mut p = doc.p.clone();
                    let root = doc.root().to_owned();
                    let selected = self.selected.clone();
                    self.confirming = false;
                    self.run(ui, move || {
                        let count = organization::clean(&mut p, &root, &selected)?;
                        Ok(Outcome::Clean(p, count))
                    });
                }
                if ui.button("取消").clicked() {
                    self.confirming = false;
                }
            });
            return;
        }

        stats(ui, &report);
        let unused = report
            .entries
            .iter()
            .filter(|entry| entry.removable)
            .count();
        ui.horizontal_wrapped(|ui| {
            ui.label(format!(
                "{} 个道具、背景和音频条目 · {unused} 项未发现静态引用",
                report.entries.len()
            ));
            ui.checkbox(&mut self.unused_only, "仅显示可整理条目");
            if ui
                .add_enabled(
                    !self.selected.is_empty(),
                    e::Button::new(format!("移除所选 {} 项…", self.selected.len())),
                )
                .clicked()
            {
                self.confirming = true;
            }
        });
        e::ScrollArea::vertical()
            .id_salt("resource-usage")
            .max_height(320.)
            .show(ui, |ui| {
                for (i, row) in report.entries.iter().enumerate() {
                    if self.unused_only && !row.removable {
                        continue;
                    }
                    ui.push_id(i, |ui| {
                        ui.horizontal(|ui| {
                            let mut selected = self.selected.contains(&row.key);
                            if ui
                                .add_enabled(
                                    row.removable,
                                    e::Checkbox::without_text(&mut selected),
                                )
                                .changed()
                            {
                                if selected {
                                    self.selected.insert(row.key.clone());
                                } else {
                                    self.selected.remove(&row.key);
                                }
                            }
                            let title = format!("{} · {} ({})", row.category, row.name, row.key.id);
                            if row.references.is_empty() {
                                ui.label(title);
                            } else {
                                ui.collapsing(title, |ui| {
                                    for at in &row.references {
                                        ui.monospace(at);
                                    }
                                });
                            }
                        });
                    });
                }
            });
    }
}

fn stats(ui: &mut Ui, report: &Report) {
    ui.weak("文件数与大小按解析后的路径去重，包含可识别的音频伴随时间文件。");
    e::Grid::new("resource-stats").striped(true).show(ui, |ui| {
        for label in [
            "类型",
            "路径 / 引用",
            "工程内 · 大小",
            "外部 · 大小",
            "缺失 / 不可读",
        ] {
            ui.strong(label);
        }
        ui.end_row();
        for (kind, row) in &report.stats {
            ui.label(*kind);
            ui.label(format!("{} / {}", row.paths, row.pointers))
                .on_hover_text(format!("{} 条隐式伴随文件路径", row.companions));
            ui.label(format!("{} · {}", row.internal, size(row.internal_bytes)));
            ui.label(format!("{} · {}", row.external, size(row.external_bytes)));
            ui.label(format!("{} / {}", row.missing, row.unavailable));
            ui.end_row();
        }
    });
    ui.separator();
}

fn size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.2} MiB", bytes as f64 / (1024. * 1024.))
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.)
    } else {
        format!("{bytes} B")
    }
}
