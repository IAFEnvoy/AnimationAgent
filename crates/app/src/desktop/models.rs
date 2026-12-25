mod cutout;
mod queue;
pub(super) mod recording;
mod runtimes;
use crate::ai::{Model, Provider, catalog};
use crate::api::{PLATFORMS, Profile, Settings};
use egui::{Color32, Ui};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread::JoinHandle,
};
struct Task {
    label: &'static str,
    pause: Option<Arc<std::sync::atomic::AtomicBool>>,
    done: Arc<AtomicU64>,
    total: u64,
    handle: JoinHandle<anyhow::Result<()>>,
}
#[derive(Default)]
pub(crate) struct Center {
    pub open: bool,
    queue: queue::Queue,
    http_enabled: bool,
    cutout: String,
    enhancements: std::collections::BTreeMap<String, String>,
    reference: String,
    audio_open: bool,
    audio_message: String,
    pub provider: Provider,
    pub speaker: u32,
    profiles: Vec<Profile>,
    recognition: String,
    draft: Option<Profile>,
    editing: String,
    runtimes: runtimes::Page,
    stage: Arc<std::sync::Mutex<String>>,
    cancel: Arc<std::sync::atomic::AtomicBool>,
    url: String,
    wav: Option<std::path::PathBuf>,
    transcript: String,
    transcribing: Option<JoinHandle<anyhow::Result<recording::Source>>>,
    recording: recording::Editor,
    output_task: Option<JoinHandle<anyhow::Result<Vec<std::path::PathBuf>>>>,
    matte: Option<JoinHandle<anyhow::Result<String>>>,
    load_error: bool,
    task: Option<Task>,
    message: String,
    filter: String,
    entries: Option<Vec<Model>>,
    installed_repos: std::collections::HashSet<String>,
}
impl Center {
    pub fn new() -> Self {
        let mut state = Self {
            open: matches!(
                std::env::var("ANIMATION_AGENT_SMOKE").as_deref(),
                Ok("models" | "api-editor")
            ),
            ..Default::default()
        };
        state.entries = catalog().ok();
        state.refresh_installed();
        match Settings::load() {
            Ok(cfg) => {
                state.provider = cfg.provider;
                state.cutout = cfg.cutout;
                state.enhancements = cfg.enhancements;
                state.http_enabled = cfg.http_enabled;
                state.speaker = cfg.speaker;
                state.profiles = cfg.profiles;
                state.recognition = cfg.recognition;
            }
            Err(e) => {
                state.load_error = true;
                state.message = format!("配置读取失败，已禁止覆盖：{e}");
            }
        }
        if std::env::var("ANIMATION_AGENT_SMOKE").as_deref() == Ok("api-editor") {
            state.draft = Some(PLATFORMS[0].instance());
        }
        state.restore_queue();
        state
    }
    pub fn controls(&mut self, ui: &mut Ui, endpoint: &mut String, voice: &mut u32) {
        if !self.bound() {
            ui.weak("未绑定默认配音服务");
            return;
        }
        if let Provider::LocalCpu(repo) = &self.provider {
            ui.label(format!("本地 CPU · {repo}"));
            if repo.ends_with("/vits-melo-tts-zh_en") {
                return;
            }
            ui.add(
                egui::DragValue::new(&mut self.speaker)
                    .range(0..=173)
                    .prefix("本地默认音色 ID "),
            );
        } else if let Provider::ThirdPartyApi { service } = &self.provider {
            ui.label(format!("配音 API · {service}"));
        } else {
            ui.label("HTTP TTS 地址");
            ui.text_edit_singleline(endpoint);
            ui.add(egui::DragValue::new(voice).prefix("默认音色 ID "));
        }
    }
    pub(super) fn poll_tasks(&mut self, ui: &Ui, tray: &super::tray::Tray) {
        if self.task.is_some() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(250));
        }
        if self.task.as_ref().is_some_and(|t| t.handle.is_finished()) {
            let task = self.task.take().unwrap();
            let label = task.label;
            let result = task.handle.join();
            self.refresh_installed();
            let ok = matches!(result, Ok(Ok(())));
            tray.send(
                &format!(
                    "{label}{}",
                    if ok {
                        "完成"
                    } else {
                        "失败，请查看模型与服务"
                    }
                ),
                !ok,
            );
            self.message = match result {
                Ok(Ok(())) => format!("{label}完成，SHA256 校验通过"),
                Ok(Err(e)) => format!("{e:#}"),
                Err(_) => "模型任务线程异常".into(),
            };
        }
        if self.output_task.as_ref().is_some_and(|t| t.is_finished()) {
            match self.output_task.take().unwrap().join() {
                Ok(Ok(files)) => {
                    self.queue.files(files);
                    tray.send("本地素材处理完成。", false);
                }
                result => {
                    self.queue.finish(
                        false,
                        match result {
                            Ok(Err(e)) => format!("{e:#}"),
                            _ => "处理线程中断".into(),
                        },
                    );
                    tray.send("本地素材处理失败。", true);
                }
            }
        }
        if let Some(task) = &self.matte {
            if task.is_finished() {
                let result = self.matte.take().unwrap().join();
                let ok = matches!(result, Ok(Ok(_)));
                tray.send(
                    if ok {
                        "本地素材处理完成。"
                    } else {
                        "本地素材处理失败。"
                    },
                    !ok,
                );
                let msg = match result {
                    Ok(Ok(msg)) => msg,
                    Ok(Err(e)) => format!("素材处理失败：{e:#}"),
                    Err(_) => "素材处理线程中断".into(),
                };
                self.queue.finish(ok, msg);
            } else {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(150));
            }
        }
    }
    pub(super) fn profile_count(&self) -> usize {
        self.profiles.len()
    }
    pub(super) fn requested_page(&self) -> super::settings::Page {
        use super::settings::Page;
        if self.draft.is_some() {
            Page::Api
        } else {
            Page::Models
        }
    }
    pub(super) fn settings_page(&mut self, ui: &mut Ui, height: f32, page: super::settings::Page) {
        use super::settings::Page;
        if self.entries.is_none() {
            match catalog() {
                Ok(list) => self.entries = Some(list),
                Err(e) => self.message = e.to_string(),
            }
        }
        let w = ui.available_width();
        let h = (height - 48.).max(180.);
        ui.horizontal_top(|ui| {
            let left = (w * 0.32).min(268.);
            ui.vertical(|ui| {
                ui.set_width(left);
                egui::ScrollArea::vertical()
                    .id_salt("defaults")
                    .max_height(h)
                    .show(ui, |ui| self.defaults(ui));
            });
            ui.add_sized([1., h], egui::Separator::default().vertical());
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                if page == Page::Runtime {
                    egui::ScrollArea::vertical()
                        .max_height(h - 38.)
                        .show(ui, |ui| {
                            self.runtimes.show(
                                ui,
                                self.entries.as_deref().unwrap_or_default(),
                                self.matte.is_some(),
                            )
                        });
                    return;
                }
                if page == Page::Api {
                    egui::ScrollArea::vertical()
                        .id_salt("apis")
                        .max_height(h - 38.)
                        .show(ui, |ui| self.services(ui));
                    return;
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.filter)
                        .hint_text("搜索名称、功能或 Hugging Face ID")
                        .desired_width(f32::INFINITY),
                );
                if ui
                    .add_enabled(
                        self.task.is_none() && self.queue.idle(),
                        egui::Button::new("本地模型批量自检"),
                    )
                    .on_hover_text("校验已有模型目录的文件和 SHA256，不下载、不执行推理")
                    .clicked()
                {
                    let models: Vec<_> = self
                        .entries
                        .iter()
                        .flatten()
                        .filter(|m| m.adapted() && m.dir().is_ok_and(|dir| dir.exists()))
                        .cloned()
                        .collect();
                    if models.is_empty() {
                        self.message = "未找到已适配的本地模型目录".into();
                    } else {
                        let done = Arc::new(AtomicU64::new(0));
                        let count = done.clone();
                        self.message.clear();
                        self.task = Some(Task {
                            label: "本地模型自检",
                            pause: None,
                            done,
                            total: models.len() as u64,
                            handle: std::thread::spawn(move || {
                                let mut errors = Vec::new();
                                for m in models {
                                    if let Err(e) = m.dir().and_then(|dir| m.verify(&dir)) {
                                        errors.push(format!("{}：{e:#}", m.name));
                                    }
                                    count.fetch_add(1, Ordering::Relaxed);
                                }
                                anyhow::ensure!(
                                    errors.is_empty(),
                                    "自检失败：{}",
                                    errors.join("；")
                                );
                                Ok(())
                            }),
                        });
                    }
                }
                if let Some(t) = &self.task {
                    if let Some(flag) = &t.pause
                        && ui.button("暂停下载").clicked()
                    {
                        flag.store(true, Ordering::Relaxed);
                    }
                    ui.add(
                        egui::ProgressBar::new(
                            t.done.load(Ordering::Relaxed) as f32 / t.total as f32,
                        )
                        .show_percentage(),
                    );
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(150));
                }

                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(h - 70.)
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
                                    if !m.adapted() {
                                        ui.weak("候选 · 未适配");
                                    }
                                });
                                if m.adapted()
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
                                            if let Some(message) =
                                                model_storage(ui, m, &dir, self.queue.idle())
                                            {
                                                self.message = message;
                                                if !Self::installed(m) {
                                                    self.installed_repos.remove(&m.repo);
                                                }
                                            }
                                            if m.is_tts()
                                                && ui
                                                    .add_enabled(
                                                        ready,
                                                        egui::Button::new("选为配音"),
                                                    )
                                                    .clicked()
                                            {
                                                self.provider = Provider::LocalCpu(m.repo.clone());
                                                self.message =
                                                    "已选择本地音色，点击左侧保存默认设置".into();
                                            }
                                            if verify || download || folder.is_some() {
                                                let done = Arc::new(AtomicU64::new(0));
                                                let count = done.clone();
                                                let m = m.clone();
                                                let dir = dir.clone();
                                                self.message = String::new();
                                                let pause = Arc::new(
                                                    std::sync::atomic::AtomicBool::new(false),
                                                );
                                                self.task = Some(Task {
                                                    label: if verify {
                                                        "模型校验"
                                                    } else {
                                                        "模型安装"
                                                    },
                                                    pause: download.then(|| pause.clone()),
                                                    done,
                                                    total,
                                                    handle: std::thread::spawn(move || {
                                                        if verify {
                                                            return m.verify(&dir);
                                                        }
                                                        tokio::runtime::Builder::new_current_thread(
                                                        )
                                                        .enable_all()
                                                        .build()?
                                                        .block_on(m.install_controlled(
                                                            &dir,
                                                            folder.as_deref(),
                                                            count,
                                                            &pause,
                                                        ))
                                                    }),
                                                });
                                                ui.ctx().request_repaint();
                                            }
                                        });
                                    });
                                    ui.collapsing(
                                        "手动放入文件 · 查看路径和哈希",
                                        |ui| {
                                            ui.label(dir.display().to_string());
                                            for f in &m.files {
                                                ui.label(&f.name);
                                                ui.small(&f.sha256);
                                            }
                                        },
                                    );
                                }
                                ui.add_space(5.);
                                ui.separator();
                            });
                        }
                    });
            });
        });
        ui.separator();
        if self.message.is_empty() {
            ui.weak("星级表示动画制作推荐度 · 云端任务需确认 · 本地失败不自动转云");
        } else {
            ui.label(&self.message);
        }
    }
}
impl Center {
    fn save(&mut self) -> bool {
        if self.load_error {
            return false;
        }
        self.refresh_installed();
        let cfg = Settings {
            provider: self.provider.clone(),
            http_enabled: self.http_enabled,
            cutout: self.cutout.clone(),
            enhancements: self.enhancements.clone(),
            speaker: self.speaker,
            recognition: self.recognition.clone(),
            profiles: self.profiles.clone(),
        };
        match cfg.save() {
            Ok(()) => {
                self.message = "已保存到当前 Windows 用户的加密配置".into();
                true
            }
            Err(e) => {
                self.message = e.to_string();
                false
            }
        }
    }
    pub fn resolve_voice(&self, cfg: &serde_json::Value) -> anyhow::Result<Provider> {
        anyhow::ensure!(!self.load_error, "AI 服务配置读取失败，请先修复设置");
        let id = cfg["aaService"].as_str().unwrap_or("");
        let provider = match id {
            "" if !self.bound() => anyhow::bail!("请先在模型与服务中绑定配音服务"),
            "" => self.provider.clone(),
            "http" => Provider::Http,
            _ if id.starts_with("local:") => Provider::LocalCpu(id[6..].into()),
            _ if id.starts_with("api:") => Provider::ThirdPartyApi {
                service: id[4..].into(),
            },
            _ => anyhow::bail!("未知配音服务，请重新选择"),
        };
        if let Provider::ThirdPartyApi { service } = provider {
            let mut p = self
                .profiles
                .iter()
                .find(|p| p.name == service && p.synthesis())
                .ok_or_else(|| anyhow::anyhow!("找不到配音服务「{service}」，请重新绑定"))?
                .clone();
            if !id.is_empty()
                && let Some(voice) = cfg["aaVoice"].as_str().filter(|x| !x.is_empty())
            {
                if let Some(t) = p.platform() {
                    anyhow::ensure!(
                        t.voices.is_empty() || t.voices.iter().any(|x| x == voice),
                        "音色 {voice} 不再可用"
                    );
                }
                p.voice = voice.into();
            }
            p.validate()?;
            return Ok(Provider::Approved(Box::new(p)));
        }
        Ok(provider)
    }
    pub fn confirm_groups(&self, groups: &[crate::media::SpeechGroup], endpoint: &str) -> bool {
        groups.iter().all(|g| match &g.provider {
            Provider::Approved(p) => confirm_api(
                p,
                &format!("{} 段台词及配音参数，音色：{}", g.lines.len(), p.voice),
            ),
            Provider::Http if !self.http_enabled || !matches!(self.provider, Provider::Http) => {
                crate::dialog::confirm(
                    "确认人物 HTTP 配音",
                    format!(
                        "人物设置将覆盖全局服务，发送 {} 段台词至 {}。继续吗？",
                        g.lines.len(),
                        endpoint
                    ),
                )
            }
            _ => true,
        })
    }
    pub fn voice_binding(&mut self, ui: &mut Ui, cfg: &mut serde_json::Value) -> bool {
        use serde_json::json;
        let old = cfg["aaService"].as_str().unwrap_or("");
        let mut id = old.to_string();
        let mut choices = vec![
            (String::new(), "跟随全局默认".to_string()),
            ("http".into(), "原有 HTTP 配音".into()),
        ];
        if self.entries.is_none() {
            self.entries = catalog().ok();
        }
        for m in self.entries.iter().flatten().filter(|m| m.is_tts()) {
            if let Ok(dir) = m.dir()
                && m.files.iter().all(|f| {
                    dir.join(&f.name)
                        .metadata()
                        .is_ok_and(|x| x.len() == f.size)
                })
            {
                choices.push((format!("local:{}", m.repo), format!("本地 · {}", m.name)));
            }
        }
        for p in self.profiles.iter().filter(|p| p.synthesis()) {
            choices.push((format!("api:{}", p.name), format!("API · {}", p.name)));
        }
        let label = choices
            .iter()
            .find(|(k, _)| k == old)
            .map_or_else(|| format!("服务缺失 · {old}"), |(_, v)| v.clone());
        ui.label("配音服务");
        egui::ComboBox::from_id_salt("actor-service")
            .width(ui.available_width())
            .truncate()
            .selected_text(label)
            .show_ui(ui, |ui| {
                for (key, label) in choices {
                    ui.selectable_value(&mut id, key, label);
                }
            });
        if id != old {
            cfg["aaService"] = json!(id);
            for k in ["aaVoice", "aaSpeaker"] {
                cfg.as_object_mut().unwrap().remove(k);
            }
        }
        if (!id.is_empty() || self.bound())
            && let Err(e) = self.resolve_voice(cfg)
        {
            ui.colored_label(Color32::LIGHT_RED, e.to_string());
        }
        if let Some(name) = id.strip_prefix("api:")
            && let Some(p) = self
                .profiles
                .iter()
                .find(|p| p.name == name && p.synthesis())
        {
            if !p.model.is_empty() {
                ui.weak(format!("模型：{}", p.model));
            }
            if p.adapter.contains("${input.voice}") {
                let mut voice = cfg["aaVoice"].as_str().unwrap_or("").to_owned();
                let old = voice.clone();
                let hint = format!("服务默认 · {}", p.voice);
                if let Some(t) = p.platform().filter(|t| !t.voices.is_empty()) {
                    egui::ComboBox::from_id_salt("actor-voice")
                        .width(ui.available_width())
                        .truncate()
                        .selected_text(if voice.is_empty() {
                            hint.clone()
                        } else {
                            voice.clone()
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut voice, String::new(), hint);
                            for item in &t.voices {
                                ui.selectable_value(&mut voice, item.clone(), item);
                            }
                        });
                } else {
                    ui.add(egui::TextEdit::singleline(&mut voice).hint_text(hint));
                }
                if voice != old {
                    cfg["aaVoice"] = json!(voice);
                }
            }
        }
        if id.starts_with("local:") && !id.ends_with("/vits-melo-tts-zh_en") {
            let mut speaker = cfg["aaSpeaker"].as_u64().unwrap_or(self.speaker as u64);
            if ui
                .add(
                    egui::DragValue::new(&mut speaker)
                        .range(0..=173)
                        .prefix("本地音色 ID "),
                )
                .changed()
            {
                cfg["aaSpeaker"] = json!(speaker);
            }
        }
        id == "http" || (id.is_empty() && matches!(self.provider, Provider::Http))
    }
    fn defaults(&mut self, ui: &mut Ui) {
        ui.strong("功能绑定");
        ui.add_space(12.);
        ui.label("语音合成");
        let label = match &self.provider {
            Provider::Http if !self.http_enabled => "未启用".into(),
            Provider::Http => "HTTP 配音".into(),
            Provider::LocalCpu(repo) => self
                .entries
                .iter()
                .flatten()
                .find(|m| &m.repo == repo)
                .map_or("模型不可用".into(), |m| m.name.clone()),
            Provider::Approved(p) => p.name.clone(),
            Provider::ThirdPartyApi { service } => format!("API · {service}"),
        };
        egui::ComboBox::from_id_salt("tts-default")
            .width(ui.available_width())
            .truncate()
            .selected_text(label)
            .show_ui(ui, |ui| {
                for (enabled, name) in [(false, "未启用"), (true, "HTTP 配音")] {
                    if ui
                        .selectable_label(
                            matches!(self.provider, Provider::Http) && self.http_enabled == enabled,
                            name,
                        )
                        .clicked()
                    {
                        self.provider = Provider::Http;
                        self.http_enabled = enabled;
                    }
                }
                for m in self.entries.iter().flatten().filter(|m| m.is_tts()) {
                    if let Ok(dir) = m.dir()
                        && m.files.iter().all(|f| {
                            dir.join(&f.name)
                                .metadata()
                                .is_ok_and(|x| x.len() == f.size)
                        })
                    {
                        ui.selectable_value(
                            &mut self.provider,
                            Provider::LocalCpu(m.repo.clone()),
                            &m.name,
                        );
                    }
                }
                for p in self.profiles.iter().filter(|p| p.synthesis()) {
                    ui.selectable_value(
                        &mut self.provider,
                        Provider::ThirdPartyApi {
                            service: p.name.clone(),
                        },
                        format!("API · {}", p.name),
                    );
                }
            });
        if matches!(&self.provider, Provider::LocalCpu(repo) if !repo.ends_with("/vits-melo-tts-zh_en"))
        {
            ui.add(
                egui::DragValue::new(&mut self.speaker)
                    .range(0..=173)
                    .prefix("默认音色 ID  "),
            );
        }
        ui.add_space(12.);
        ui.label("语音转文字 / 中文强制对齐");
        egui::ComboBox::from_id_salt("stt-default")
            .width(ui.available_width())
            .truncate()
            .selected_text(if self.recognition.is_empty() {
                "未启用"
            } else if self.recognition.starts_with("local:") {
                "本地 · Wav2Vec2 中文"
            } else {
                &self.recognition
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.recognition, String::new(), "未启用");
                for m in self
                    .entries
                    .iter()
                    .flatten()
                    .filter(|m| m.adapter == "wav2vec" && Self::installed(m))
                {
                    ui.selectable_value(
                        &mut self.recognition,
                        format!("local:{}", m.repo),
                        &m.name,
                    );
                }
                for p in self.profiles.iter().filter(|p| p.recognition()) {
                    ui.selectable_value(&mut self.recognition, p.name.clone(), &p.name);
                }
            });
        ui.add_space(10.);
        ui.label("智能抠图");
        let choices = self
            .entries
            .iter()
            .flatten()
            .filter(|m| m.adapter == "modnet" && Self::installed(m))
            .collect::<Vec<_>>();
        let label = choices.iter().find(|m| m.repo == self.cutout).map_or(
            if self.cutout.is_empty() {
                "未启用"
            } else {
                "模型不可用"
            },
            |m| m.name.as_str(),
        );
        egui::ComboBox::from_id_salt("cutout-default")
            .width(ui.available_width())
            .truncate()
            .selected_text(label)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.cutout, String::new(), "未启用");
                for m in choices {
                    ui.selectable_value(&mut self.cutout, m.repo.clone(), &m.name);
                }
            });
        ui.add_space(10.);
        for (key, label) in [
            ("pose", "动作姿态识别"),
            ("rife", "AI 视频补帧"),
            ("gtcrn", "音频降噪"),
            ("kim", "人声分离"),
            ("anime4x", "图片超分辨率"),
        ] {
            ui.add_space(8.);
            ui.label(label);
            let binding = self.enhancements.entry(key.into()).or_default();
            let choices = self
                .entries
                .iter()
                .flatten()
                .filter(|m| m.adapter == key && Self::installed(m));
            let name = choices.clone().find(|m| m.repo == *binding).map_or(
                if binding.is_empty() {
                    "未启用"
                } else {
                    "模型缺失"
                },
                |m| m.name.as_str(),
            );
            egui::ComboBox::from_id_salt(key)
                .width(ui.available_width())
                .truncate()
                .selected_text(name)
                .show_ui(ui, |ui| {
                    ui.selectable_value(binding, String::new(), "未启用");
                    for m in choices {
                        ui.selectable_value(binding, m.repo.clone(), &m.name);
                    }
                });
        }
        ui.add_space(10.);
        if ui.button("保存默认设置").clicked() {
            self.save();
        }
        ui.add_space(8.);
        ui.weak("绑定后在剧本、配音或素材面板添加任务，从底栏 AI 队列统一开始处理。");
        ui.separator();
        ui.strong("AI 视频生成");
        let count = self.profiles.iter().filter(|p| p.video()).count();
        if count > 0 {
            ui.label(format!(
                "已配置 {count} 个服务 · 在底栏 AI 队列 → 生成视频素材中选择"
            ));
        } else {
            ui.weak("在 API 服务中配置「自定义 · 异步视频生成」，然后从 AI 队列提交。");
        }
    }
    fn audio(&mut self, ui: &mut Ui, doc: &mut super::Document) {
        if self.recognition.starts_with("local:") {
            self.local_audio(ui);
        } else if let Some(p) = self
            .profiles
            .iter()
            .find(|p| p.name == self.recognition)
            .cloned()
        {
            ui.separator();
            let (remote, local) = p.audio_inputs();
            if local
                && ui.button("选择 WAV 文件（≤ 7 MB）").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("WAV", &["wav"])
                    .pick_file()
            {
                self.wav = Some(path);
            }
            if local && !remote {
                ui.weak("请使用 16 位 PCM WAV，最长 120 秒，立体声只识别左声道。");
            }
            let file = self.wav.clone().filter(|_| local);
            if let Some(path) = &file {
                ui.label(path.file_name().unwrap_or_default().to_string_lossy());
                if ui.button("移除文件").clicked() {
                    self.wav = None;
                    return;
                }
            } else if remote {
                ui.label("音频链接转写");
                ui.add(
                    egui::TextEdit::singleline(&mut self.url)
                        .hint_text("https://…")
                        .desired_width(f32::INFINITY),
                );
            }
            if ui
                .add_enabled(
                    file.is_some() || remote && !self.url.trim().is_empty(),
                    egui::Button::new("转写加入队列"),
                )
                .clicked()
            {
                self.enqueue_asr(p, file);
                self.audio_open = false;
            }
        }
        if self.recording.source.is_some() {
            ui.add(egui::TextEdit::multiline(&mut self.transcript).desired_width(f32::INFINITY));
            if ui.button("复制文本").clicked() {
                ui.ctx().copy_text(self.transcript.clone());
            }
        }
        ui.separator();
        ui.strong("录音生成台词 · 逐字对齐");
        self.recording.ui(
            ui,
            doc,
            &mut self.transcript,
            &mut self.audio_message,
            self.transcribing.is_none(),
        );
        ui.label(&self.audio_message);
    }
    fn services(&mut self, ui: &mut Ui) {
        if let Some(p) = &mut self.draft {
            ui.strong("配置 API 服务");
            let current = p.platform();
            egui::ComboBox::from_id_salt("platform")
                .width(260.)
                .selected_text(current.map_or("自定义适配器", |x| &x.name))
                .show_ui(ui, |ui| {
                    for x in PLATFORMS.iter() {
                        if ui
                            .selectable_label(current.is_some_and(|a| a.name == x.name), &x.name)
                            .clicked()
                        {
                            let mut next = x.instance();
                            if !self.editing.is_empty() {
                                next.name = self.editing.clone();
                            }
                            *p = next;
                        }
                    }
                });
            let platform = p.platform();
            let custom = platform.is_none_or(|x| x.base.is_empty());
            ui.add_space(6.);
            for (label, value, options, visible) in [
                ("服务名称", &mut p.name, None, true),
                ("API 基址", &mut p.base, None, custom),
                ("API Key", &mut p.key, None, true),
                (
                    "模型 ID",
                    &mut p.model,
                    platform.map(|x| &x.models),
                    p.adapter.contains("${input.model}"),
                ),
                (
                    "音色",
                    &mut p.voice,
                    platform.map(|x| &x.voices),
                    p.adapter.contains("${input.voice}"),
                ),
            ] {
                if !visible {
                    continue;
                }
                ui.horizontal(|ui| {
                    ui.add_sized([78., 24.], egui::Label::new(label));
                    if let Some(items) = options.filter(|x| !x.is_empty()) {
                        egui::ComboBox::from_id_salt(label)
                            .width(220.)
                            .selected_text(value.as_str())
                            .show_ui(ui, |ui| {
                                for x in items {
                                    ui.selectable_value(value, x.clone(), x);
                                }
                            });
                    } else {
                        ui.add_enabled(
                            self.editing.is_empty() || label != "服务名称",
                            egui::TextEdit::singleline(value)
                                .password(label == "API Key")
                                .desired_width(f32::INFINITY),
                        );
                    }
                });
            }
            if !custom {
                ui.weak(format!("服务地址：{}", p.base));
            }
            ui.collapsing("高级设置 · 编辑或导入 JSON", |ui| {
                if !custom {
                    ui.label("API 基址");
                    if ui.text_edit_singleline(&mut p.base).changed() {
                        p.key.clear();
                    }
                }
                if ui.button("导入工作流 JSON").clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("JSON", &["json"])
                        .pick_file()
                {
                    match std::fs::read_to_string(path) {
                        Ok(v) => {
                            p.key.clear();
                            p.adapter = v;
                        }
                        Err(e) => self.message = e.to_string(),
                    }
                }
                ui.weak("仅导入可信工作流。密钥使用 ${env.API_KEY} 引用。");
                if p.video() {
                    ui.weak("视频提交可引用 ${input.prompt}、${input.purpose} 和 ${input.request_id}。查询使用 ${input.task_id}。跨域下载需配置 video_task.download_origin。");
                }
                egui::ScrollArea::vertical()
                    .id_salt("adapter-json")
                    .max_height(130.)
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut p.adapter)
                                .code_editor()
                                .desired_width(f32::INFINITY),
                        );
                    });
            });
            ui.add_space(8.);
            let mut save = false;
            let mut cancel = false;
            ui.horizontal(|ui| {
                save = ui.button("验证并保存").clicked();
                cancel = ui.button("取消").clicked();
            });
            if save {
                p.name = p.name.trim().into();
                p.base = p.base.trim().trim_end_matches('/').into();
                if let Err(e) = p.validate() {
                    self.message = format!("{e:#}");
                    return;
                }
                if self.editing.is_empty() && self.profiles.iter().any(|x| x.name == p.name) {
                    self.message = "服务名称重复".into();
                    return;
                }
                let prev = self.profiles.clone();
                if let Some(old) = self.profiles.iter_mut().find(|x| x.name == p.name) {
                    if old.recognition() != p.recognition() || old.video() != p.video() {
                        self.message = "请新建服务以更换能力类型".into();
                        return;
                    }
                    *old = p.clone();
                } else {
                    self.profiles.push(p.clone());
                }
                if self.save() {
                    self.draft = None;
                } else {
                    self.profiles = prev;
                }
            } else if cancel {
                self.draft = None;
            }
            return;
        }
        if ui.button("＋ 添加 API 服务").clicked() {
            self.editing.clear();
            self.draft = Some(PLATFORMS[0].instance());
        }
        ui.weak("支持配音、转写和异步视频工作流。已配置的视频服务可在 AI 队列中选择。");
        let mut remove = None;
        for (i, p) in self.profiles.iter().enumerate() {
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.strong(&p.name);
                ui.weak(p.platform().map_or(
                    if p.video() {
                        "视频生成"
                    } else if p.recognition() {
                        "转写"
                    } else {
                        "配音"
                    },
                    |x| x.name.as_str(),
                ));
                ui.label(&p.model);
            });
            ui.label(&p.base);
            ui.horizontal(|ui| {
                if !p.video() && ui.button("选为默认").clicked() {
                    if p.recognition() {
                        self.recognition = p.name.clone();
                    } else {
                        self.provider = Provider::ThirdPartyApi {
                            service: p.name.clone(),
                        };
                    }
                    self.message = "已选择，点击左侧保存默认设置".into();
                }
                if ui.button("编辑").clicked() {
                    self.editing = p.name.clone();
                    self.draft = Some(p.clone());
                }
                if ui.button("删除").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            let p = self.profiles.remove(i);
            let old = (
                self.provider.clone(),
                self.recognition.clone(),
                self.http_enabled,
            );
            if self.recognition == p.name {
                self.recognition.clear();
            }
            if matches!(&self.provider,Provider::ThirdPartyApi{service} if service==&p.name) {
                self.provider = Provider::Http;
                self.http_enabled = false;
            }
            if !self.save() {
                self.profiles.insert(i, p);
                (self.provider, self.recognition, self.http_enabled) = old;
            }
        }
    }
}
fn confirm_api(p: &Profile, what: &str) -> bool {
    crate::dialog::confirm(
        "确认调用第三方 API",
        format!(
            "服务：{}\n地址：{}\n模型：{}\n发送：{}\n服务商可能收费，具体费用未知。继续吗？",
            p.name, p.base, p.model, what
        ),
    )
}

