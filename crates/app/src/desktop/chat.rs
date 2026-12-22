use super::*;
use agent::{Config, Event, Input, Reply};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
mod store;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Usage {
    input: u64,
    output: u64,
    requests: u64,
    last_input: u64,
    total: u64,
    cached: u64,
    cache_reports: u64,
    unknown: u64,
    // Read only during import of pre-metering archives.
    #[serde(skip_serializing)]
    estimated: u64,
    legacy: u64,
}
impl Usage {
    fn from_legacy(&mut self) {
        if self.estimated > 0 {
            *self = Self {
                legacy: self.requests,
                ..Default::default()
            };
        } else {
            self.total = self.input.saturating_add(self.output);
        }
    }
    fn record(&mut self, event: &str) {
        let Ok(report) = serde_json::from_str::<Option<agent::stream::Reported>>(event) else {
            return;
        };
        self.requests += 1;
        let Some(r) = report else {
            self.unknown += 1;
            return;
        };
        self.input = self.input.saturating_add(r.input);
        self.output = self.output.saturating_add(r.output);
        self.total = self.total.saturating_add(r.total);
        self.last_input = r.input;
        if let Some(c) = r.cached {
            self.cached = self.cached.saturating_add(c);
            self.cache_reports += 1;
        }
    }
    fn label(&self) -> String {
        if self.requests == self.unknown {
            return if self.requests + self.legacy == 0 {
                "暂无用量"
            } else {
                "用量未知"
            }
            .into();
        }
        format!(
            "{} tokens{}",
            self.total,
            if self.unknown + self.legacy > 0 {
                "（部分）"
            } else {
                ""
            }
        )
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Session {
    #[serde(skip)]
    saved: Option<(i64, usize)>,
    #[serde(default)]
    usage: Usage,
    #[serde(skip)]
    work: bool,
    #[serde(skip)]
    attach_frame: bool,
    turns: Vec<Turn>,
    histories: HashMap<String, Vec<V>>,
    #[serde(skip)]
    draft: String,
}
impl Session {
    fn title(&self) -> String {
        self.turns
            .first()
            .map_or_else(|| "新对话".into(), |t| t.task.chars().take(12).collect())
    }
}
#[derive(Serialize, Deserialize)]
struct Turn {
    task: String,
    replies: Vec<Row>,
    note: String,
    failed: bool,
}
#[derive(Default, Serialize, Deserialize)]
struct Row {
    id: String,
    title: String,
    thinking: String,
    tools: Vec<String>,
    answer: String,
    #[serde(skip)]
    question: Option<agent::questions::Question>,
    #[serde(skip)]
    question_draft: String,
    #[serde(skip)]
    question_error: String,
}
impl Row {
    fn clear_question(&mut self) {
        self.question = None;
        self.question_draft.clear();
        self.question_error.clear();
    }

    fn question_ui(&mut self, ui: &mut Ui) {
        let Some(question) = &self.question else {
            return;
        };
        let mut reply = None;
        ui.group(|ui| {
            ui.label(R::new("等待你的回答").strong());
            ui.add(e::Label::new(&question.prompt.question).wrap());
            for option in &question.prompt.options {
                if ui.add(e::Button::new(option).wrap()).clicked() {
                    reply = Some(option.clone());
                }
            }
            ui.add(
                e::TextEdit::multiline(&mut self.question_draft)
                    .desired_width(ui.available_width())
                    .desired_rows(2)
                    .char_limit(2000)
                    .hint_text("或输入自己的回答"),
            );
            if ui
                .add_enabled(
                    !self.question_draft.trim().is_empty(),
                    e::Button::new("提交回答"),
                )
                .clicked()
            {
                reply = Some(self.question_draft.clone());
            }
            ui.weak("回答会发给当前模型，不改变权限。可用下方的停止按钮取消整批任务。");
            if !self.question_error.is_empty() {
                ui.colored_label(C::LIGHT_RED, &self.question_error);
            }
        });
        if let Some(reply) = reply {
            match crate::bridge::invoke("agent", 5, &(question.id, &reply), |_, _| Ok(())) {
                Ok(()) => {
                    self.tools.push(format!(
                        "Agent 提问：{}\n你的回答：{}",
                        question.prompt.question,
                        reply.trim()
                    ));
                    self.clear_question();
                }
                Err(err) => self.question_error = err.to_string(),
            }
        }
    }
}
enum Update {
    Tick,
    Delta(Event),
    End(Result<Proposal>),
}
struct Proposal {
    path: std::path::PathBuf,
    replies: Vec<Reply>,
    previews: Vec<V>,
}
impl Proposal {
    fn prepare(path: std::path::PathBuf, replies: Vec<Reply>) -> Result<Self> {
        let previews = replies
            .iter()
            .filter_map(|r| r.change.as_ref())
            .map(|(old, new)| {
                ensure!(id(old)? == id(new)?, "返回了不同场景");
                crate::mcp::quality::preview(old, new)
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            path,
            replies,
            previews,
        })
    }
}
#[derive(Default)]
pub(super) struct Chat {
    store: store::Store,
    cfg: Config,
    settings: Option<Config>,
    sessions: Vec<Session>,
    active: usize,
    rx: Option<mpsc::Receiver<Update>>,
    proposal: Option<Proposal>,
    error: String,
    config_error: String,
}
impl Chat {
    pub fn settings(&mut self) {
        self.settings = Some(self.cfg.clone());
    }
    pub(super) fn settings_open(&self) -> bool {
        self.settings.is_some()
    }
    pub fn busy(&self) -> bool {
        self.rx.is_some() || self.proposal.is_some()
    }
    pub fn init(&mut self) {
        self.proposal = None;
        self.store = Default::default();
        self.settings = None;
        self.sessions = vec![Session::default()];
        self.active = 0;
        self.error.clear();
        match Config::load() {
            Ok(c) => {
                self.cfg = c;
                self.config_error.clear()
            }
            Err(e) => {
                self.cfg = Config::default();
                self.config_error = format!("读取配置失败，请重新保存 · {e}");
                self.settings = Some(self.cfg.clone())
            }
        }
    }
    fn current(&mut self) -> &mut Session {
        &mut self.sessions[self.active]
    }
    fn finish(&mut self, result: Result<Proposal>, doc: &mut Document) -> Result<()> {
        for row in &mut self.current().turns.last_mut().unwrap().replies {
            row.clear_question();
        }
        let proposal = result?;
        ensure!(proposal.path == doc.path, "工程已改变");
        let replies = &proposal.replies;
        let s = self.current();
        let t = s.turns.last_mut().unwrap();
        ensure!(replies.len() == t.replies.len(), "返回的场景数不匹配");
        for (row, r) in t.replies.iter().zip(replies) {
            if let Some((before, _)) = &r.change {
                ensure!(id(before)? == row.id, "返回了未选中的场景");
            }
        }
        if replies.iter().any(|r| r.change.is_some()) {
            if !s.work {
                t.note = "只读权限下未应用修改。选择「可编辑」后可重新发送。".into();
                return Ok(());
            }
            t.note = "等待确认，尚未写入工程".into();
            self.proposal = Some(proposal);
            return Ok(());
        }
        self.accept(proposal.replies, doc).map(|_| ())
    }
    fn confirm(&mut self, doc: &mut Document) -> Result<usize> {
        let proposal = self.proposal.take().context("没有待确认修改")?;
        ensure!(
            self.current().work && proposal.path == doc.path,
            "工程或编辑权限已改变"
        );
        self.accept(proposal.replies, doc)
    }
    fn accept(&mut self, replies: Vec<Reply>, doc: &mut Document) -> Result<usize> {
        let s = self.current();
        let t = s.turns.last_mut().unwrap();
        let changes = replies
            .iter()
            .filter_map(|r| r.change.clone())
            .collect::<Vec<_>>();
        if !changes.is_empty() {
            for (before, _) in &changes {
                ensure!(
                    scene(&doc.p, id(before)?)? == before,
                    "场景已改变，请重新生成修改"
                );
            }
            doc.convert()?;
            doc.save()?;
            recovery::before_agent(doc, "Agent 修改前")?;
            commit(&doc.path, &changes)?;
            doc.accepted(&changes)?;
            t.note = format!("已更新 {} 个场景 · Ctrl+Z 撤销", changes.len());
        }
        for (row, reply) in t.replies.iter_mut().zip(replies) {
            if let Some((old, new)) = reply.change
                && row.answer.is_empty()
            {
                let mut details = vec![];
                if old["title"] != new["title"] {
                    details.push(format!("标题改为「{}」", st(&new, "title")))
                }
                if old["script"] != new["script"] {
                    details.push(format!("已更新剧本，共 {} 段", arr(&new, "script").len()))
                }
                if old["setup"] != new["setup"] {
                    details.push("已更新场景布局".into())
                }
                row.answer = if details.is_empty() {
                    "场景内容未变化".into()
                } else {
                    details.join("。")
                };
            }
            s.histories.insert(row.id.clone(), reply.history);
        }
        Ok(changes.len())
    }
    fn failed(&mut self, message: String) {
        self.rx = None;
        self.proposal = None;
        let turn = self.current().turns.last_mut().unwrap();
        for row in &mut turn.replies {
            row.clear_question();
        }
        turn.note = message;
        turn.failed = true;
        self.persist();
    }
    fn send(
        &mut self,
        doc: &Document,
        ids: &BTreeSet<String>,
        time: f32,
        setup: bool,
    ) -> Result<()> {
        ensure!(self.config_error.is_empty(), "请先修复 AI 配置");
        self.cfg.endpoint()?;
        self.cfg.token()?;
        let mut targets = ids.clone();
        if targets.is_empty() {
            targets.insert(id(doc.scene())?.into());
        }
        ensure!(targets.len() <= 8, "最多同时处理 8 个场景");
        let s = self.current();
        let task = s.draft.trim().to_owned();
        ensure!(!task.is_empty(), "请输入问题或任务");
        let attachment = if s.attach_frame {
            ensure!(
                targets.len() == 1 && targets.contains(id(doc.scene())?),
                "附图仅支持当前场景，请切换到仅当前场景"
            );
            let permit = crate::mcp::http::RenderPermit::acquire()?;
            Some((doc.p.clone(), doc.root().to_owned(), permit))
        } else {
            None
        };
        let mut inputs = vec![];
        let mut rows = vec![];
        for key in targets {
            let before = scene(&doc.p, &key)?;
            inputs.push(Input {
                before: before.clone(),
                image: None,
                task: task.clone(),
                history: s.histories.get(&key).cloned().unwrap_or_default(),
            });
            rows.push(Row {
                id: key,
                title: st(before, "title").into(),
                ..Default::default()
            });
        }
        s.attach_frame = false;
        s.draft.clear();
        s.turns.push(Turn {
            task,
            replies: rows,
            note: String::new(),
            failed: false,
        });
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let mut cfg = self.cfg.clone();
        if !self.current().work {
            cfg.system.push_str("\n当前是只读对话模式。只回答问题或提供修改建议，不要调用 apply_commands 或 apply_track_edits，不要声称已修改工程。");
        }
        let path = doc.path.clone();
        std::thread::spawn(move || {
            let run = || -> Result<Vec<Reply>> {
                let mut result = None;
                if let Some((project, root, _permit)) = attachment {
                    let input = &mut inputs[0];
                    input.image = Some(crate::mcp::agent_frame(
                        &project,
                        &root,
                        &input.before,
                        time,
                        setup,
                    )?);
                }
                crate::bridge::invoke("agent", 4, &(inputs, cfg), |tag, data| {
                    match tag {
                        0 => result = Some(serde_json::from_slice(data)?),
                        1 => tx
                            .send(Update::Delta(serde_json::from_slice(data)?))
                            .map_err(|_| anyhow::anyhow!("已停止"))?,
                        2 => tx
                            .send(Update::Tick)
                            .map_err(|_| anyhow::anyhow!("已停止"))?,
                        _ => anyhow::bail!("未知 Agent 事件"),
                    }
                    Ok(())
                })?;
                result.context("没有收到回复")
            };
            let _ = tx.send(Update::End(
                run().and_then(|replies| Proposal::prepare(path, replies)),
            ));
        });
        Ok(())
    }
    fn configure(&mut self, ctx: &e::Context) {
        let Some(c) = &mut self.settings else { return };
        let mut save = false;
        let mut close = false;
        let settings = e::Window::new("AI 设置")
            .collapsible(false)
            .resizable(true)
            .default_width(440.)
            .default_height(570.)
            .anchor(e::Align2::CENTER_CENTER, e::Vec2::ZERO)
            .vscroll(true);
        settings.show(ctx, |ui| {
            ui.visuals_mut().weak_text_alpha = 0.8;
            ui.label("Base URL  ·  OpenAI 兼容 Chat Completions");
            if ui
                .add(e::TextEdit::singleline(&mut c.base).desired_width(f32::INFINITY))
                .changed()
            {
                c.key.clear();
            }
            ui.label("API Key");
            ui.add(
                e::TextEdit::singleline(&mut c.key)
                    .password(true)
                    .desired_width(f32::INFINITY),
            );
            if c.official() {
                ui.weak("留空使用 DEEPSEEK_API_KEY");
            } else {
                ui.weak("更改地址后需重填密钥。本机无鉴权服务可留空。");
            }
            ui.label("模型");
            ui.add(e::TextEdit::singleline(&mut c.model).desired_width(f32::INFINITY));
            if c.official() {
                ui.checkbox(&mut c.thinking, "DeepSeek 思考模式");
            }
            ui.label("附加系统提示词");
            ui.add(
                e::TextEdit::multiline(&mut c.system)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                ui.label("上下文上限");
                ui.add(
                    e::DragValue::new(&mut c.limit)
                        .range(2000..=10_000_000)
                        .speed(1000)
                        .suffix(" tokens"),
                );
            });
            ui.horizontal(|ui| {
                ui.checkbox(&mut c.compact, "自动压缩历史");
                ui.add_enabled(
                    c.compact,
                    e::DragValue::new(&mut c.threshold)
                        .range(30..=95)
                        .suffix("%"),
                );
            });
            ui.weak("按估算用量摘录较早的对话。配置由 Windows 当前用户加密保存。");
            ui.weak("切换接口、模型或思考模式会清空本次会话列表。");
            if !self.config_error.is_empty() {
                ui.colored_label(C::LIGHT_RED, &self.config_error);
            }
            ui.horizontal(|ui| {
                if ui.button("恢复默认").clicked() {
                    *c = Config::default()
                }
                close = ui.button("取消").clicked();
                save = button(ui, "保存设置");
            });
        });
        if save {
            match c.save() {
                Ok(()) => {
                    if c.base != self.cfg.base
                        || c.model != self.cfg.model
                        || c.thinking != self.cfg.thinking
                    {
                        self.sessions = vec![Session::default()];
                        self.active = 0;
                    }
                    self.cfg = c.clone();
                    self.config_error.clear();
                    self.error.clear();
                    self.persist();
                    close = true;
                }
                Err(e) => self.config_error = e.to_string(),
            }
        }
        if close {
            self.settings = None;
            self.config_error = Config::load()
                .err()
                .map(|e| format!("读取配置失败 · {e}"))
                .unwrap_or_default();
        }
    }
}
impl Studio {
    pub(super) fn chat_tick(&mut self, ui: &Ui) {
        let chat = &mut self.chat;
        while let Some(rx) = &chat.rx {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(35));
            match rx.try_recv() {
                Ok(Update::Tick) => {}
                Ok(Update::Delta(ev)) => {
                    if ev.kind == "usage" {
                        chat.current().usage.record(&ev.text);
                        continue;
                    }
                    let turn = chat.current().turns.last_mut().unwrap();
                    let Some(row) = turn.replies.get_mut(ev.index) else {
                        continue;
                    };
                    match ev.kind.as_str() {
                        "answer" => row.answer.push_str(&ev.text),
                        "thinking" => row.thinking.push_str(&ev.text),
                        "tool" => row.tools.push(ev.text),
                        "question" => match serde_json::from_str(&ev.text) {
                            Ok(question) => row.question = Some(question),
                            Err(err) => row.tools.push(format!("无法显示 Agent 提问：{err}")),
                        },
                        _ => {}
                    }
                }
                Ok(Update::End(r)) => {
                    chat.rx = None;
                    if let Err(e) = chat.finish(r, &mut self.doc) {
                        self.tray.send("Agent 请求失败，请返回编辑器查看。", true);
                        self.notices.error(&format!("Agent 请求失败 · {e:#}"));
                        chat.failed(format!("{e:#}"));
                        continue;
                    }
                    if chat.proposal.is_some() {
                        self.tray.send("Agent 修改方案已生成，等待确认。", false);
                        continue;
                    }
                    self.tray.send("Agent 已完成回复。", false);
                    chat.persist();
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(_) => chat.failed("Agent 意外结束".into()),
            }
        }
        if let Some(proposal) = &chat.proposal {
            let mut decision = None;
            e::Window::new("Agent 修改预览")
                .collapsible(false)
                .default_width(540.)
                .show(ui.ctx(), |ui| {
                    ui.label("尚未写入 · 质检按 9 个时间点采样，不代表最终渲染。长值将省略。");
                    e::ScrollArea::vertical().max_height(300.).show(ui, |ui| {
                        for preview in &proposal.previews {
                            ui.strong(format!(
                                "场景 {} · {} 条提示",
                                preview["scene"], preview["quality"]["warnings"]
                            ));
                            for line in arr(preview, "changes") {
                                ui.label(line.as_str().unwrap_or_default());
                            }
                            if preview["truncated"] == true {
                                ui.label("仅显示前 64 项变更");
                            }
                            for issue in arr(&preview["quality"], "issues") {
                                ui.label(format!(
                                    "{} ms · {} · {}",
                                    issue["time_ms"],
                                    issue.get("object").unwrap_or(&issue["location"]),
                                    st(issue, "message")
                                ));
                            }
                            ui.separator();
                        }
                    });
                    ui.horizontal(|ui| {
                        if ui.button("放弃修改").clicked() {
                            decision = Some(false);
                        }
                        if ui.button("确认应用全部修改").clicked() {
                            decision = Some(true);
                        }
                    });
                });
            match decision {
                Some(false) => chat.failed("已放弃修改，未写入工程".into()),
                Some(true) => match chat.confirm(&mut self.doc) {
                    Ok(n) => {
                        if let Some(view) = &mut self.view {
                            view.stage.invalidate();
                        }
                        self.status = format!("已更新 {n} 个场景，可以撤销");
                        chat.persist();
                    }
                    Err(err) => {
                        self.notices.error(&format!("无法应用修改 · {err:#}"));
                        chat.failed(format!("{err:#}"));
                    }
                },
                None => {}
            }
        }
        if !chat.busy() && chat.store.project != self.doc.path {
            chat.attach(&self.doc.path);
        }
        if !chat.busy() {
            chat.configure(ui.ctx());
        }
    }
    pub(super) fn chat_ui(&mut self, ui: &mut Ui) {
        let chat = &mut self.chat;
        let busy = chat.busy();
        let locked = busy || chat.settings.is_some();
        ui.spacing_mut().item_spacing = vec2(5., 5.);
        let width = ui.available_width();
        ui.add_enabled_ui(!locked, |ui| {
            ui.horizontal(|ui| {
                let id = chat.active;
                ui.spacing_mut().combo_width = 40.;
                e::ComboBox::from_id_salt("agent-session")
                    .width((width - 74.).max(40.))
                    .truncate()
                    .selected_text(chat.current().title())
                    .show_ui(ui, |ui| {
                        for (i, s) in chat.sessions.iter().enumerate().rev() {
                            ui.selectable_value(&mut chat.active, i, s.title());
                        }
                    });
                if ui
                    .add(e::Button::new("＋").frame(false))
                    .on_hover_text("新建对话")
                    .clicked()
                {
                    chat.sessions.push(Session::default());
                    chat.active = chat.sessions.len() - 1;
                }
                if ui
                    .add(e::Button::new("设置").frame(false))
                    .on_hover_text("AI 设置")
                    .clicked()
                {
                    chat.settings();
                }
                if chat.active != id {
                    chat.error.clear();
                    chat.persist();
                }
            });
        });
        chat.local_controls(ui, locked);
        let empty = chat.current().turns.is_empty();
        let height = ui.available_height();
        if empty && height > 325. {
            ui.add_space(((height - 340.) * 0.23).clamp(5., 54.));
            ui.vertical_centered(|ui| {
                ui.label(
                    R::new("有什么我能帮你的吗？")
                        .size((width / 11.).clamp(13., 20.))
                        .strong(),
                );
            });
            ui.add_space(5.);
        }
        let space =
            (ui.available_height() - if chat.error.is_empty() { 183. } else { 208. }).max(26.);
        let mut retry = None;
        let mut suggestion = None;
        let active = chat.active;
        let session = chat.current();
        let log = e::ScrollArea::vertical()
            .id_salt(("agent-log", active))
            .max_height(space)
            .auto_shrink([false, false])
            .stick_to_bottom(true);
        log.show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.visuals_mut().weak_text_alpha = 0.77;
            if session.turns.is_empty() {
                let options = if session.work {
                    [
                        "给开场加一句幽默的旁白",
                        "把对白改得更口语化",
                        "为这一幕起个新标题",
                        "在结尾加一个反转",
                    ]
                } else {
                    [
                        "概括这一幕的剧情",
                        "哪些对白可以再精简？",
                        "帮我想三个搞笑的转折",
                        "这段适合怎么运镜？",
                    ]
                };
                let count = (((space - 10.) / 34.).floor() as usize).clamp(1, 4);
                ui.add_space((space - 10. - count as f32 * 34.).max(0.));
                for text in options.iter().take(count) {
                    if ui
                        .add(
                            e::Button::new(*text)
                                .truncate()
                                .corner_radius(10.)
                                .min_size(vec2(0., 29.))
                                .fill(appearance::CHROME)
                                .stroke(Stroke::new(1., C::from_rgb(67, 73, 84))),
                        )
                        .clicked()
                    {
                        suggestion = Some(text.to_string());
                    }
                }
            }
            let turn_count = session.turns.len();
            for (i, t) in session.turns.iter_mut().enumerate() {
                let pending = busy && i + 1 == turn_count;
                ui.add_space(6.);
                e::Frame::new()
                    .fill(C::from_rgb(43, 66, 94))
                    .corner_radius(9.)
                    .inner_margin(9.)
                    .show(ui, |ui| {
                        ui.add(e::Label::new(&t.task).wrap().selectable(true));
                    });
                for (j, r) in t.replies.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.colored_label(LILAC, "助手");
                        ui.add(e::Label::new(R::new(&r.title).small().weak()).truncate());
                    });
                    if !r.thinking.is_empty() {
                        let live = pending && r.answer.is_empty() && r.tools.is_empty();
                        e::CollapsingHeader::new(format!(
                            "思考过程 · {} 字",
                            r.thinking.chars().count()
                        ))
                        .id_salt((active, i, j, live))
                        .default_open(live)
                        .show(ui, |ui| {
                            ui.add(
                                e::Label::new(R::new(&r.thinking).weak().small())
                                    .wrap()
                                    .selectable(true),
                            );
                        });
                    }
                    if !r.tools.is_empty() {
                        e::CollapsingHeader::new(format!("工具记录 · {}", r.tools.len()))
                            .id_salt(("tools", active, i, j))
                            .show(ui, |ui| {
                                for line in &r.tools {
                                    ui.label(line);
                                }
                            });
                    }
                    if !r.answer.is_empty() {
                        answer(ui, &r.answer);
                    }
                    r.question_ui(ui);
                }
                if pending {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.weak("正在处理…");
                    });
                }
                if !t.note.is_empty() {
                    ui.colored_label(if t.failed { C::LIGHT_RED } else { MINT }, &t.note);
                }
                if t.failed && !busy && ui.small_button("重新编辑").clicked() {
                    retry = Some(t.task.clone());
                }
                ui.separator();
            }
        });
        let id = ui.make_persistent_id(("agent-draft", active));
        if let Some(text) = suggestion.or(retry) {
            let draft = &mut chat.current().draft;
            if !draft.is_empty() {
                draft.push('\n');
            }
            draft.push_str(&text);
            ui.memory_mut(|m| m.request_focus(id));
        }
        if !chat.error.is_empty() {
            ui.add(e::Label::new(R::new(&chat.error).color(C::LIGHT_RED)).truncate())
                .on_hover_text(&chat.error);
        }
        let mut send = ui.memory(|m| m.has_focus(id))
            && ui.input_mut(|i| {
                i.modifiers.is_none() && i.consume_key(e::Modifiers::NONE, e::Key::Enter)
            });
        let work = chat.current().work;
        let current = if self.targets.is_empty() {
            format!("当前场景 · {}", st(self.doc.scene(), "title"))
        } else {
            format!("已选 {} 个场景", self.targets.len())
        };
        ui.add_enabled_ui(!locked, |ui| {
            ui.menu_button(if chat.current().attach_frame{"已附当前帧 · 本次发送"}else{"＋ 引用"}, |ui| {
                ui.checkbox(&mut chat.current().attach_frame,"本次向模型发送当前帧").on_hover_text("仅当前场景，按发送时的播放头合成，不含未应用的草稿。需支持图片的模型，可能额外计费。图片不写入对话历史。");
                ui.separator();
                for (label, text) in super::assist::references(&self.doc, self.time) {
                    if ui.button(label).on_hover_text(&text).clicked() {
                        let draft = &mut chat.current().draft;
                        if !draft.is_empty() {
                            draft.push(' ');
                        }
                        draft.push_str(&text);
                        draft.push(' ');
                        ui.close();
                        ui.memory_mut(|m| m.request_focus(id));
                    }
                }
            });
        });
        let focused = ui.memory(|m| m.has_focus(id));
        e::Frame::new()
            .fill(C::from_rgb(29, 32, 38))
            .corner_radius(16.)
            .inner_margin(10.)
            .stroke(Stroke::new(
                1.,
                if focused {
                    appearance::ACCENT
                } else {
                    C::from_rgb(77, 92, 114)
                },
            ))
            .show(ui, |ui| {
                let w = ui.available_width();
                e::ScrollArea::vertical()
                    .id_salt(("draft-scroll", active))
                    .max_height(44.)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add(
                            e::TextEdit::multiline(&mut chat.current().draft)
                                .id(id)
                                .frame(e::Frame::NONE)
                                .desired_width(ui.available_width())
                                .desired_rows(2)
                                .hint_text(if work {
                                    "描述要修改的内容…"
                                } else {
                                    "聊聊剧情、角色或分镜…"
                                }),
                        )
                        .on_hover_text("Enter 发送 · Shift+Enter 换行");
                    });
                ui.horizontal(|ui| {
                    ui.spacing_mut().combo_width = 20.;
                    ui.spacing_mut().item_spacing.x = 5.;
                    let permission_width = 78.;
                    let reserved = permission_width + 29. + 15.;
                    let model_width = (w - reserved - 95.).clamp(0., 92.);
                    e::ComboBox::from_id_salt("agent-targets")
                        .width((w - reserved - model_width).max(30.))
                        .truncate()
                        .selected_text(&current)
                        .show_ui(ui, |ui| {
                            ui.set_max_width(260.);
                            ui.add_enabled_ui(!locked, |ui| {
                                if ui.button("仅当前场景").clicked() {
                                    self.targets.clear();
                                    ui.close();
                                }
                                for ep in arr(&self.doc.p, "episodes") {
                                    for scene in arr(ep, "scenes") {
                                        let key = st(scene, "id");
                                        let mut on = self.targets.contains(key);
                                        if ui
                                            .add_enabled(
                                                on || self.targets.len() < 8,
                                                e::Checkbox::new(&mut on, st(scene, "title")),
                                            )
                                            .changed()
                                        {
                                            if on {
                                                self.targets.insert(key.to_owned());
                                            } else {
                                                self.targets.remove(key);
                                            }
                                        }
                                    }
                                }
                            });
                        })
                        .response
                        .on_hover_text(current);
                    ui.add_enabled_ui(!locked, |ui| {
                        let permission = &mut chat.current().work;
                        e::ComboBox::from_id_salt("agent-permission")
                            .width(permission_width)
                            .selected_text(if *permission { "可编辑" } else { "只读" })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(permission, false, "只读")
                                    .on_hover_text("仅讨论和提供建议，不修改工程");
                                ui.selectable_value(permission, true, "可编辑")
                                    .on_hover_text("允许自动应用场景修改，可用 Ctrl+Z 撤销");
                            })
                            .response
                            .on_hover_text("当前对话的工程编辑权限");
                    });
                    ui.with_layout(e::Layout::right_to_left(e::Align::Center), |ui| {
                        let enabled = busy || (!locked && !chat.current().draft.trim().is_empty());
                        let (rect, response) =
                            ui.allocate_exact_size(vec2(29., 29.), Sense::click());
                        let c = rect.center();
                        let painter = ui.painter();
                        painter.circle_filled(
                            c,
                            14.,
                            if enabled {
                                appearance::ACCENT
                            } else {
                                C::from_rgb(61, 69, 81)
                            },
                        );
                        let line = Stroke::new(1.8, if enabled { INK } else { appearance::MUTED });
                        if busy {
                            painter.rect_filled(Rect::from_center_size(c, vec2(10., 10.)), 2., INK);
                        } else {
                            painter.line_segment([c + vec2(0., 6.), c - vec2(0., 6.)], line);
                            painter.add(e::Shape::line(
                                vec![c + vec2(-5., -1.), c - vec2(0., 6.), c + vec2(5., -1.)],
                                line,
                            ));
                        }
                        if response
                            .on_hover_text(if busy { "停止" } else { "发送 · Enter" })
                            .clicked()
                            && enabled
                        {
                            if busy {
                                chat.failed("已停止，未提交本轮修改".into());
                            } else {
                                send = true;
                            }
                        }
                        if ui.available_width() > 32.
                            && ui
                                .add_enabled(
                                    !locked,
                                    e::Button::new(R::new(&chat.cfg.model).small())
                                        .truncate()
                                        .frame(false),
                                )
                                .on_hover_text(format!("{} · AI 设置", chat.cfg.model))
                                .clicked()
                        {
                            chat.settings();
                        }
                    });
                });
            });
        ui.add(e::Label::new(R::new(if work{"修改自动应用 · Ctrl+Z 撤销 · 可能计费"}else{"只读对话 · 发送场景与上下文 · 可能计费"}).small().weak()).truncate()).on_hover_text("将发送所选场景和相关对话，可能产生费用。对话仅在当前工程窗口保留。Enter 发送，Shift+Enter 换行。");
        if send && !locked && !chat.current().draft.trim().is_empty() {
            chat.error.clear();
            if let Err(e) = chat.send(&self.doc, &self.targets, self.time, self.setup) {
                chat.error = e.to_string();
                self.notices.error(&chat.error);
            }
            ui.ctx().request_repaint();
        }
    }
}

