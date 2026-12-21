//! Background transport for the deterministic SP03 workflow engine.
//!
//! The engine in `screenplay-core` chooses phases, builds the bounded prompt
//! and validates JSON. This module only performs one DLL request at a time on
//! a worker thread, performs bounded format-repair retries, and carries the
//! final validated result back to the UI. Applying and saving remain UI-thread
//! transactions so a failed save never leaves a half-committed document.

use aa_agent_api::{AgentEvent, DeltaChannel, ServerUsage, client};
use eframe::egui as e;
use screenplay_core::document::Aascript;
use screenplay_core::workflow::{
    self as wf, MAX_FORMAT_ATTEMPTS, RepairHint, ValidatedOutput, WorkflowCall, WorkflowSources,
    parse_and_validate_for_call,
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Debug)]
pub enum WorkflowOutcome {
    Success {
        output: ValidatedOutput,
        usages: Vec<Option<ServerUsage>>,
        format_attempts: u32,
    },
    Failed {
        message: String,
        usages: Vec<Option<ServerUsage>>,
    },
    Cancelled {
        usages: Vec<Option<ServerUsage>>,
    },
}

impl WorkflowOutcome {
    pub fn usages(&self) -> &[Option<ServerUsage>] {
        match self {
            Self::Success { usages, .. }
            | Self::Failed { usages, .. }
            | Self::Cancelled { usages } => usages,
        }
    }

}

pub struct WorkflowCompletion {
    pub key: String,
    pub call: WorkflowCall,
    pub sources: WorkflowSources,
    pub outcome: WorkflowOutcome,
    pub discard: bool,
}

struct Finished {
    job_id: u64,
    outcome: WorkflowOutcome,
}

struct ActiveJob {
    job_id: u64,
    key: String,
    call: WorkflowCall,
    sources: WorkflowSources,
    fallback: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
    request_id: Arc<Mutex<String>>,
    discard: bool,
    stopping: bool,
}

pub struct WorkflowStore {
    sender: Sender<Finished>,
    receiver: Receiver<Finished>,
    context: e::Context,
    active: Option<ActiveJob>,
    current_key: String,
    next_job: u64,
}

impl WorkflowStore {
    pub fn new(context: e::Context) -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            sender,
            receiver,
            context,
            active: None,
            current_key: String::new(),
            next_job: 1,
        }
    }

    pub fn set_current_key(&mut self, key: &str) {
        self.current_key = key.to_owned();
    }

    pub fn current_key(&self) -> &str {
        &self.current_key
    }

    pub fn has_active(&self) -> bool {
        self.active.is_some()
    }

    pub fn stopping(&self) -> bool {
        self.active.as_ref().is_some_and(|active| active.stopping)
    }

    /// Start exactly one model stage. The caller has already applied the
    /// scheduling transition and persisted the in-flight marker.
    pub fn start(
        &mut self,
        document: &Aascript,
        sources: &WorkflowSources,
        call: WorkflowCall,
    ) -> Result<(), String> {
        if self.active.is_some() {
            return Err("当前工作流已有请求在运行".into());
        }
        let job_id = self.next_job;
        self.next_job = self.next_job.saturating_add(1);
        let fallback = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        let request_id = Arc::new(Mutex::new(call.request.request_id.clone()));
        let sender = self.sender.clone();
        let context = self.context.clone();
        let key = document.header().id.clone();
        let document = document.clone();
        let source_snapshot = sources.clone();
        let active_sources = sources.clone();
        let active_call = call.clone();
        let fallback_worker = fallback.clone();
        let finished_worker = finished.clone();
        let request_worker = request_id.clone();
        thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                worker_loop(
                    &call,
                    &document,
                    &source_snapshot,
                    fallback_worker,
                    request_worker,
                )
            }));
            let outcome = match result {
                Ok(outcome) => outcome,
                Err(_) => WorkflowOutcome::Failed {
                    message: "工作流工作线程异常终止".into(),
                    usages: Vec::new(),
                },
            };
            finished_worker.store(true, Ordering::SeqCst);
            let _ = sender.send(Finished { job_id, outcome });
            context.request_repaint();
        });
        self.active = Some(ActiveJob {
            job_id,
            key,
            call: active_call,
            sources: active_sources,
            fallback,
            finished,
            request_id,
            discard: false,
            stopping: false,
        });
        Ok(())
    }

    pub fn request_cancel(&mut self) -> bool {
        let Some(active) = self.active.as_mut() else {
            return false;
        };
        if active.stopping {
            return false;
        }
        active.stopping = true;
        active.discard = true;
        start_cancel_thread(
            active.fallback.clone(),
            active.finished.clone(),
            active.request_id.clone(),
        );
        self.context.request_repaint();
        true
    }

    /// Forget an active job after switching documents. The worker is
    /// cancelled, and any late result is ignored because its job id is no
    /// longer the active one.
    pub fn forget_active(&mut self) {
        let Some(active) = self.active.take() else {
            return;
        };
        active.fallback.store(true, Ordering::SeqCst);
        start_cancel_thread(
            active.fallback,
            active.finished,
            active.request_id,
        );
    }

    pub fn poll(&mut self) -> Vec<WorkflowCompletion> {
        let mut out = Vec::new();
        while let Ok(finished) = self.receiver.try_recv() {
            let Some(active) = self.active.as_ref() else {
                continue;
            };
            if active.job_id != finished.job_id {
                continue;
            }
            let active = self.active.take().expect("active checked");
            out.push(WorkflowCompletion {
                key: active.key,
                call: active.call,
                sources: active.sources,
                outcome: finished.outcome,
                discard: active.discard,
            });
        }
        out
    }
}

