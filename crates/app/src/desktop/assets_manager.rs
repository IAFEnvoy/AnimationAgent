//! Project-wide asset inventory. The caller owns the window and document save cycle.
mod audit;
mod operations;
#[cfg(test)]
mod tests;

use crate::{
    document::Document,
    project::{
        asset_links::{self as links, Match, Plan},
        package,
    },
};
use anyhow::{Context, Result, ensure};
use egui::{ScrollArea, Ui};
use operations::{Change, Created, Entry};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::mpsc,
};

enum Preview {
    Batch(Plan, BTreeSet<String>),
    Change(Change),
}
enum Report {
    Inventory(Vec<Entry>, audit::Audit),
    Preview(Preview),
    Applied(Value, usize, Option<Created>),
}

#[derive(Default)]
pub(super) struct Manager {
    project: Option<PathBuf>,
    snapshot: Value,
    rows: Vec<Entry>,
    audit: audit::Audit,
    changes: BTreeMap<String, &'static str>,
    scans: usize,
    scanned: bool,
    kind: audit::Kind,
    unused: bool,
    changed_only: bool,
    job: Option<mpsc::Receiver<Result<Report>>>,
    preview: Option<Preview>,
    query: String,
    problems_only: bool,
    message: String,
    error: String,
}

impl Manager {
    fn run(
        &mut self,
        ui: &Ui,
        work: impl FnOnce(Value, PathBuf) -> Result<Report> + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        let ctx = ui.ctx().clone();
        let p = self.snapshot.clone();
        let root = self
            .project
            .as_deref()
            .and_then(Path::parent)
            .unwrap_or(Path::new("."))
            .to_owned();
        self.error.clear();
        self.preview = None;
        self.job = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(work(p, root));
            ctx.request_repaint();
        });
    }

    fn scan(&mut self, ui: &Ui, doc: &Document) {
        self.project = Some(doc.path.clone());
        self.snapshot = doc.p.clone();
        self.scanned = false;
        self.rows.clear();
        self.audit.unused.clear();
        self.audit.warning = None;
        self.changes.clear();

        self.run(ui, |p, root| {
            let rows = operations::inspect(&p, &root)?;
            let audit = audit::scan(&p, &root, &rows)?;
            Ok(Report::Inventory(rows, audit))
        });
    }

    fn poll(&mut self, ui: &Ui, doc: &mut Document) {
        let Some(rx) = &self.job else { return };
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err(anyhow::anyhow!("后台任务中断，请重新检查")),
        };
        self.job = None;
        if doc.p != self.snapshot {
            drop(result);
            self.message = "工程已变化，丢弃旧结果并重新检查。".into();
            self.scan(ui, doc);
            return;
        }
        match result {
            Ok(Report::Inventory(rows, audit)) => {
                self.changes = audit::changes(
                    (self.scans > 0).then_some(&self.audit.observations),
                    &audit.observations,
                );
                self.scans += 1;
                self.scanned = true;
                self.audit = audit;
                self.rows = rows;
            }
            Ok(Report::Preview(plan)) => self.preview = Some(plan),
            Ok(Report::Applied(p, n, guard)) => {
                doc.p = p;
                if let Some(files) = guard {
                    files.keep();
                }
                self.message = format!("已更新 {n} 处引用，请保存工程。原素材未改动。");
                self.scan(ui, doc);
            }
            Err(e) => self.error = format!("{e:#}"),
        }
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, doc: &mut crate::document::Document) {
        if self.project.as_ref() != Some(&doc.path) {
            *self = Self::default();
            self.scan(ui, doc);
        }
        self.poll(ui, doc);
        if !self.message.is_empty() {
            ui.label(&self.message);
        }
        if !self.error.is_empty() {
            ui.colored_label(egui::Color32::LIGHT_RED, &self.error);
        }
        if self.job.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("正在检查或处理素材…");
            });
            return;
        }
        if !self.scanned || self.snapshot != doc.p {
            self.preview = None;
            ui.label("没有当前工程的有效检查结果，请重新检查。");
            if ui.button("重新检查").clicked() {
                self.scan(ui, doc);
            }
            return;
        }
        if let Some(plan) = self.preview.as_mut() {
            let (confirm, cancel) = preview(ui, plan, &self.rows);
            if cancel {
                self.preview = None;
            } else if confirm && let Some(plan) = self.preview.take() {
                self.run(ui, move |mut p, root| {
                    let (count, guard) = match plan {
                        Preview::Batch(plan, chosen) => (plan.apply(&mut p, &root, &chosen)?, None),
                        Preview::Change(change) => change.apply(&mut p, &root)?,
                    };
                    Ok(Report::Applied(p, count, guard))
                });
            }
            return;
        }
        let broken = self
            .rows
            .iter()
            .filter(|r| {
                r.path.is_none()
                    || matches!(
                        self.audit.observations.get(&r.raw),
                        Some(audit::Observation::Unavailable)
                    )
            })
            .count();
        let refs = self.rows.iter().map(|r| r.refs.len()).sum::<usize>();
        ui.label(format!(
            "{} 条路径 · {refs} 处引用 · {broken} 项异常 · 文件占用 {}（按实际路径去重）",
            self.rows.len(),
            size(operations::total(&self.rows))
        ));
        ui.horizontal_wrapped(|ui| {
            if ui.button("重新检查").clicked() {
                self.message.clear();
                self.scan(ui, doc);
            }
            if ui
                .add_enabled(broken > 0, egui::Button::new("批量重链接…"))
                .clicked()
                && let Some(dir) = dialog(doc).pick_folder()
            {
                self.run(ui, move |p, root| {
                    let plan = Plan::build(&p, &root, &dir)?;
                    let chosen = plan
                        .rows
                        .iter()
                        .filter(|r| matches!(r.matched, Match::Ready(_)))
                        .map(|r| r.problem.raw.clone())
                        .collect();
                    Ok(Report::Preview(Preview::Batch(plan, chosen)))
                });
            }
            if ui
                .add_enabled(
                    broken == 0 && !self.rows.is_empty(),
                    egui::Button::new("收集到工程目录…"),
                )
                .on_hover_text("先修复全部异常，再复制所有引用到新目录")
                .clicked()
            {
                self.run(ui, |p, root| {
                    Ok(Report::Preview(Preview::Change(Change::collect(
                        &p, &root,
                    )?)))
                });
            }
        });
        if self.job.is_some() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(
                &mut self.unused,
                false,
                format!("工程引用（{}）", self.rows.len()),
            );
            ui.selectable_value(
                &mut self.unused,
                true,
                format!("未引用文件（{}）", self.audit.unused.len()),
            );
        });
        if self.unused {
            ui.weak(format!("仅列出本工程 assets/ 和 Collected-####/ 中未被当前工程引用的普通文件，共 {}。跳过链接，不代表其他工程未使用。",size(operations::total(&self.audit.unused))));
            if let Some(warning) = &self.audit.warning {
                ui.colored_label(egui::Color32::LIGHT_RED, warning);
            }
        } else {
            if self.scans == 1 {
                ui.weak("首次检查：为可读引用建立 SHA-256 基线，无更早记录。重新检查可对比变化。");
            } else {
                ui.weak(format!("第 {} 次检查 · 与上次检查共有的引用中，{} 项路径、内容或可读性变化。仅比较本会话相邻两次检查。",self.scans,self.changes.len()));
            }
            ui.horizontal_wrapped(|ui| {
                if ui.checkbox(&mut self.problems_only, "仅异常").changed() {
                    self.changed_only = false;
                }
                if ui.checkbox(&mut self.changed_only, "仅磁盘变化").changed() {
                    self.problems_only = false;
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            for kind in audit::Kind::FILTERS {
                ui.selectable_value(&mut self.kind, kind, kind.label());
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.query).hint_text("搜索路径或引用位置"));
        });
        ui.separator();
        let q = self.query.trim().to_lowercase();
        let mut single = None;
        ScrollArea::vertical()
            .id_salt("asset-inventory")
            .show(ui, |ui| {
                let mut visible = 0;
                let rows = if self.unused {
                    &self.audit.unused
                } else {
                    &self.rows
                };
                for row in rows {
                    let change = self.changes.get(&row.raw);
                    let unchecked = matches!(
                        self.audit.observations.get(&row.raw),
                        Some(audit::Observation::Unavailable)
                    );
                    if !self.kind.matches(Path::new(&row.raw))
                        || (!self.unused && self.problems_only && row.path.is_some() && !unchecked)
                        || (!self.unused && self.changed_only && change.is_none())
                        || !(row.raw.to_lowercase().contains(&q)
                            || row.refs.iter().any(|s| s.to_lowercase().contains(&q)))
                    {
                        continue;
                    }
                    visible += 1;
                    ui.push_id(&row.raw, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            if let Some(path) = &row.path {
                                ui.weak(format!(
                                    "{} · {} · {}",
                                    row.status,
                                    audit::Kind::of(path).label(),
                                    size(row.bytes)
                                ));
                                if ui
                                    .small_button("定位文件")
                                    .on_hover_text(path.display().to_string())
                                    .clicked()
                                    && let Err(e) = reveal(path)
                                {
                                    self.error = e.to_string();
                                }
                            } else {
                                ui.colored_label(egui::Color32::LIGHT_RED, row.status);
                            }
                            if !self.unused
                                && ui.small_button("单个重链接…").clicked()
                                && let Some(file) = dialog(doc).pick_file()
                            {
                                single = Some((row.raw.clone(), file));
                            }
                            if ui.small_button("复制路径").clicked() {
                                ui.ctx().copy_text(row.raw.clone());
                            }
                        });
                        ui.label(&row.raw);
                        if self.unused {
                            ui.separator();
                            return;
                        }
                        if let Some(status) = change {
                            ui.colored_label(egui::Color32::YELLOW, *status);
                        }
                        if unchecked && row.path.is_some() {
                            ui.colored_label(egui::Color32::LIGHT_RED, "文件 SHA-256 校验失败");
                        }
                        ui.collapsing(format!("{} 处引用", row.refs.len()), |ui| {
                            for at in &row.refs {
                                ui.horizontal_wrapped(|ui| {
                                    if let Some((ep, sc, obj)) = location(at)
                                        && ui.small_button("定位场景").clicked()
                                    {
                                        doc.select(ep, sc);
                                        if let Some(i) = obj
                                            && let Some(id) =
                                                doc.objs().get(i).and_then(|o| o["id"].as_str())
                                        {
                                            doc.object = id.to_owned();
                                        }
                                    }
                                    ui.label(at);
                                });
                            }
                        });
                        ui.separator();
                    });
                }
                if visible == 0 {
                    ui.weak("没有符合条件的文件");
                }
            });
        if let Some((raw, file)) = single {
            self.run(ui, move |p, root| {
                Ok(Report::Preview(Preview::Change(Change::single(
                    &p, &root, &raw, &file,
                )?)))
            });
        }
    }
}