// Lightweight Markdown for streamed answers. Never load remote resources.
fn answer(ui: &mut Ui, text: &str) {
    let mut job = e::text::LayoutJob::default();
    let mut code = false;
    for line in text.lines() {
        if line.starts_with("```") {
            code = !code;
            continue;
        }
        let heading =
            !code && line.starts_with('#') && line.trim_start_matches('#').starts_with(' ');
        let line = if heading {
            line.trim_start_matches('#').trim_start()
        } else {
            line
        };
        if !job.text.is_empty() {
            job.append("\n", 0., Default::default())
        }
        for (i, span) in line.split("**").enumerate() {
            let mut style = e::TextFormat::simple(
                e::FontId::proportional(if heading { 16. } else { 14. }),
                if heading || i % 2 == 1 {
                    MINT
                } else {
                    C::from_gray(225)
                },
            );
            if code {
                style.font_id = e::FontId::monospace(13.);
                style.background = INK
            }
            job.append(span, 0., style);
        }
    }
    ui.add(e::Label::new(job).wrap().selectable(true));
}

#[test]
fn agent_content_keeps_the_dragged_inspector_width() {
    let long = "W".repeat(1024);
    let mut app = Studio {
        chat: Chat {
            sessions: vec![Session {
                turns: vec![Turn {
                    task: long.clone(),
                    replies: vec![Row {
                        answer: long.clone(),
                        ..Default::default()
                    }],
                    note: String::new(),
                    failed: false,
                }],
                draft: long,
                ..Default::default()
            }],
            ..Default::default()
        },
        ..Default::default()
    };
    let ctx = e::Context::default();
    appearance::install(&ctx);
    let mut divider = Pos2::ZERO;
    let change = vec2(-100., 0.);
    for frame in 0..40 {
        app.workspace.request(if (5..39).contains(&frame) {
            PanelId::Agent
        } else {
            PanelId::Properties
        });
        app.workspace.update();
        let pointer_button = |pos, pressed| e::Event::PointerButton {
            pos,
            button: e::PointerButton::Primary,
            pressed,
            modifiers: e::Modifiers::NONE,
        };
        let input = e::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 620.))),
            events: match frame {
                1 => vec![e::Event::PointerMoved(divider)],
                2 => vec![pointer_button(divider, true)],
                3 => vec![e::Event::PointerMoved(divider + change)],
                4 => vec![pointer_button(divider + change, false)],
                _ => vec![],
            },
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            let bounds = ui.available_rect_before_wrap();
            app.draw_dock(ui, workspace_layout::DockSide::Right, 600.)
                .unwrap();
            let edge = ui.available_rect_before_wrap().right();
            if frame == 0 {
                divider = pos2(edge, bounds.center().y);
            }
            let inspector_width = bounds.right() - edge;
            let expected = INSPECTOR_DEFAULT + if frame >= 3 { 100. } else { 0. };
            assert!(
                (inspector_width - expected).abs() <= 1.,
                "frame {frame}: {inspector_width}"
            );
        })
        .drop_without_applying_deltas();
    }
}