#[cfg(test)]
mod voice_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn mixed_cast_keeps_script_indices_and_service_defaults() -> anyhow::Result<()> {
        let mut center = Center {
            http_enabled: true,
            ..Default::default()
        };
        let mut profile = PLATFORMS[2].instance();
        profile.name = "cloud".into();
        profile.key = "dummy".into();
        center.profiles.push(profile);
        let actors = json!([{"id":"a","voice":{"aaService":"api:cloud","aaVoice":"tide"}},{"id":"b","voice":{"aaService":"local:demo","aaSpeaker":17}}]);
        let scene = json!({"setup":{"objects":[{"id":"stage","extraInfo":{"actorId":"a"}}]},"script":[
            {"type":"dialogue","actorId":"a","text":"一"},
            {"type":"dialogue","actorId":"b","text":"二"},
            {"type":"dialogue","instanceId":"stage","text":"三"},
            {"type":"narration","text":"四"},
            {"type":"dialogue","actorId":"a","text":"五","ttsConfig":{"audioPath":"exists.wav"}},
            {"type":"dialogue","text":"六"}]});
        let narrator = json!({"voice":{"aaService":"api:cloud"}});
        let plan = |idx| {
            crate::media::plan_speech(&scene, idx, &actors, &narrator, 9, 3, |cfg| {
                center.resolve_voice(cfg)
            })
        };
        let groups = plan(None)?;
        assert_eq!(groups.len(), 4);
        assert_eq!(
            groups[0].lines.iter().map(|l| l.0).collect::<Vec<_>>(),
            [0, 2]
        );
        assert!(matches!(&groups[0].provider,Provider::Approved(p) if p.voice=="tide"));
        assert_eq!(groups[1].lines[0].2["voiceType"], 17);
        assert!(matches!(&groups[2].provider,Provider::Approved(p) if p.voice=="stella"));
        assert_eq!(groups[3].lines[0].1, 9);
        assert_eq!(plan(Some(4))?[0].lines[0].0, 4);
        assert!(
            center
                .resolve_voice(&json!({"aaService":"api:gone"}))
                .is_err()
        );
        assert!(
            center
                .resolve_voice(&json!({"aaService":"api:cloud","aaVoice":"unknown"}))
                .is_err()
        );
        Ok(())
    }
}

fn model_storage(ui: &mut Ui, m: &Model, dir: &std::path::Path, idle: bool) -> Option<String> {
    let used = m.disk_usage(dir);
    if used == 0 {
        return None;
    }
    ui.weak(format!("占用 {:.1} MB", used as f64 / 1e6));
    if ui
        .add_enabled(idle, egui::Button::new("删除模型"))
        .clicked()
        && crate::dialog::confirm(
            "删除模型",
            format!("删除 {} 的本地文件及未完成下载？相关绑定将不可用。", m.name),
        )
    {
        Some(match m.remove_files(dir) {
            Ok(()) => "已删除本地模型".into(),
            Err(e) => format!("删除失败：{e:#}"),
        })
    } else {
        None
    }
}