fn dialog(doc: &Document) -> rfd::FileDialog {
    rfd::FileDialog::new().set_directory(doc.root())
}
fn size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1048576 {
        format!("{:.1} KiB", bytes as f64 / 1024.)
    } else {
        format!("{:.2} MiB", bytes as f64 / 1048576.)
    }
}
fn location(at: &str) -> Option<(usize, usize, Option<usize>)> {
    let parts = at.split('/').collect::<Vec<_>>();
    let ["", "episodes", ep, "scenes", sc, rest @ ..] = parts.as_slice() else {
        return None;
    };
    let obj = match rest {
        ["setup", "objects", i, ..] => i.parse().ok(),
        _ => None,
    };
    Some((ep.parse().ok()?, sc.parse().ok()?, obj))
}
fn reveal(path: &Path) -> Result<()> {
    use std::process::Command;
    ensure!(path.is_file(), "文件不存在，请重新检查");
    #[cfg(windows)]
    Command::new("explorer.exe")
        .arg("/select,")
        .arg(path.to_string_lossy().trim_start_matches(r"\\?\"))
        .spawn()?;
    #[cfg(target_os = "macos")]
    Command::new("open").arg("-R").arg(path).spawn()?;
    #[cfg(not(any(windows, target_os = "macos")))]
    Command::new("xdg-open")
        .arg(path.parent().context("没有父目录")?)
        .spawn()?;
    Ok(())
}
fn preview(ui: &mut Ui, plan: &mut Preview, rows: &[Entry]) -> (bool, bool) {
    ui.heading("确认素材变更");
    ui.weak("仅更新列出的素材引用，不移动或覆盖原文件。确认后仍需保存工程。");
    let mut count = 0;
    ScrollArea::vertical()
        .id_salt("asset-preview")
        .max_height((ui.available_height() - 48.).max(80.))
        .show(ui, |ui| match plan {
            Preview::Batch(plan, chosen) => {
                ui.label(format!("扫描目录：{}", plan.directory.display()));
                ui.weak("按文件名和路径后缀匹配。冲突或歧义项请返回列表单独处理。");
                for row in &plan.rows {
                    let raw = &row.problem.raw;
                    ui.label(format!("{raw} · {} 处引用", row.problem.locations.len()));
                    match &row.matched {
                        Match::Ready(file) => {
                            let mut checked = chosen.contains(raw);
                            if ui
                                .checkbox(&mut checked, format!("→ {}", file.url))
                                .changed()
                            {
                                if checked {
                                    chosen.insert(raw.clone());
                                } else {
                                    chosen.remove(raw);
                                }
                            }
                            if checked {
                                count += row.problem.locations.len();
                            }
                        }
                        Match::Ambiguous(paths) => {
                            ui.collapsing(format!("{raw} · 多个候选"), |ui| {
                                for path in paths {
                                    ui.label(path.display().to_string());
                                }
                            });
                        }
                        Match::Conflict(path) => {
                            ui.label(format!("已占用或多个素材争用：{}", path.display()));
                        }
                        Match::Unavailable => {
                            ui.label("路径无效、不可读或候选不可用");
                        }
                        Match::NoMatch => {
                            ui.label("未找到匹配");
                        }
                    }
                    ui.separator();
                }
            }
            Preview::Change(change) => {
                if let Some(dir) = &change.directory {
                    ui.label(format!(
                        "新建 {} · 复制 {} 个文件 · {}",
                        dir.display(),
                        change.copies().count(),
                        size(change.copies().map(|(_, _, bytes)| bytes).sum())
                    ));
                    ui.collapsing("复制明细（含音频时间文件）", |ui| {
                        for (path, name, bytes) in change.copies() {
                            ui.label(format!("{} → {name} · {}", path.display(), size(bytes)));
                        }
                    });
                } else {
                    ui.weak("单个重链接会替换该路径的所有引用，请核对文件类型和内容。");
                }
                for row in rows {
                    if let Some(url) = change.urls.get(&row.raw) {
                        count += row.refs.len();
                        ui.label(format!("{} · {} 处引用", row.raw, row.refs.len()))
                            .on_hover_text(row.refs.join("\n"));
                        ui.label(format!("→ {url}"));
                        ui.separator();
                    }
                }
            }
        });
    ui.horizontal(|ui| {
        let confirm = ui
            .add_enabled(
                count > 0,
                egui::Button::new(format!("确认更新 {count} 处引用")),
            )
            .clicked();
        (confirm, ui.button("取消").clicked())
    })
    .inner
}
