use super::{Model, Ui};
use crate::ai::runtime::{Policy, Settings, rpc};
use anyhow::Result;
use std::sync::atomic::AtomicBool;
#[derive(Default)]
pub(super) struct Page {
    pub open: bool,
    hash: String,
    status: String,
    job: Option<std::thread::JoinHandle<Result<String>>>,
}
fn choices(ui: &mut Ui, p: &mut Policy) -> bool {
    let prev = *p;
    ui.selectable_value(p, Policy::Cpu, "CPU");
    ui.selectable_value(p, Policy::Auto, "自动");
    ui.selectable_value(p, Policy::DirectML, "严格 DirectML");
    prev != *p
}
impl Page {
    pub fn busy(&self) -> bool {
        self.job.as_ref().is_some_and(|j| !j.is_finished())
    }
    pub fn show(&mut self, ui: &mut Ui, models: &[Model], busy: bool) {
        if self.job.as_ref().is_some_and(|j| j.is_finished()) {
            self.status = match self.job.take().unwrap().join() {
                Ok(Ok(msg)) => msg,
                Ok(Err(e)) => format!("{e:#}"),
                Err(_) => "测试线程中断".into(),
            };
        }
        if self.job.is_some() {
            ui.spinner();
            ui.label("正在验证运行时…");
            return;
        }
        if let Err(e) = self.controls(ui, models, busy) {
            self.status = format!("{e:#}");
        }
        ui.label(&self.status);
    }
    fn controls(&mut self, ui: &mut Ui, models: &[Model], busy: bool) -> Result<()> {
        let mut s = Settings::load()?;
        ui.label(format!(
            "Standard · CPU:0    DirectML:0 · {}",
            if s.active.is_empty() {
                "未选择"
            } else {
                &s.active
            }
        ));
        if busy {
            ui.label("运行中，暂不可更改");
            return Ok(());
        }
        if ui.button("测试 Standard").clicked() {
            self.job = Some(std::thread::spawn(|| {
                let exe = std::env::current_exe()?
                    .with_file_name(format!("infer{}", std::env::consts::EXE_SUFFIX));
                Ok(rpc(
                    &exe,
                    serde_json::json!({"op":"devices"}),
                    &AtomicBool::new(false),
                )?
                .to_string())
            }));
            return Ok(());
        }
        ui.label(s.root.display().to_string());
        if ui
            .add_enabled(
                s.installed.is_empty(),
                egui::Button::new("选择目录（需先卸载选装包）"),
            )
            .clicked()
            && let Some(root) = rfd::FileDialog::new().pick_folder()
        {
            s.root = root;
            s.save()?;
        }
        ui.label("只导入可信发布者的 DirectML ZIP。请从独立可信渠道取得 SHA-256，不要使用包内摘要。导入会执行探测。");
        ui.text_edit_singleline(&mut self.hash);
        if ui
            .add_enabled(
                self.hash.trim().len() == 64,
                egui::Button::new("信任并导入 / 修复同版本…"),
            )
            .clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("ZIP", &["zip"])
                .pick_file()
        {
            let hash = std::mem::take(&mut self.hash);
            self.job = Some(std::thread::spawn(move || {
                s.install(&path, &hash)?;
                Ok(format!("已探测并切换至 {}", s.active))
            }));
            return Ok(());
        }
        for v in s.installed.keys().cloned().collect::<Vec<_>>() {
            let action = ui
                .horizontal(|ui| {
                    ui.label(&v);
                    if ui.button("测试").clicked() {
                        1
                    } else if ui.button("切换 / 回滚").clicked() {
                        2
                    } else if ui.button("卸载").clicked() {
                        3
                    } else {
                        0
                    }
                })
                .inner;
            if action != 0 {
                self.job = Some(std::thread::spawn(move || {
                    if action == 3 {
                        s.remove(&v)?;
                        return Ok(format!("已卸载 {v}"));
                    }
                    s.probe(&v)?;
                    if action == 2 {
                        s.active = v.clone();
                        s.save()?;
                    }
                    Ok(format!("{v} · DirectML:0 注册成功，具体模型需另验证"))
                }));
                return Ok(());
            }
        }
        let mut changed = ui
            .horizontal(|ui| {
                ui.label("默认");
                choices(ui, &mut s.policy)
            })
            .inner;
        changed |= ui
            .checkbox(
                &mut s.fallback,
                "自动模式允许 CPU 回退（逐次核对蒙版，较慢）",
            )
            .changed();
        for m in models {
            if !m.supports_dml() {
                ui.label(format!("{} · 仅 CPU", m.repo));
                continue;
            }
            ui.label(format!("{} · ONNX FP32 · CPU / DirectML 待验证", m.repo));
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(!s.overrides.contains_key(&m.repo), "跟随默认")
                    .clicked()
                {
                    s.overrides.remove(&m.repo);
                    changed = true;
                }
                let mut policy = s.choice(m);
                if choices(ui, &mut policy) {
                    s.overrides.insert(m.repo.clone(), policy);
                    changed = true;
                }
            });
        }
        if changed {
            s.save()?;
        }
        Ok(())
    }
}
