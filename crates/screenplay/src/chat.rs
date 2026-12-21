use aa_agent_api::{
    AgentEvent, Capability, ContextScope, DeltaChannel, GenerationStage, ServerUsage,
    SingleStageRequest,
    client::{self, ClientError},
};
use eframe::egui as e;
use screenplay_core::agent::{ContextSummary, HistoryTurn};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

static REQUEST_COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn new_request_id() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    let counter = REQUEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("sp02-{}-{millis}-{counter}", std::process::id())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ContextPreference {
    #[default]
    Auto,
    Scene,
    Selection,
    None,
}

impl ContextPreference {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "自动",
            Self::Scene => "当前场次",
            Self::Selection => "选中文本",
            Self::None => "仅问题",
        }
    }

    pub fn resolve(self, has_scene: bool, has_selection: bool) -> ContextScope {
        match self {
            Self::Auto if has_selection => ContextScope::Selection,
            Self::Auto | Self::Scene if has_scene => ContextScope::CurrentScene,
            Self::Selection if has_selection => ContextScope::Selection,
            _ => ContextScope::None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextPin {
    pub scope: ContextScope,
    pub scene_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TurnStatus {
    #[default]
    Streaming,
    Finished,
    Failed,
    Cancelled,
}

impl TurnStatus {
    pub fn is_terminal(self) -> bool {
        !matches!(self, Self::Streaming)
    }
}

#[derive(Clone, Debug)]
pub struct ChatTurn {
    pub id: u64,
    pub question: String,
    pub answer: String,
    pub thinking: String,
    pub usage: Option<ServerUsage>,
    pub usage_seen: bool,
    pub status: TurnStatus,
    pub error: Option<String>,
    pub summary: Option<ContextSummary>,
    pub stage: GenerationStage,
    pub input_version: String,
}

impl ChatTurn {
    pub fn usage_label(&self) -> String {
        match &self.usage {
            Some(usage) => {
                let mut text = format!(
                    "用量：输入 {} · 输出 {} · 合计 {}",
                    usage.input, usage.output, usage.total
                );
                if let Some(cached) = usage.cached {
                    text.push_str(&format!(" · 缓存命中 {cached}"));
                }
                text
            }
            None if self.status.is_terminal() => "用量未知（服务端未上报）".into(),
            None => "等待服务端用量".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct UsageTotal {
    pub input: u64,
    pub output: u64,
    pub total: u64,
    pub cached: u64,
    pub cached_reports: u64,
    pub reported: usize,
    pub unknown: usize,
    pub streaming: usize,
}

impl UsageTotal {
    pub fn label(&self) -> String {
        if self.reported == 0 && self.unknown == 0 && self.streaming == 0 {
            return "暂无用量".into();
        }
        if self.reported == 0 {
            return if self.streaming > 0 && self.unknown == 0 {
                "等待服务端用量".into()
            } else {
                "用量未知".into()
            };
        }
        let mut text = format!("{} tokens", self.total);
        if self.unknown > 0 || self.streaming > 0 {
            text.push_str("（部分）");
        }
        if self.cached_reports > 0 {
            text.push_str(&format!(" · 缓存命中 {}", self.cached));
        }
        text
    }
}

#[derive(Clone, Debug, Default)]
pub struct ChatSession {
    pub turns: Vec<ChatTurn>,
    pub draft: String,
    pub preference: ContextPreference,
    pub stage: Option<GenerationStage>,
    pub notice: Option<String>,
}

impl ChatSession {
    pub fn stage(&self) -> GenerationStage {
        self.stage.unwrap_or(GenerationStage::Qa)
    }

    pub fn completed_history(&self) -> Vec<HistoryTurn> {
        self.turns
            .iter()
            .filter(|turn| turn.status == TurnStatus::Finished && !turn.answer.trim().is_empty())
            .map(|turn| HistoryTurn {
                question: turn.question.clone(),
                answer: turn.answer.clone(),
            })
            .collect()
    }

    pub fn usage_total(&self) -> UsageTotal {
        let mut total = UsageTotal::default();
        for turn in &self.turns {
            if turn.status == TurnStatus::Streaming {
                total.streaming += 1;
                continue;
            }
            match &turn.usage {
                Some(usage) if turn.usage_seen => {
                    total.input = total.input.saturating_add(usage.input);
                    total.output = total.output.saturating_add(usage.output);
                    total.total = total.total.saturating_add(usage.total);
                    if let Some(cached) = usage.cached {
                        total.cached = total.cached.saturating_add(cached);
                        total.cached_reports += 1;
                    }
                    total.reported += 1;
                }
                _ => total.unknown += 1,
            }
        }
        total
    }
}

#[derive(Clone, Debug)]
pub struct ActiveInfo {
    pub pin: ContextPin,
    pub input_version: String,
    pub doc_epoch: u64,
}

enum Update {
    Capability(Result<Capability, ClientError>),
    Event {
        request_id: String,
        event: AgentEvent,
    },
    Transport {
        request_id: String,
        error: ClientError,
    },
}

struct AgentService {
    sender: Sender<Update>,
    receiver: Receiver<Update>,
    context: e::Context,
    spawn_io: bool,
}

impl AgentService {
    fn new(context: e::Context) -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            sender,
            receiver,
            context,
            spawn_io: true,
        }
    }

    #[cfg(test)]
    fn inert(context: e::Context) -> Self {
        let mut service = Self::new(context);
        service.spawn_io = false;
        service
    }

    fn probe(&self) {
        if !self.spawn_io {
            return;
        }
        let sender = self.sender.clone();
        let context = self.context.clone();
        thread::spawn(move || {
            let result = client::probe();
            let _ = sender.send(Update::Capability(result));
            context.request_repaint();
        });
    }

    fn start(&self, request: SingleStageRequest, fallback: Arc<AtomicBool>) {
        if !self.spawn_io {
            return;
        }
        let sender = self.sender.clone();
        let context = self.context.clone();
        thread::spawn(move || {
            let result = client::start(&request, Some(fallback), |event| {
                let _ = sender.send(Update::Event {
                    request_id: request.request_id.clone(),
                    event,
                });
                context.request_repaint();
            });
            if let Err(error) = result {
                let _ = sender.send(Update::Transport {
                    request_id: request.request_id,
                    error,
                });
                context.request_repaint();
            }
        });
    }

    fn cancel(&self, request_id: String, fallback: Arc<AtomicBool>) {
        if !self.spawn_io {
            return;
        }
        let sender = self.sender.clone();
        let context = self.context.clone();
        thread::spawn(move || {
            if let Err(error) = client::cancel(&request_id) {
                fallback.store(true, Ordering::SeqCst);
                let _ = sender.send(Update::Transport { request_id, error });
                context.request_repaint();
            }
        });
    }

    fn try_recv(&mut self) -> Option<Update> {
        self.receiver.try_recv().ok()
    }
}

struct Pending {
    key: String,
    turn_id: u64,
    request_id: String,
    input_version: String,
    pin: ContextPin,
    fallback: Arc<AtomicBool>,
    stopping: bool,
    doc_epoch: u64,
}

pub struct ChatStore {
    agent: AgentService,
    sessions: HashMap<String, ChatSession>,
    pending: HashMap<String, Pending>,
    current: String,
    next_turn: u64,
    capability: Option<Result<Capability, ClientError>>,
    probing: bool,
}

impl ChatStore {
    pub fn new(context: e::Context) -> Self {
        let agent = AgentService::new(context);
        agent.probe();
        Self {
            agent,
            sessions: HashMap::from([(String::new(), ChatSession::default())]),
            pending: HashMap::new(),
            current: String::new(),
            next_turn: 1,
            capability: None,
            probing: true,
        }
    }

    #[cfg(test)]
    fn test_store() -> Self {
        let agent = AgentService::inert(e::Context::default());
        Self {
            agent,
            sessions: HashMap::from([(String::new(), ChatSession::default())]),
            pending: HashMap::new(),
            current: String::new(),
            next_turn: 1,
            capability: None,
            probing: false,
        }
    }

    pub fn current_key(&self) -> &str {
        &self.current
    }

    pub fn current(&self) -> &ChatSession {
        self.sessions
            .get(&self.current)
            .expect("current chat session is initialized")
    }

    pub fn current_mut(&mut self) -> &mut ChatSession {
        self.current_session_mut()
    }

    fn current_session_mut(&mut self) -> &mut ChatSession {
        self.sessions.entry(self.current.clone()).or_default()
    }

    pub fn capability(&self) -> Option<&Result<Capability, ClientError>> {
        self.capability.as_ref()
    }

    pub fn probing(&self) -> bool {
        self.probing
    }

    pub fn usable_capability(&self) -> Option<&Capability> {
        match self.capability.as_ref() {
            Some(Ok(capability)) if capability.configured => Some(capability),
            _ => None,
        }
    }

    pub fn reload(&mut self, context: &e::Context) {
        self.probing = true;
        self.capability = None;
        self.agent.context = context.clone();
        self.agent.probe();
    }

    pub fn switch(&mut self, key: &str, context: &e::Context) {
        if self.current == key {
            return;
        }
        self.cancel_all("已切换文档，回复已取消");
        self.current = key.to_owned();
        self.current_session_mut();
        context.request_repaint();
    }

    pub fn poll(&mut self) {
        while let Some(update) = self.agent.try_recv() {
            self.apply(update);
        }
    }

    pub fn active_info(&self) -> Option<ActiveInfo> {
        self.pending
            .values()
            .find(|pending| pending.key == self.current)
            .map(|pending| ActiveInfo {
                pin: pending.pin.clone(),
                input_version: pending.input_version.clone(),
                doc_epoch: pending.doc_epoch,
            })
    }

    pub fn request_stop(&mut self, context: &e::Context) -> bool {
        let Some(pending) = self
            .pending
            .values_mut()
            .find(|pending| pending.key == self.current)
        else {
            return false;
        };
        if pending.stopping {
            return false;
        }
        pending.stopping = true;
        let request_id = pending.request_id.clone();
        let fallback = pending.fallback.clone();
        context.request_repaint();
        self.agent.cancel(request_id, fallback);
        true
    }

    pub fn invalidate_active(&mut self, reason: &str, context: &e::Context) -> bool {
        let Some(pending) = self
            .pending
            .values()
            .find(|pending| pending.key == self.current)
            .map(|pending| pending.request_id.clone())
        else {
            return false;
        };
        let Some(pending) = self.pending.remove(&pending) else {
            return false;
        };
        self.mark_cancelled(&pending, reason);
        self.agent.cancel(pending.request_id, pending.fallback);
        context.request_repaint();
        true
    }

    fn cancel_all(&mut self, reason: &str) {
        let pending = self
            .pending
            .drain()
            .map(|(_, pending)| pending)
            .collect::<Vec<_>>();
        for pending in pending {
            self.mark_cancelled(&pending, reason);
            self.agent
                .cancel(pending.request_id.clone(), pending.fallback.clone());
        }
    }

    fn mark_cancelled(&mut self, pending: &Pending, reason: &str) {
        if let Some(turn) = self.sessions.get_mut(&pending.key).and_then(|session| {
            session
                .turns
                .iter_mut()
                .find(|turn| turn.id == pending.turn_id)
        }) {
            turn.status = TurnStatus::Cancelled;
            turn.error = Some(reason.to_owned());
        }
    }

    pub fn start_request(
        &mut self,
        request: SingleStageRequest,
        summary: ContextSummary,
        pin: ContextPin,
        doc_epoch: u64,
        retry: Option<u64>,
    ) -> Result<(), String> {
        if self
            .pending
            .values()
            .any(|pending| pending.key == self.current)
        {
            return Err("当前回复仍在生成，请先停止或等待完成".into());
        }
        let key = self.current.clone();
        let question = request.question.clone();
        let input_version = request.input_version.clone();
        let stage = request.stage;
        let (turn_id, clear_draft) = if let Some(id) = retry {
            let session = self
                .sessions
                .get_mut(&key)
                .ok_or_else(|| "找不到当前会话".to_owned())?;
            let turn = session
                .turns
                .iter_mut()
                .find(|turn| turn.id == id)
                .ok_or_else(|| "找不到要重试的回复".to_owned())?;
            if !turn.status.is_terminal() {
                return Err("该回复仍在生成".into());
            }
            turn.question = question;
            turn.answer.clear();
            turn.thinking.clear();
            turn.usage = None;
            turn.usage_seen = false;
            turn.status = TurnStatus::Streaming;
            turn.error = None;
            turn.summary = Some(summary);
            turn.stage = stage;
            turn.input_version = input_version.clone();
            (id, false)
        } else {
            let id = self.next_turn;
            self.next_turn += 1;
            let session = self.current_session_mut();
            session.turns.push(ChatTurn {
                id,
                question,
                answer: String::new(),
                thinking: String::new(),
                usage: None,
                usage_seen: false,
                status: TurnStatus::Streaming,
                error: None,
                summary: Some(summary),
                stage,
                input_version: input_version.clone(),
            });
            (id, true)
        };
        if clear_draft {
            self.current_mut().draft.clear();
        }
        let request_id = request.request_id.clone();
        let fallback = Arc::new(AtomicBool::new(false));
        self.pending.insert(
            request_id.clone(),
            Pending {
                key,
                turn_id,
                request_id: request_id.clone(),
                input_version,
                pin,
                fallback: fallback.clone(),
                stopping: false,
                doc_epoch,
            },
        );
        self.agent.start(request, fallback);
        Ok(())
    }

    fn apply(&mut self, update: Update) {
        match update {
            Update::Capability(result) => {
                self.probing = false;
                self.capability = Some(result);
            }
            Update::Event { request_id, event } => {
                let Some(pending) = self.pending.get(&request_id) else {
                    return;
                };
                let key = pending.key.clone();
                let turn_id = pending.turn_id;
                let terminal = event.is_terminal();
                if let Some(turn) = self
                    .sessions
                    .get_mut(&key)
                    .and_then(|session| session.turns.iter_mut().find(|turn| turn.id == turn_id))
                {
                    match event {
                        AgentEvent::Started { .. } => {}
                        AgentEvent::Delta { channel, text, .. } => match channel {
                            DeltaChannel::Answer => turn.answer.push_str(&text),
                            DeltaChannel::Thinking => turn.thinking.push_str(&text),
                        },
                        AgentEvent::Usage { usage, .. } => {
                            turn.usage = usage;
                            turn.usage_seen = true;
                        }
                        AgentEvent::Finished { .. } => {
                            turn.status = TurnStatus::Finished;
                            turn.error = None;
                        }
                        AgentEvent::Failed { message, .. } => {
                            turn.status = TurnStatus::Failed;
                            turn.error = Some(message);
                        }
                        AgentEvent::Cancelled { .. } => {
                            turn.status = TurnStatus::Cancelled;
                            turn.error = None;
                        }
                    }
                }
                if terminal {
                    self.pending.remove(&request_id);
                }
            }
            Update::Transport { request_id, error } => {
                let Some(pending) = self.pending.remove(&request_id) else {
                    return;
                };
                let fallback = pending.fallback.load(Ordering::SeqCst);
                if let Some(turn) = self.sessions.get_mut(&pending.key).and_then(|session| {
                    session
                        .turns
                        .iter_mut()
                        .find(|turn| turn.id == pending.turn_id)
                }) {
                    if fallback || matches!(error, ClientError::Stopped) {
                        turn.status = TurnStatus::Cancelled;
                        turn.error = Some("已停止生成".into());
                    } else {
                        turn.status = TurnStatus::Failed;
                        turn.error = Some(error.to_string());
                    }
                }
            }
        }
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    pub fn stopping(&self) -> bool {
        self.pending
            .values()
            .any(|pending| pending.key == self.current && pending.stopping)
    }

    #[cfg(test)]
    fn install_pending(&mut self, request_id: &str, key: &str, turn_id: u64) {
        self.pending.insert(
            request_id.to_owned(),
            Pending {
                key: key.to_owned(),
                turn_id,
                request_id: request_id.to_owned(),
                input_version: "v".into(),
                pin: ContextPin {
                    scope: ContextScope::None,
                    scene_id: None,
                },
                fallback: Arc::new(AtomicBool::new(false)),
                stopping: false,
                doc_epoch: 0,
            },
        );
    }

    #[cfg(test)]
    fn transport_for_test(&mut self, request_id: &str, error: ClientError) {
        self.apply(Update::Transport {
            request_id: request_id.to_owned(),
            error,
        });
    }

    #[cfg(test)]
    fn event_for_test(&mut self, request_id: &str, event: AgentEvent) {
        self.apply(Update::Event {
            request_id: request_id.to_owned(),
            event,
        });
    }

    #[cfg(test)]
    fn add_turn(&mut self, key: &str, question: &str, answer: &str, status: TurnStatus) -> u64 {
        let id = self.next_turn;
        self.next_turn += 1;
        self.sessions
            .entry(key.to_owned())
            .or_default()
            .turns
            .push(ChatTurn {
                id,
                question: question.into(),
                answer: answer.into(),
                thinking: String::new(),
                usage: None,
                usage_seen: false,
                status,
                error: None,
                summary: None,
                stage: GenerationStage::Qa,
                input_version: "v".into(),
            });
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completed_history_skips_failed_and_streaming_turns() {
        let mut store = ChatStore::test_store();
        store.add_turn("", "q1", "a1", TurnStatus::Finished);
        store.add_turn("", "q2", "a2", TurnStatus::Failed);
        store.add_turn("", "q3", "a3", TurnStatus::Streaming);
        store.add_turn("", "q4", "a4", TurnStatus::Finished);
        let history = store.current().completed_history();
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].question, "q1");
        assert_eq!(history[1].answer, "a4");
    }

    #[test]
    fn usage_reports_replace_and_total_once() {
        let mut store = ChatStore::test_store();
        let id = store.add_turn("", "q", "", TurnStatus::Streaming);
        store.install_pending("r", "", id);
        store.event_for_test(
            "r",
            AgentEvent::Usage {
                request_id: "r".into(),
                usage: Some(ServerUsage {
                    input: 10,
                    output: 2,
                    total: 12,
                    cached: Some(1),
                }),
            },
        );
        store.event_for_test(
            "r",
            AgentEvent::Usage {
                request_id: "r".into(),
                usage: Some(ServerUsage {
                    input: 20,
                    output: 4,
                    total: 24,
                    cached: None,
                }),
            },
        );
        store.event_for_test(
            "r",
            AgentEvent::Finished {
                request_id: "r".into(),
            },
        );
        let turn = &store.current().turns[0];
        assert_eq!(turn.usage.as_ref().unwrap().total, 24);
        assert_eq!(turn.status, TurnStatus::Finished);
        let total = store.current().usage_total();
        assert_eq!(total.total, 24);
        assert_eq!(total.reported, 1);
        assert_eq!(total.unknown, 0);
        assert!(!store.has_pending());
    }

    #[test]
    fn late_events_after_switch_are_not_displayed() {
        let mut store = ChatStore::test_store();
        let old = store.add_turn("", "旧问题", "", TurnStatus::Streaming);
        store.install_pending("old-request", "", old);
        store.switch("doc-b", &e::Context::default());
        assert_eq!(store.current_key(), "doc-b");
        assert!(!store.has_pending());
        assert_eq!(store.sessions[""].turns[0].status, TurnStatus::Cancelled);
        store.event_for_test(
            "old-request",
            AgentEvent::Finished {
                request_id: "old-request".into(),
            },
        );
        assert_eq!(store.sessions[""].turns[0].status, TurnStatus::Cancelled);
        assert!(store.current().turns.is_empty());
        store.switch("", &e::Context::default());
        assert_eq!(store.sessions[""].turns[0].status, TurnStatus::Cancelled);
    }

    #[test]
    fn documents_keep_independent_sessions() {
        let mut store = ChatStore::test_store();
        store.add_turn("", "无文档问题", "答", TurnStatus::Finished);
        store.switch("doc-a", &e::Context::default());
        store.add_turn("doc-a", "A 问题", "A 答", TurnStatus::Finished);
        store.switch("doc-b", &e::Context::default());
        assert!(store.current().turns.is_empty());
        store.switch("doc-a", &e::Context::default());
        assert_eq!(store.current().turns.len(), 1);
        assert_eq!(store.current().turns[0].question, "A 问题");
        assert_eq!(store.current().draft, "");
        store.current_mut().draft = "A 草稿".into();
        store.switch("doc-b", &e::Context::default());
        store.switch("doc-a", &e::Context::default());
        assert_eq!(store.current().draft, "A 草稿");
    }

    #[test]
    fn retry_reuses_turn_and_discards_old_request_events() {
        let mut store = ChatStore::test_store();
        let pin = ContextPin {
            scope: ContextScope::None,
            scene_id: None,
        };
        let first = screenplay_core::build_request(
            None,
            "req-1",
            GenerationStage::Qa,
            ContextScope::None,
            None,
            None,
            &[],
            "原问题",
        )
        .unwrap();
        store
            .start_request(first.request, first.summary, pin.clone(), 0, None)
            .unwrap();
        let turn_id = store.current().turns[0].id;
        store.event_for_test(
            "req-1",
            AgentEvent::Cancelled {
                request_id: "req-1".into(),
            },
        );
        assert_eq!(store.current().turns[0].status, TurnStatus::Cancelled);
        let second = screenplay_core::build_request(
            None,
            "req-2",
            GenerationStage::Qa,
            ContextScope::None,
            None,
            None,
            &[],
            "原问题",
        )
        .unwrap();
        store
            .start_request(second.request, second.summary, pin, 0, Some(turn_id))
            .unwrap();
        assert_eq!(store.current().turns.len(), 1);
        assert_eq!(store.current().turns[0].id, turn_id);
        assert_eq!(store.current().turns[0].status, TurnStatus::Streaming);
        store.event_for_test(
            "req-1",
            AgentEvent::Finished {
                request_id: "req-1".into(),
            },
        );
        assert_eq!(store.current().turns[0].status, TurnStatus::Streaming);
        store.event_for_test(
            "req-2",
            AgentEvent::Finished {
                request_id: "req-2".into(),
            },
        );
        assert_eq!(store.current().turns[0].status, TurnStatus::Finished);
        assert_eq!(store.current().turns.len(), 1);
    }

    #[test]
    fn transport_failure_marks_only_matching_pending_turn() {
        let mut store = ChatStore::test_store();
        let id = store.add_turn("", "q", "partial", TurnStatus::Streaming);
        store.install_pending("r", "", id);
        store.transport_for_test("other", ClientError::Call("x".into()));
        assert_eq!(store.current().turns[0].status, TurnStatus::Streaming);
        store.transport_for_test("r", ClientError::Call("断开".into()));
        assert_eq!(store.current().turns[0].status, TurnStatus::Failed);
        assert_eq!(store.current().turns[0].error.as_deref(), Some("断开"));
        assert!(!store.has_pending());
    }

    #[test]
    fn context_resolution_prefers_selection_and_is_visible_choice() {
        assert_eq!(
            ContextPreference::Auto.resolve(true, true),
            ContextScope::Selection
        );
        assert_eq!(
            ContextPreference::Auto.resolve(true, false),
            ContextScope::CurrentScene
        );
        assert_eq!(
            ContextPreference::Auto.resolve(false, false),
            ContextScope::None
        );
        assert_eq!(
            ContextPreference::Scene.resolve(false, true),
            ContextScope::None
        );
        assert_eq!(
            ContextPreference::Selection.resolve(true, false),
            ContextScope::None
        );
        assert_eq!(UsageTotal::default().label(), "暂无用量");
    }
}