#[test]
fn accepted_chat_edit_is_undoable() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("chat.aaproj");
    std::fs::write(&path, include_bytes!("../../../../examples/stage.aaproj"))?;
    let mut doc = Document::open(&path)?;
    let path = doc.path.clone();
    let before = doc.scene().clone();
    let mut after = before.clone();
    after["title"] = json!("修改后的标题");
    let key = id(&before)?.to_owned();
    let mut chat = Chat {
        sessions: vec![Session::default()],
        ..Default::default()
    };
    chat.current().turns.push(Turn {
        task: "改标题".into(),
        replies: vec![Row {
            id: key.clone(),
            ..Default::default()
        }],
        note: String::new(),
        failed: false,
    });
    let blocked = Reply {
        history: vec![],
        change: Some((before.clone(), after.clone())),
    };
    chat.finish(Proposal::prepare(path.clone(), vec![blocked]), &mut doc)?;
    assert_eq!(doc.scene(), &before);
    assert!(chat.current().histories.is_empty());
    chat.current().work = true;
    let result = Reply {
        history: vec![json!({"role":"assistant","reasoning_content":"mock","content":"ok"})],
        change: Some((before.clone(), after.clone())),
    };
    let prepare = || {
        Proposal::prepare(
            path.clone(),
            vec![Reply {
                history: vec![],
                change: Some((before.clone(), after.clone())),
            }],
        )
    };
    chat.finish(prepare(), &mut doc)?;
    chat.failed("放弃".into());
    assert!(chat.confirm(&mut doc).is_err());
    assert_eq!(doc.scene(), &before);
    chat.finish(prepare(), &mut doc)?;
    let original = doc.p.clone();
    doc.p["episodes"][doc.ep]["scenes"][doc.sc]["title"] = json!("手动编辑");
    assert!(chat.confirm(&mut doc).is_err());
    assert_eq!(doc.scene()["title"], "手动编辑");
    doc.p = original;
    chat.finish(Proposal::prepare(path.clone(), vec![result]), &mut doc)?;
    assert!(chat.busy());
    assert_eq!(doc.scene(), &before);
    assert!(chat.current().histories.is_empty());
    assert_eq!(chat.confirm(&mut doc)?, 1);
    assert!(!chat.busy());
    assert_eq!(doc.scene(), &after);
    assert_eq!(
        chat.current().histories[&key][0]["reasoning_content"],
        "mock"
    );
    doc.history(false)?;
    assert_eq!(doc.scene(), &before);
    Ok(())
}