fn active_request_id(shared: &Arc<Mutex<String>>) -> String {
    shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

fn start_cancel_thread(
    fallback: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
    request_id: Arc<Mutex<String>>,
) {
    fallback.store(true, Ordering::SeqCst);
    thread::spawn(move || {
        let until = Instant::now() + Duration::from_secs(10);
        while !finished.load(Ordering::SeqCst) && Instant::now() < until {
            let id = active_request_id(&request_id);
            if !id.is_empty() {
                let _ = client::cancel(&id);
            }
            thread::sleep(Duration::from_millis(80));
        }
    });
}

#[derive(Clone, Debug)]
pub(crate) enum DllOutcome {
    Completed {
        raw: String,
        usage: Option<ServerUsage>,
    },
    Failed {
        message: String,
        usage: Option<ServerUsage>,
    },
    Cancelled {
        usage: Option<ServerUsage>,
    },
}

fn worker_loop(
    initial: &WorkflowCall,
    document: &Aascript,
    sources: &WorkflowSources,
    fallback: Arc<AtomicBool>,
    request_id: Arc<Mutex<String>>,
) -> WorkflowOutcome {
    worker_loop_with(
        initial,
        document,
        sources,
        fallback,
        request_id,
        |request, fallback| call_dll(request, fallback),
    )
}

fn worker_loop_with<F>(
    initial: &WorkflowCall,
    document: &Aascript,
    sources: &WorkflowSources,
    fallback: Arc<AtomicBool>,
    request_id: Arc<Mutex<String>>,
    mut call_model: F,
) -> WorkflowOutcome
where
    F: FnMut(&aa_agent_api::SingleStageRequest, &Arc<AtomicBool>) -> DllOutcome,
{
    let mut call = initial.clone();
    let mut usages = Vec::new();
    let mut format_attempts = 0u32;
    loop {
        if fallback.load(Ordering::SeqCst) {
            return WorkflowOutcome::Cancelled { usages };
        }
        {
            let mut current = request_id
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *current = call.request.request_id.clone();
        }
        let result = call_model(&call.request, &fallback);
        let usage = match &result {
            DllOutcome::Completed { usage, .. }
            | DllOutcome::Failed { usage, .. }
            | DllOutcome::Cancelled { usage } => usage.clone(),
        };
        usages.push(usage);
        if fallback.load(Ordering::SeqCst) {
            return WorkflowOutcome::Cancelled { usages };
        }
        match result {
            DllOutcome::Cancelled { .. } => {
                return WorkflowOutcome::Cancelled { usages };
            }
            DllOutcome::Failed { message, .. } => {
                return WorkflowOutcome::Failed { message, usages };
            }
            DllOutcome::Completed { raw, .. } => {
                match parse_and_validate_for_call(
                    &call,
                    &raw,
                    document,
                    sources,
                    call.request.output.max_chars,
                ) {
                    Ok(output) => {
                        return WorkflowOutcome::Success {
                            output,
                            usages,
                            format_attempts,
                        };
                    }
                    Err(error) => {
                        if format_attempts + 1 >= MAX_FORMAT_ATTEMPTS {
                            return WorkflowOutcome::Failed {
                                message: format!("模型输出不满足结构化契约：{error}"),
                                usages,
                            };
                        }
                        format_attempts += 1;
                        let repair = RepairHint::bounded(error.to_string(), raw);
                        match wf::build_repair_call(
                            &call,
                            document,
                            sources,
                            &repair,
                            format_attempts,
                        ) {
                            Ok(next) => {
                                call = next;
                            }
                            Err(repair_error) => {
                                return WorkflowOutcome::Failed {
                                    message: format!("无法生成修复请求：{repair_error}"),
                                    usages,
                                };
                            }
                        }
                    }
                }
            }
        }
    }
}

pub(crate) fn call_dll(
    request: &aa_agent_api::SingleStageRequest,
    fallback: &Arc<AtomicBool>,
) -> DllOutcome {
    let mut answer = String::new();
    let mut usage: Option<ServerUsage> = None;
    let mut saw_usage = false;
    let mut terminal: Option<DllTerminal> = None;
    let result = client::start(request, Some(fallback.clone()), |event| match event {
        AgentEvent::Started { .. } => {}
        AgentEvent::Delta { channel, text, .. } => {
            if channel == DeltaChannel::Answer {
                answer.push_str(&text);
            }
        }
        AgentEvent::Usage { usage: reported, .. } => {
            usage = reported;
            saw_usage = true;
        }
        AgentEvent::Finished { .. } => terminal = Some(DllTerminal::Finished),
        AgentEvent::Failed { message, .. } => terminal = Some(DllTerminal::Failed(message)),
        AgentEvent::Cancelled { .. } => terminal = Some(DllTerminal::Cancelled),
    });
    if fallback.load(Ordering::SeqCst) {
        return DllOutcome::Cancelled { usage: saw_usage.then_some(usage).flatten() };
    }
    match result {
        Err(error) if matches!(error, aa_agent_api::client::ClientError::Stopped) => {
            DllOutcome::Cancelled { usage: saw_usage.then_some(usage).flatten() }
        }
        Err(error) => DllOutcome::Failed {
            message: format!("Agent 请求失败：{error}"),
            usage: saw_usage.then_some(usage).flatten(),
        },
        Ok(()) => match terminal {
            Some(DllTerminal::Finished) => DllOutcome::Completed {
                raw: answer,
                usage: saw_usage.then_some(usage).flatten(),
            },
            Some(DllTerminal::Failed(message)) => DllOutcome::Failed {
                message,
                usage: saw_usage.then_some(usage).flatten(),
            },
            Some(DllTerminal::Cancelled) | None => DllOutcome::Cancelled {
                usage: saw_usage.then_some(usage).flatten(),
            },
        },
    }
}

enum DllTerminal {
    Finished,
    Failed(String),
    Cancelled,
}

#[cfg(test)]
mod tests {
    use super::*;
    use screenplay_core::workflow as wf;
    use screenplay_core::{Aascript, InputKind, TargetSpec};

    #[test]
    fn invalid_structured_output_gets_one_bounded_repair_request() {
        let sources = wf::WorkflowSources::default();
        let mut document = Aascript::new("格式修复测试", InputKind::Idea);
        document.header_mut().input.brief = "一个关于旧仓库的故事".into();
        document.header_mut().input.target = TargetSpec {
            episodes: Some(1),
            scenes: Some(1),
            ..Default::default()
        };
        let document = wf::start_workflow(&document, "repair-test", &sources).unwrap();
        let (document, call) = wf::schedule_next(&document, &sources).unwrap();
        let call = call.unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_worker = seen.clone();
        let request_id = Arc::new(Mutex::new(String::new()));
        let outcome = worker_loop_with(
            &call,
            &document,
            &sources,
            Arc::new(AtomicBool::new(false)),
            request_id.clone(),
            move |request, _| {
                let index = {
                    let mut seen = seen_worker.lock().unwrap();
                    seen.push(request.clone());
                    seen.len()
                };
                if index == 1 {
                    DllOutcome::Completed {
                        raw: "not-json".into(),
                        usage: None,
                    }
                } else {
                    DllOutcome::Completed {
                        raw: r#"{"version":1,"inputKind":"idea","summary":"修复后分析","coreConflict":"测试冲突","theme":"测试主题","targetEpisodes":1,"targetScenes":1,"constraints":[],"conflicts":[],"notes":"确定性测试"}"#.into(),
                        usage: Some(ServerUsage {
                            input: 9,
                            output: 4,
                            total: 13,
                            cached: None,
                        }),
                    }
                }
            },
        );
        let WorkflowOutcome::Success {
            usages,
            format_attempts,
            ..
        } = outcome
        else {
            panic!("修复后的分析应成功");
        };
        assert_eq!(format_attempts, 1);
        assert_eq!(usages.len(), 2);
        assert!(usages[0].is_none());
        assert!(usages[1].is_some());
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert_ne!(seen[0].request_id, seen[1].request_id);
        assert!(seen[1].request_id.ends_with("-repair1"));
        assert!(seen[0].structured.as_ref().unwrap().input.get("repair").is_none());
        assert!(seen[1].structured.as_ref().unwrap().input.get("repair").is_some());
        assert_eq!(*request_id.lock().unwrap(), seen[1].request_id);
    }
}
