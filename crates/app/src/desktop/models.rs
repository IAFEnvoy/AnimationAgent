use crate::ai::{Model, Provider, catalog};
use egui::{Color32, Ui};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread::JoinHandle,
};
struct Task {
    done: Arc<AtomicU64>,
    total: u64,
    handle: JoinHandle<anyhow::Result<()>>,
}
#[derive(Default)]
pub(crate) struct Center {
    pub open: bool,
    pub provider: Provider,
    pub speaker: u32,
    task: Option<Task>,
    message: String,
    filter: String,
    entries: Option<Vec<Model>>,
}
impl Center {
    pub fn new() -> Self {
        Self {
            open: std::env::var("ANIMATION_AGENT_SMOKE").as_deref() == Ok("models"),
            ..Default::default()
        }
    }
    pub fn controls(&mut self, ui: &mut Ui, endpoint: &mut String, voice: &mut u32) {
        if ui.button("AI 模型中心…").clicked() {
            self.open = true;
        }
        if let Provider::LocalCpu(repo) = &self.provider {
            ui.label(format!("本地 CPU · {repo}"));
            ui.add(
                egui::DragValue::new(&mut self.speaker)
                    .range(0..=173)
                    .prefix("本地统一音色 ID "),
            );
        } else {
            ui.label("HTTP TTS 地址");
            ui.text_edit_singleline(endpoint);
            ui.add(egui::DragValue::new(voice).prefix("默认音色 ID "));
        }
    }
    pub fn show(&mut self, ui: &Ui) -> bool {
        if !self.open {
            return false;
        }
        if self.entries.is_none() {
            match catalog() {
                Ok(list) => self.entries = Some(list),
                Err(e) => self.message = e.to_string(),
            }
        }
        if self.task.as_ref().is_some_and(|t| t.handle.is_finished()) {
            self.message = match self.task.take().unwrap().handle.join() {
                Ok(Ok(())) => "SHA256 校验通过，可选择本地配音".into(),
                Ok(Err(e)) => format!("{e:#}"),
                Err(_) => "安装线程异常".into(),
            };
        }
        let modal = egui::Modal::new(egui::Id::unique("ai-center")).show(ui.ctx(), |ui| {
            ui.set_width(650f32.min(ui.ctx().content_rect().width() - 70.));
            ui.horizontal(|ui| {
                ui.heading("AI 模型中心");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("关闭").clicked() {
                        ui.close();
                    }
                });
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("本次会话配音：");
                if ui
                    .selectable_label(matches!(self.provider, Provider::Http), "HTTP 服务")
                    .clicked()
                {
                    self.provider = Provider::Http;
                }
                if matches!(self.provider, Provider::LocalCpu(_)) {
                    ui.strong("本地 CPU");
                    ui.add(
                        egui::DragValue::new(&mut self.speaker)
                            .range(0..=173)
                            .prefix("音色 "),
                    );
                }
                ui.weak("第三方付费 API · 预留");
            });
            ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .hint_text("搜索名称、功能或 Hugging Face ID")
                    .desired_width(f32::INFINITY),
            );
            if let Some(t) = &self.task {
                ui.add(
                    egui::ProgressBar::new(t.done.load(Ordering::Relaxed) as f32 / t.total as f32)
                        .show_percentage(),
                );
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(150));
            }
            if !self.message.is_empty() {
                ui.label(&self.message);
            }
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height((ui.ctx().content_rect().height() - 290.).clamp(140., 420.))
                .show(ui, |ui| {
                    for m in self.entries.iter().flatten() {
                        if !format!("{} {} {}", m.name, m.category, m.repo)
                            .to_lowercase()
                            .contains(&self.filter.to_lowercase())
                        {
                            continue;
                        }
                        ui.push_id(&m.repo, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.strong(&m.name);
                                ui.weak(&m.category);
                                let (r, _) = ui.allocate_exact_size(
                                    egui::vec2(77., 16.),
                                    egui::Sense::hover(),
                                );
                                for i in 0..5 {
                                    let center =
                                        r.left_center() + egui::vec2(8. + 15. * i as f32, 0.);
                                    let color = if i < m.stars {
                                        Color32::from_rgb(247, 191, 83)
                                    } else {
                                        Color32::DARK_GRAY
                                    };
                                    let points: Vec<_> = (0..5)
                                        .map(|j| {
                                            center
                                                + egui::Vec2::angled(
                                                    j as f32 * std::f32::consts::TAU / 5.
                                                        - std::f32::consts::FRAC_PI_2,
                                                ) * 7.
                                        })
                                        .collect();
                                    for j in 0..5 {
                                        ui.painter().add(egui::Shape::convex_polygon(
                                            vec![center, points[j], points[(j + 2) % 5]],
                                            color,
                                            egui::Stroke::NONE,
                                        ));
                                    }
                                }
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.hyperlink_to(&m.repo, m.url());
                                ui.weak(&m.license);
                                if m.adapter != "vits-zh" {
                                    ui.weak("候选 · 未适配");
                                }
                            });
                            if m.adapter == "vits-zh"
                                && let Ok(dir) = m.dir()
                            {
                                let total = m.files.iter().map(|a| a.size).sum::<u64>();
                                let ready = m.files.iter().all(|a| {
                                    dir.join(&a.name)
                                        .metadata()
                                        .is_ok_and(|f| f.len() == a.size)
                                });
                                ui.add_enabled_ui(self.task.is_none(), |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        let download = ui
                                            .button(format!(
                                                "下载 / 修复 · {:.1} MB",
                                                total as f32 / 1e6
                                            ))
                                            .clicked();
                                        let folder = if ui.button("从文件夹导入…").clicked()
                                        {
                                            rfd::FileDialog::new().pick_folder()
                                        } else {
                                            None
                                        };
                                        let verify = ui.button("校验目录").clicked();
                                        if ui
                                            .add_enabled(ready, egui::Button::new("使用本地配音"))
                                            .clicked()
                                        {
                                            self.provider = Provider::LocalCpu(m.repo.clone());
                                            self.message =
                                                "本次会话使用本地统一音色，合成前会再次校验".into();
                                        }
                                        if verify || download || folder.is_some() {
                                            let done = Arc::new(AtomicU64::new(0));
                                            let count = done.clone();
                                            let m = m.clone();
                                            let dir = dir.clone();
                                            self.message = String::new();
                                            self.task = Some(Task {
                                                done,
                                                total,
                                                handle: std::thread::spawn(move || {
                                                    if verify {
                                                        return m.verify(&dir);
                                                    }
                                                    tokio::runtime::Builder::new_current_thread()
                                                        .enable_all()
                                                        .build()?
                                                        .block_on(m.install(
                                                            &dir,
                                                            folder.as_deref(),
                                                            count,
                                                        ))
                                                }),
                                            });
                                            ui.ctx().request_repaint();
                                        }
                                    });
                                });
                                ui.collapsing("手动放入文件 · 查看路径和哈希", |ui| {
                                    ui.label(dir.display().to_string());
                                    for f in &m.files {
                                        ui.label(&f.name);
                                        ui.small(&f.sha256);
                                    }
                                });
                            }
                            ui.add_space(5.);
                            ui.separator();
                        });
                    }
                });
            ui.weak("星级表示动画制作推荐度。仅下载已适配模型，请先核对授权。未启用自动云端回退。");
        });
        self.open = !modal.should_close();
        true
    }
}
