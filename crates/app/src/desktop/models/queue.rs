mod local;
mod pose;
mod review;
mod store;
mod video;
use super::*;
use crate::ai::resident;
use crate::{
    desktop::{Document, Finished, Studio, TaskKind},
    media::{self, SpeechGroup},
    timeline::{arr, st},
};
use anyhow::{Result, ensure};
use serde_json::Value;
use std::{collections::VecDeque, path::PathBuf};

struct Speech {
    path: PathBuf,
    ep: usize,
    sc: usize,
    scene: Value,
    index: Option<usize>,
    blocks: Vec<(usize, Value)>,
    groups: Vec<SpeechGroup>,
    endpoint: String,
}
enum Work {
    Local(local::Job),
    Speech(Speech),
    Preview(Value, String, SpeechGroup),
    Matte(Model, PathBuf, PathBuf),
    Asr(Box<Profile>, String, Option<PathBuf>),
    Video(video::Job, Box<Profile>),
}
struct Entry {
    name: String,
    work: Work,
}
#[derive(serde::Serialize, serde::Deserialize)]
struct Report {
    elapsed_ms: Option<u64>,
    files: Vec<PathBuf>,
    #[serde(skip)]
    review: review::State,
    #[serde(default, skip_serializing_if = "session_only")]
    job: Option<store::Saved>,
    name: String,
    ok: bool,
    // Raw errors may contain service URLs or credentials.
    #[serde(skip)]
    message: String,
    #[serde(skip)]
    source: Option<recording::Source>,
}
fn session_only(job: &Option<store::Saved>) -> bool {
    !matches!(job, Some(store::Saved::Local(_) | store::Saved::Video(..)))
}
#[derive(Default)]
pub(super) struct Queue {
    open: bool,
    restored: bool,
    warning: String,
    store: Option<store::Store>,
    started: Option<std::time::Instant>,
    pending: VecDeque<Entry>,
    active: Option<String>,
    job: Option<store::Saved>,
    history: VecDeque<Report>,
    output_dir: Option<PathBuf>,
    remaining: usize,
    preview: Option<JoinHandle<Result<()>>>,
    video_draft: video::Draft,
    video_running: Option<video::Running>,
    video_message: String,
}
impl Queue {
    pub(super) fn idle(&self) -> bool {
        self.active.is_none() && self.pending.is_empty()
    }
    fn push(&mut self, name: String, work: Work) {
        self.pending.push_back(Entry { name, work });
        self.persist();
    }
    fn next(&mut self) -> Option<Work> {
        if self.restored || self.active.is_some() || self.remaining == 0 {
            return None;
        }
        let entry = self.pending.pop_front()?;
        self.job = Some(store::Saved::capture(&entry.work));
        self.checkpoint(Some(&entry));
        self.started = Some(std::time::Instant::now());
        resident::take_stats();
        self.remaining -= 1;
        self.active = Some(entry.name);
        Some(entry.work)
    }
    fn prune_missing(&mut self) {
        // Keep partial results and inaccessible paths; absence must be confirmed.
        self.history.retain(|r| {
            r.files.is_empty() || !r.files.iter().all(|p| matches!(p.try_exists(), Ok(false)))
        });
        self.persist();
    }
    fn remove(&mut self, i: usize) {
        if i < self.remaining {
            self.remaining -= 1;
        }
        self.pending.remove(i);
        if self.pending.is_empty() {
            self.restored = false;
        }
        self.persist();
    }
    pub(super) fn files(&mut self, files: Vec<PathBuf>) {
        self.complete(true, String::new(), files);
    }
    pub(super) fn finish(&mut self, ok: bool, message: String) {
        self.complete(ok, message, vec![]);
    }
    fn complete(&mut self, ok: bool, mut message: String, mut files: Vec<PathBuf>) {
        if let Some(name) = self.active.take() {
            if ok && let Some(store::Saved::Matte(_, _, _, out)) = &self.job {
                files.push(out.clone());
            }
            let elapsed_ms = self.started.take().map(|t| t.elapsed().as_millis() as u64);
            for stat in resident::take_stats() {
                message.push('\n');
                message += &stat;
            }
            self.history.push_front(Report {
                elapsed_ms,
                files,
                review: Default::default(),
                job: self.job.take().filter(|j| {
                    !ok || matches!(j, store::Saved::Local(_) | store::Saved::Video(..))
                }),
                name,
                ok,
                message,
                source: None,
            });
            self.history.truncate(50);
            self.checkpoint(None);
        }
    }
}
impl Center {
    pub(super) fn refresh_installed(&mut self) {
        self.installed_repos = self
            .entries
            .iter()
            .flatten()
            .filter(|m| Self::installed(m))
            .map(|m| m.repo.clone())
            .collect();
    }
    pub(super) fn installed(m: &Model) -> bool {
        m.dir().is_ok_and(|dir| {
            m.files.iter().all(|f| {
                dir.join(&f.name)
                    .metadata()
                    .is_ok_and(|v| v.is_file() && v.len() == f.size)
            })
        })
    }
    pub(super) fn bound(&self) -> bool {
        !self.load_error && (!matches!(self.provider, Provider::Http) || self.http_enabled)
    }
    pub(in crate::desktop) fn can_speak(&self, doc: &Document, index: Option<usize>) -> bool {
        let mut any = false;
        for (i, b) in arr(doc.scene(), "script").iter().enumerate() {
            if index.is_some_and(|n| n != i)
                || !matches!(st(b, "type"), "dialogue" | "narration")
                || (index.is_none()
                    && (!st(&b["ttsConfig"], "audioPath").is_empty()
                        || st(b, "text").trim().is_empty()))
            {
                continue;
            }
            let cfg = media::speech_config(doc.scene(), b, &doc.p["actors"], &doc.p["narrator"]);
            if !self.voice_available(cfg) {
                return false;
            }
            any = true;
        }
        any
    }
    pub(in crate::desktop) fn voice_available(&self, cfg: &Value) -> bool {
        let id = st(cfg, "aaService");
        if self.load_error {
            return false;
        }
        if id == "http" {
            return true;
        }
        if let Some(repo) = id.strip_prefix("local:") {
            return self
                .entries
                .iter()
                .flatten()
                .any(|m| m.is_tts() && m.repo == repo && self.installed_repos.contains(repo));
        }
        if let Some(service) = id.strip_prefix("api:") {
            return self
                .profiles
                .iter()
                .any(|p| p.synthesis() && p.name == service);
        }
        id.is_empty()
            && self.bound()
            && match &self.provider {
                Provider::LocalCpu(repo) => {
                    self.entries.iter().flatten().any(|m| {
                        m.is_tts() && &m.repo == repo && self.installed_repos.contains(repo)
                    })
                }
                Provider::ThirdPartyApi { service } => self
                    .profiles
                    .iter()
                    .any(|p| p.synthesis() && &p.name == service),
                _ => true,
            }
    }
    pub(in crate::desktop) fn image_button(&mut self, ui: &mut Ui, doc: &Document) {
        self.project_buttons(ui, doc, true);
        self.local_buttons(ui, true);
        if let Some(m) = self.entries.iter().flatten().find(|m| {
            m.adapter == "modnet" && m.repo == self.cutout && self.installed_repos.contains(&m.repo)
        }) && ui.button("图片抠图 · 加入队列…").clicked()
            && let Some((input, out)) = cutout::select()
        {
            self.queue.push(
                format!(
                    "抠图 · {} · {}",
                    m.name,
                    input.file_name().unwrap_or_default().to_string_lossy()
                ),
                Work::Matte(m.clone(), input, out),
            );
            self.queue.open = true;
        }
    }
    pub(in crate::desktop) fn audio_button(&mut self, ui: &mut Ui, doc: &Document) {
        self.project_buttons(ui, doc, false);
        self.local_buttons(ui, false);
        let bound = self.local_model("wav2vec").is_some()
            || self
                .profiles
                .iter()
                .any(|p| p.recognition() && p.name == self.recognition);
        if ui
            .button(if bound {
                "录音转写与台词对齐…"
            } else {
                "导入逐字时间戳…"
            })
            .clicked()
        {
            self.audio_open = true;
        }
    }
    pub(in crate::desktop) fn enqueue_preview(
        &mut self,
        cfg: Value,
        endpoint: String,
        group: SpeechGroup,
    ) {
        self.queue
            .push("人物音色试听".into(), Work::Preview(cfg, endpoint, group));
        self.queue.open = true;
    }
    pub(super) fn enqueue_asr(&mut self, p: Profile, file: Option<PathBuf>) {
        let name = file
            .as_ref()
            .and_then(|p| p.file_name())
            .map_or("音频链接".into(), |n| n.to_string_lossy());
        self.queue.push(
            format!("转写 · {} · {name}", p.name),
            Work::Asr(Box::new(p), self.url.clone(), file),
        );
        self.queue.open = true;
    }
    pub(in crate::desktop) fn queue_button(&mut self, ui: &mut Ui) {
        let n = self.queue.pending.len() + usize::from(self.queue.active.is_some());
        if ui
            .button(format!(
                "AI 队列 {n}{}",
                if self.queue.restored {
                    " · 恢复"
                } else {
                    ""
                }
            ))
            .clicked()
        {
            self.queue.open = true;
        }
    }
    pub(in crate::desktop) fn queue_dialog(&mut self, ui: &Ui, doc: &mut Document) -> bool {
        let ctx = ui.ctx();
        let w = (ctx.content_rect().width() - 90.).clamp(300., 680.);
        let h = (ctx.content_rect().height() - 190.).clamp(140., 500.);
        if self.audio_open {
            let r = egui::Modal::new(egui::Id::unique("audio-editor")).show(ctx, |ui| {
                ui.set_width(w);
                ui.horizontal(|ui| {
                    ui.heading("录音与台词");
                    if ui.button("关闭").clicked() {
                        self.audio_open = false;
                    }
                });
                egui::ScrollArea::vertical()
                    .max_height(h)
                    .show(ui, |ui| self.audio(ui, doc));
            });
            if r.should_close() {
                self.audio_open = false
            }
            return true;
        }
        if !self.queue.open {
            return false;
        }
        let voice = self.local_model("wav2vec").cloned();
        let denoise = self.local_model("gtcrn").cloned();
        let mut chain = None;
        let mut retry = None;
        let q = &mut self.queue;
        let r = egui::Modal::new(egui::Id::unique("ai-queue")).show(ctx, |ui| {
            ui.set_width(w);
            ui.horizontal_wrapped(|ui| {
                ui.heading("AI 处理队列");
                if q.restored {
                    if ui.button("确认恢复（不运行）").clicked() {
                        q.restored = false;
                        q.persist();
                    }
                } else if q.remaining > 0 {
                    if ui.button("暂停后续").clicked() {
                        q.remaining = 0;
                    }
                } else if ui
                    .add_enabled(
                        !q.pending.is_empty() && q.active.is_none(),
                        egui::Button::new("开始处理"),
                    )
                    .clicked()
                {
                    q.remaining = q.pending.len();
                    ctx.request_repaint();
                }
                if ui.button("清空待处理").clicked() {
                    q.pending.clear();
                    q.restored = false;
                    q.persist();
                    q.remaining = 0;
                }
                if ui.button("关闭").clicked() {
                    q.open = false;
                }
            });
            if !q.warning.is_empty() {
                ui.colored_label(ui.visuals().warn_fg_color, &q.warning);
            }
            if q.restored {
                ui.weak("请核对中断任务的实际结果，移除已完成项，再确认恢复。不会自动重发。");
            }
            if let Some((job, profile)) = video::form(ui, &mut q.video_draft, &self.profiles, doc) {
                q.push(job.label(&profile.name), Work::Video(job, Box::new(profile)));
            }
            if !q.video_message.is_empty() {
                ui.label(&q.video_message);
            }
            ui.weak("按顺序处理本批，新增任务留到下一批。关闭窗口不停止任务。");
            ui.horizontal_wrapped(|ui| {
                ui.label("本地结果目录");
                if ui.button("选择…").clicked() && let Some(dir) = rfd::FileDialog::new().pick_folder() {
                    q.output_dir = Some(dir);
                    q.persist();
                }
                if q.output_dir.is_some() && ui.button("恢复默认").clicked() {
                    q.output_dir = None;
                    q.persist();
                }
                let path = q.output_dir.as_ref().map_or_else(|| "原文件所在目录".to_owned(), |p| p.display().to_string());
                ui.add(egui::Label::new(&path).truncate()).on_hover_text(path);
            });
            ui.weak("从下一项开始生效，适用于自动生成的文件。抠图仍单独选择保存位置。");
            ui.horizontal_wrapped(|ui| {
                let mut idle = resident::timeout();
                ui.label("空闲释放");
                let control = ui
                    .add(
                        egui::DragValue::new(&mut idle)
                            .range(0..=1800)
                            .suffix(" 秒"),
                    )
                    .on_hover_text("0 表示每次请求结束即释放");
                if control.changed() {
                    resident::configure(idle);
                }
                if control.drag_stopped()
                    || control.lost_focus()
                    || (control.changed() && !control.dragged() && !control.has_focus())
                {
                    q.persist();
                }
                ui.weak(resident::status());
                if ui.button("释放模型").clicked() {
                    resident::release();
                }
            });
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
            if let Some(name) = &q.active {
                let mut stop_video = false;
                ui.horizontal_wrapped(|ui| {
                    ui.spinner();
                    ui.label(name);
                    if let Some(t) = q.started {
                        ui.weak(format!("已用 {:.1} s", t.elapsed().as_secs_f32()));
                    }
                    if self.matte.is_some() || self.output_task.is_some() {
                        ui.label(self.stage.lock().unwrap().clone());
                        if ui.button("取消处理").clicked() {
                            self.cancel.store(true, Ordering::Relaxed);
                        }
                    }
                    if let Some(task) = &q.video_running {
                        stop_video = ui
                            .add_enabled(
                                !task.cancel.load(Ordering::Relaxed),
                                egui::Button::new("停止等待视频"),
                            )
                            .on_hover_text("服务商任务可能继续运行，可从记录恢复查询")
                            .clicked();
                    }
                });
                if stop_video && let Some(task) = &q.video_running {
                    task.cancel.store(true, Ordering::Relaxed);
                    q.remaining = 0;
                }
            }
            ui.separator();
            egui::ScrollArea::vertical().max_height(h).show(ui, |ui| {
                if q.pending.is_empty() && q.active.is_none() {
                    ui.weak("暂无待处理任务。绑定模型后，可在素材、剧本或配音面板添加任务。");
                }
                let mut swap = None;
                let mut remove = None;
                for (i, item) in q.pending.iter().enumerate() {
                    ui.push_id(i, |ui| {
                        ui.horizontal(|ui| {
                            if i > 0 && i != q.remaining && ui.small_button("↑").clicked() {
                                swap = Some(i);
                            }
                            if i + 1 < q.pending.len()
                                && i + 1 != q.remaining
                                && ui.small_button("↓").clicked()
                            {
                                swap = Some(i + 1);
                            }
                            if ui.small_button("移除").clicked() {
                                remove = Some(i);
                            }
                            ui.weak(if i < q.remaining { "本批" } else { "等待" });
                            ui.add(egui::Label::new(&item.name).truncate())
                                .on_hover_text(&item.name);
                        });
                    });
                }
                if let Some(i) = swap {
                    q.pending.swap(i - 1, i);
                    q.persist();
                }
                if let Some(i) = remove {
                    q.remove(i);
                }
                if !q.history.is_empty() {
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.strong("处理记录");
                        if ui.small_button("清理失效记录").on_hover_text("仅移除全部输出文件均已不存在的记录，不删除文件").clicked() {
                            q.prune_missing();
                        }
                        if ui.small_button("清除记录").clicked() && crate::dialog::confirm("清除全部处理记录", "包括仍有效的记录和未编辑的转写结果。不会删除任何输出文件。继续吗？") {
                            q.history.clear();
                            q.persist();
                        }
                    });
                }
                if !q.history.is_empty() {
                    ui.weak("保留最近 50 项。转写编辑、服务详情、云配音及云转写重试仅本次会话可用。");
                }
                for (i, item) in q.history.iter_mut().enumerate() {
                    ui.push_id(("history", i), |ui| {
                        ui.label(format!(
                            "{} · {}",
                            if item.ok { "完成" } else { "未完成" },
                            item.name
                        ));
                        if let Some(ms) = item.elapsed_ms {
                            ui.weak(format!("总耗时 {:.2} s", ms as f64 / 1000.));
                        }
                        if !item.message.is_empty() { ui.weak(&item.message); }
                        for path in &item.files { ui.label(path.display().to_string()); }
                        if item.ok && let Some(store::Saved::Local(j)) = &item.job
                            && matches!(j.adapter.as_str(), "kim" | "gtcrn")
                            && let Some(path) = item.files.first() {
                            ui.horizontal_wrapped(|ui| {
                                for (model, label) in [(voice.as_ref(), "接续转写"), (denoise.as_ref(), "接续降噪")] {
                                    if let Some(m) = model && m.adapter != j.adapter && ui.small_button(label).on_hover_text("使用人声或降噪文件加入下一批").clicked() {
                                        chain = Some(local::Job::new(m, path.clone(), String::new()));
                                    }
                                }
                            });
                        }
                        if item.ok {
                            review::show(ui, item, doc);
                            video::review(ui, item, doc, &mut q.video_message);
                        }
                        if (!item.ok || (item.source.is_none() && matches!(&item.job, Some(store::Saved::Local(j)) if j.adapter == "wav2vec")))
                            && let Some(job) = &item.job
                            && ui.small_button(if matches!(job, store::Saved::Video(..)) {
                                "继续任务"
                            } else {
                                "重新入队"
                            }).clicked()
                        {
                            retry = Some((item.name.clone(), job.clone()));
                        }
                        if !item.ok
                            && let Some(store::Saved::Video(job, profile)) = &item.job
                            && ui.small_button("重新生成…").clicked()
                            && crate::dialog::confirm("重新提交视频生成", "新的提交可能再次计费。请先核对原任务的状态。继续加入队列吗？")
                        {
                            let mut job = job.clone();
                            job.fresh();
                            retry = Some((item.name.clone(), store::Saved::Video(job, profile.clone())));
                        }
                        let edit = item.source.is_some()
                            && ui
                                .add_enabled(!doc.p.is_null(), egui::Button::new("编辑转写结果…"))
                                .clicked();
                        if edit
                            && (self.recording.source.is_none()
                                || crate::dialog::confirm(
                                    "切换录音",
                                    "替换当前录音预览和未应用的编辑？",
                                ))
                        {
                            self.recording = Default::default();
                            self.recording.source = item.source.take();
                            self.transcript = self.recording.source.as_ref().unwrap().text.clone();
                            self.audio_message.clear();
                            self.audio_open = true;
                        }
                        ui.add_space(6.);
                    });
                }
            });
        });
        if r.should_close() {
            q.open = false;
        }
        if !q.open || self.audio_open {
            for r in &mut q.history {
                r.review.stop();
            }
        }
        if let Some(job) = chain {
            self.queue.push(
                format!("{} · {}", job.adapter, job.input.display()),
                Work::Local(job),
            );
        }
        if let Some((name, saved)) = retry {
            match saved.restore(self) {
                Ok(Work::Video(job, profile)) => {
                    let queued = self.queue.pending.iter().any(
                        |entry| matches!(&entry.work, Work::Video(other, _) if job.same_run(other)),
                    ) || matches!(&self.queue.job, Some(store::Saved::Video(other, _)) if job.same_run(other));
                    if !queued {
                        self.queue.push(name, Work::Video(job, profile));
                    }
                }
                Ok(work) => self.queue.push(name, work),
                Err(e) => self.queue.warning = e.to_string(),
            }
        }
        true
    }
    pub(in crate::desktop) fn finish_speech(&mut self, result: Result<()>) {
        if self.matte.is_none()
            && self.output_task.is_none()
            && self.transcribing.is_none()
            && self.queue.preview.is_none()
            && self.queue.video_running.is_none()
        {
            self.queue.finish(
                result.is_ok(),
                result.map_or_else(|e| format!("{e:#}"), |_| "已写入工程，可撤销".into()),
            );
        }
    }
}
impl Studio {
    fn speech_plan(&self, scene: &Value, index: Option<usize>) -> Result<Vec<SpeechGroup>> {
        media::plan_speech(
            scene,
            index,
            &self.doc.p["actors"],
            &self.doc.p["narrator"],
            self.voice,
            self.models.speaker,
            |cfg| self.models.resolve_voice(cfg),
        )
    }
    pub(in crate::desktop) fn synth(&mut self, batch: bool) -> Result<()> {
        let index = (!batch).then_some(self.doc.block);
        let groups = self.speech_plan(self.doc.scene(), index)?;
        let blocks: Vec<_> = groups
            .iter()
            .flat_map(|g| {
                g.lines
                    .iter()
                    .map(|l| (l.0, self.doc.scene()["script"][l.0].clone()))
            })
            .collect();
        let name = format!(
            "配音 · 第 {} 集 / 第 {} 场 · {} 句 · {}",
            self.doc.ep + 1,
            self.doc.sc + 1,
            blocks.len(),
            st(&blocks[0].1, "text")
                .chars()
                .take(24)
                .collect::<String>()
        );
        let job = Speech {
            path: self.doc.path.clone(),
            ep: self.doc.ep,
            sc: self.doc.sc,
            scene: self.doc.scene()["id"].clone(),
            index,
            blocks,
            groups,
            endpoint: self.endpoint.clone(),
        };
        if self.models.queue.pending.iter().any(|item|matches!(&item.work,Work::Speech(old) if old.path==job.path && old.ep==job.ep && old.sc==job.sc && old.blocks.iter().any(|(i,_)| job.blocks.iter().any(|(j,_)|i==j)))){
            self.status="台词已在队列中，若要重新配置，请先移除原任务".into();
            self.models.queue.open=true;return Ok(())
        }
        self.models.queue.push(name, Work::Speech(job));
        self.status = "配音已加入 AI 队列".into();
        Ok(())
    }
    fn start_speech(&mut self, s: Speech) -> Result<()> {
        let scene = &self.doc.p["episodes"][s.ep]["scenes"][s.sc];
        ensure!(
            s.path == self.doc.path && scene.is_object() && scene["id"] == s.scene,
            "工程或场景已变更，请重新添加"
        );
        ensure!(
            s.blocks.iter().all(|(i, b)| scene["script"][*i] == *b)
                && self.speech_plan(scene, s.index)? == s.groups
                && self.endpoint == s.endpoint,
            "台词或配音设置已变更，请重新添加"
        );
        ensure!(
            self.models.confirm_groups(&s.groups, &s.endpoint),
            "已取消外发"
        );
        self.stop();
        self.doc.convert()?;
        if self.doc.path != s.path {
            for item in &mut self.models.queue.pending {
                if let Work::Speech(other) = &mut item.work
                    && other.path == s.path
                {
                    other.path = self.doc.path.clone();
                }
            }
        }
        self.models.queue.persist();
        self.doc.save()?;
        let path = self.doc.path.clone();
        let root = self.doc.root().to_owned();
        let before = self.doc.p["episodes"][s.ep]["scenes"][s.sc].clone();
        self.job_as(TaskKind::Speech, move || {
            Ok(Finished::Edit(media::synthesize(
                (&path, &root),
                before,
                s.groups,
                s.endpoint,
            )?))
        });
        Ok(())
    }
    pub(in crate::desktop) fn poll_queue(&mut self, ui: &Ui) {
        let settings_open = self.settings_active();
        let m = &mut self.models;
        video::poll(&mut m.queue);
        if m.queue.preview.as_ref().is_some_and(|t| t.is_finished()) {
            let result = m
                .queue
                .preview
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("试听中断")));
            m.queue.finish(
                result.is_ok(),
                result.map_or_else(|e| format!("{e:#}"), |_| "试听完成".into()),
            );
        }
        if m.transcribing.as_ref().is_some_and(|t| t.is_finished()) {
            match m.transcribing.take().unwrap().join() {
                Ok(Ok(src)) => {
                    m.queue.finish(true, "请打开结果核对后再追加台词".into());
                    m.queue.history.front_mut().unwrap().source = Some(src);
                    self.tray.send("转写完成，请在 AI 队列查看。", false);
                }
                Ok(Err(e)) => m.queue.finish(false, format!("{e:#}")),
                Err(_) => m.queue.finish(false, "转写线程中断".into()),
            }
        }
        if m.queue.active.is_some() || m.queue.remaining > 0 {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(150));
        }
        if settings_open
            || self.worker.is_some()
            || self.chat.busy()
            || self.importing.is_some()
            || self.import_screenplay.is_some()
            || m.task.is_some()
            || m.runtimes.busy()
        {
            return;
        }
        let Some(work) = m.queue.next() else { return };
        match work {
            Work::Preview(cfg, endpoint, group) => {
                if !m.resolve_voice(&cfg).is_ok_and(|p| p == group.provider) {
                    m.queue.finish(false, "试听服务已改变".into());
                    return;
                }
                let allowed = if matches!(group.provider, Provider::Http) {
                    crate::dialog::confirm(
                        "确认 HTTP 音色试听",
                        format!("向 {endpoint} 发送固定试听文本及音色参数。继续吗？"),
                    )
                } else {
                    m.confirm_groups(std::slice::from_ref(&group), &endpoint)
                };
                if !allowed {
                    m.queue.finish(false, "已取消外发".into());
                    return;
                }
                let line = group.lines.into_iter().next().unwrap().2;
                m.queue.preview = Some(std::thread::spawn(move || {
                    crate::desktop::library::voice::audition(group.provider, endpoint, line)
                }));
            }
            Work::Speech(s) => {
                if let Err(e) = self.start_speech(s) {
                    self.models.queue.finish(false, format!("{e:#}"));
                }
            }
            Work::Local(job) => m.dispatch_local(job),
            Work::Video(job, profile) => {
                if let Err(e) = video::dispatch(m, job, *profile) {
                    m.queue.finish(false, format!("{e:#}"));
                }
            }
            Work::Matte(model, input, out) => {
                if m.cutout != model.repo {
                    m.queue.finish(false, "抠图绑定已改变".into());
                    return;
                }
                m.cancel = Default::default();
                m.stage = Default::default();
                m.matte = Some(cutout::start(
                    model,
                    input,
                    out,
                    m.cancel.clone(),
                    m.stage.clone(),
                ));
            }
            Work::Asr(p, url, file) => {
                if m.recognition != p.name || !m.profiles.contains(&p) {
                    m.queue.finish(false, "转写服务已变更".into());
                    return;
                }
                let what = file.as_ref().map_or_else(
                    || "填写的音频链接及其查询参数".into(),
                    |f| format!("录音文件：{}", f.display()),
                );
                if confirm_api(&p, &what) {
                    m.transcribing = Some(std::thread::spawn(move || {
                        recording::recognize(*p, url, file)
                    }));
                } else {
                    m.queue.finish(false, "已取消外发".into());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn prune_only_fully_missing_outputs() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let missing = dir.path().join("missing.wav");
        let kept = dir.path().join("kept.wav");
        std::fs::write(&kept, b"original")?;
        let mut q = Queue::default();
        for files in [vec![], vec![kept.clone(), missing.clone()], vec![missing]] {
            q.active = Some("test".into());
            q.files(files);
        }
        q.prune_missing();
        assert_eq!(q.history.len(), 2);
        assert_eq!(q.history[0].files.len(), 2);
        assert_eq!(std::fs::read(kept)?, b"original");
        Ok(())
    }
    fn editor() -> Studio {
        let mut app = Studio::default();
        app.doc.p = json!({"episodes":[{"scenes":[{"id":"scene-a","script":[{"id":"a","type":"narration","text":"第一句"},{"id":"b","type":"narration","text":"第二句"}]}]}]});
        app
    }
    #[test]
    fn unbound_has_no_implicit_http() {
        let mut app = editor();
        assert!(!app.models.can_speak(&app.doc, None));
        assert!(app.synth(false).is_err());
        app.doc.p["narrator"] = json!({"voice":{"aaService":"http"}});
        assert!(app.models.can_speak(&app.doc, Some(0)));
        app.doc.p["narrator"]["voice"]["aaService"] = json!("local:missing");
        assert!(!app.models.can_speak(&app.doc, None));
    }
    #[test]
    fn queue_requires_start_and_never_extends_a_running_batch() {
        let mut app = editor();
        app.models.http_enabled = true;
        app.synth(false).unwrap();
        app.synth(false).unwrap();
        assert_eq!(app.models.queue.pending.len(), 1);
        assert!(app.models.queue.next().is_none());
        assert!(app.worker.is_none());
        app.models.queue.remaining = 1;
        app.doc.block = 1;
        app.synth(false).unwrap();
        let q = &mut app.models.queue;
        assert!(q.next().is_some());
        assert!(q.next().is_none());
        q.finish(false, "failed".into());
        assert!(q.next().is_none());
        assert_eq!(q.pending.len(), 1);
        q.remaining = 1;
        q.remove(0);
        assert_eq!(q.remaining, 0);
    }
    #[test]
    fn changed_script_or_binding_rejected_before_dispatch() {
        for edit_text in [true, false] {
            let mut app = editor();
            app.models.http_enabled = true;
            app.synth(true).unwrap();
            app.models.queue.remaining = 1;
            if edit_text {
                app.doc.scene_mut()["script"][0]["text"] = json!("新文本");
            } else {
                app.models.http_enabled = false;
            }
            let ctx = egui::Context::default();
            ctx.run_ui(Default::default(), |ui| {
                app.poll_queue(ui);
                app.models.queue.open = true;
                app.models.queue_dialog(ui, &mut app.doc);
            })
            .drop_without_applying_deltas();
            assert!(app.worker.is_none());
            assert!(!app.models.queue.history[0].ok);
            assert!(app.models.queue.active.is_none());
        }
    }
    #[test]
    fn asr_results_are_not_applied_automatically() {
        let mut app = editor();
        let before = app.doc.p.clone();
        app.models.queue.active = Some("录音".into());
        app.models.transcribing = Some(std::thread::spawn(|| {
            let mut src = recording::Source::default();
            src.text = "转写结果".into();
            Ok(src)
        }));
        while !app.models.transcribing.as_ref().unwrap().is_finished() {
            std::thread::yield_now();
        }
        let ctx = egui::Context::default();
        ctx.run_ui(Default::default(), |ui| app.poll_queue(ui))
            .drop_without_applying_deltas();
        assert_eq!(app.doc.p, before);
        assert_eq!(
            app.models.queue.history[0].source.as_ref().unwrap().text,
            "转写结果"
        );
    }
}
