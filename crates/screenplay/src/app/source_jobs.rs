//! Background jobs for SP05 local indexing and online material extraction.
//! Model calls happen only in the material job after explicit user consent.

use super::*;
use crate::index_store::{IndexStore, LocalBuildRequest, LocalBuildResult, LocalSearchHit};
use crate::workflow::{DllOutcome, call_dll};
use screenplay_core::source_index::chapter::CHUNK_SPEC_VERSION;
use super::source_summary_jobs::build_summary_tree;
use screenplay_core::source_index::retrieval::IndexedContext;
use screenplay_core::source_index::summary::{
    IndexStatus, MaterialTask, PortableIndex, TaskStatus, MATERIAL_PROMPT_VERSION,
};
use screenplay_core::workflow::material::{
    material_cache_key, material_request, parse_material_card,
};
use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, Sender},
};
use std::time::Instant;

pub(super) type CheckpointAck = Arc<(Mutex<bool>, Condvar)>;

fn new_ack() -> CheckpointAck {
    Arc::new((Mutex::new(false), Condvar::new()))
}

fn complete_ack(ack: &CheckpointAck) {
    let (lock, condvar) = &**ack;
    *lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
    condvar.notify_all();
}

pub(super) fn acknowledge_checkpoint(ack: &CheckpointAck) {
    complete_ack(ack);
}

fn wait_ack(ack: &CheckpointAck, cancel: &AtomicBool) -> bool {
    let (lock, condvar) = &**ack;
    let guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let _ = condvar.wait_timeout_while(guard, std::time::Duration::from_secs(20), |done| {
        !*done && !cancel.load(Ordering::SeqCst)
    });
    !cancel.load(Ordering::SeqCst)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum JobKind {
    LocalIndex,
    Materialize,
    LoadCache,
    VerifySource,
}

#[derive(Clone, Debug)]
pub(super) struct JobHandle {
    pub id: u64,
    pub kind: JobKind,
    pub document_id: String,
    pub cancel: Arc<AtomicBool>,
    pub request_id: Arc<Mutex<String>>,
    pub started: Instant,
}

pub(super) enum IndexJobEvent {
    Progress {
        job_id: u64,
        document_id: String,
        done: usize,
        total: usize,
        message: String,
    },
    LocalDone {
        job_id: u64,
        document_id: String,
        result: Box<LocalBuildResult>,
        runtime: Arc<IndexedContext>,
        elapsed_ms: f64,
    },
    MaterialProgress {
        job_id: u64,
        document_id: String,
        progress: MaterialProgress,
    },
    VerifyProgress {
        job_id: u64,
        document_id: String,
        file_name: String,
        files_done: usize,
        files_total: usize,
        done: u64,
        total: u64,
    },
    Verified {
        job_id: u64,
        document_id: String,
        purpose: VerifyPurpose,
    },
    CacheLoaded {
        job_id: u64,
        document_id: String,
        runtime: Arc<IndexedContext>,
    },
    Checkpoint {
        job_id: u64,
        document_id: String,
        portable: PortableIndex,
        done: usize,
        total: usize,
        reused: usize,
        rebuilt: usize,
        failed: usize,
        message: String,
        ack: CheckpointAck,
    },
    MaterialDone {
        job_id: u64,
        document_id: String,
        portable: PortableIndex,
        done: usize,
        total: usize,
        reused: usize,
        rebuilt: usize,
        failed: usize,
        elapsed_ms: f64,
        message: String,
    },
    Failed {
        job_id: u64,
        document_id: String,
        message: String,
    },
    Cancelled {
        job_id: u64,
        document_id: String,
        portable: Option<PortableIndex>,
        message: String,
    },
}

#[derive(Clone, Debug, Default)]
pub(super) struct MaterialProgress {
    pub running: bool,
    pub total: usize,
    pub done: usize,
    pub reused: usize,
    pub rebuilt: usize,
    pub failed: usize,
    pub message: String,
    pub elapsed_ms: f64,
    pub level: u32,
    pub level_done: usize,
    pub level_total: usize,
    pub level_reused: usize,
    pub level_rebuilt: usize,
    pub level_failed: usize,
    pub max_level: u32,
    pub coverage_chapters: usize,
    pub total_chapters: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum VerifyPurpose {
    OpenMaterialConsent,
    ConfirmMaterial,
    StartWorkflow,
}

#[derive(Clone, Debug)]
pub(super) struct VerifyIntent {
    pub purpose: VerifyPurpose,
    pub document_id: String,
    pub generation: String,
    pub range: Option<screenplay_core::source_index::AdaptationRange>,
    pub model: String,
    pub consent: Option<MaterialConsent>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct VerifyProgress {
    pub file_name: String,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub files_done: usize,
    pub files_total: usize,
}

#[derive(Clone, Debug)]
pub(super) struct Highlight {
    pub chunk_id: String,
    pub start: u64,
    pub end: u64,
    pub excerpt: String,
    pub label: String,
}

#[derive(Clone, Debug, Default)]
pub(super) struct LocalMetrics {
    pub operation: String,
    pub normalized_chars: usize,
    pub raw_bytes: usize,
    pub total_chapters: usize,
    pub total_chunks: usize,
    pub elapsed_ms: f64,
    pub database_bytes: u64,
    pub reused_chapters: usize,
    pub reused_chunks: usize,
    pub rebuilt_chunks: usize,
}

#[derive(Clone, Debug)]
pub(super) struct LibraryPreview {
    pub chunk_id: String,
    pub title: String,
    pub start: u64,
    pub end: u64,
    pub text: Arc<str>,
}

pub(super) struct SourceLibraryState {
    pub store: Option<IndexStore>,
    pub runtime: Option<Arc<IndexedContext>>,
    pub job: Option<JobHandle>,
    pub receiver: Option<Receiver<IndexJobEvent>>,
    pub progress_done: usize,
    pub progress_total: usize,
    pub progress_message: String,
    pub material: MaterialProgress,
    pub paused: Arc<AtomicBool>,
    pub selected_chapter: Option<String>,
    pub selected_chunk: Option<String>,
    pub preview: Option<LibraryPreview>,
    pub highlight: Option<Highlight>,
    pub search_query: String,
    pub search_hits: Vec<LocalSearchHit>,
    pub search_elapsed_ms: Option<f64>,
    pub notice: Option<String>,
    pub error: Option<String>,
    pub metrics: LocalMetrics,
    pub open_consent: Option<MaterialConsent>,
    pub verify: Option<VerifyProgress>,
    pub verify_intent: Option<VerifyIntent>,
    pub next_job_id: u64,
    pub last_local_result: Option<LocalBuildResult>,
}

#[derive(Clone, Debug)]
pub(super) struct MaterialConsent {
    pub generation: String,
    pub range: Option<screenplay_core::source_index::AdaptationRange>,
    pub document_id: String,
    pub kind: InputKind,
    pub model: String,
    pub source_title: String,
    pub chapter_count: usize,
    pub chunk_count: usize,
    pub uncached_chunks: usize,
    pub estimated_requests: usize,
    pub summary_requests_estimate: usize,
    pub summary_requests_upper: usize,
    pub summary_levels_estimate: Vec<usize>,
    pub reusable_summary_nodes: usize,
    pub range_label: String,
}

impl SourceLibraryState {
    pub fn new() -> Self {
        Self {
            store: None,
            runtime: None,
            job: None,
            receiver: None,
            progress_done: 0,
            progress_total: 0,
            progress_message: String::new(),
            material: MaterialProgress::default(),
            paused: Arc::new(AtomicBool::new(false)),
            selected_chapter: None,
            selected_chunk: None,
            preview: None,
            highlight: None,
            search_query: String::new(),
            search_hits: Vec::new(),
            search_elapsed_ms: None,
            notice: None,
            error: None,
            metrics: LocalMetrics::default(),
            open_consent: None,
            verify: None,
            verify_intent: None,
            next_job_id: 1,
            last_local_result: None,
        }
    }

    pub fn running(&self) -> bool {
        self.job.is_some()
    }

    pub fn material_running(&self) -> bool {
        self.job
            .as_ref()
            .is_some_and(|job| job.kind == JobKind::Materialize)
    }

    pub fn local_running(&self) -> bool {
        self.job
            .as_ref()
            .is_some_and(|job| job.kind == JobKind::LocalIndex)
    }

    pub fn reset_for_document(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancel.store(true, Ordering::SeqCst);
        }
        self.runtime = None;
        self.receiver = None;
        self.progress_done = 0;
        self.progress_total = 0;
        self.progress_message.clear();
        self.material = MaterialProgress::default();
        self.paused.store(false, Ordering::SeqCst);
        self.selected_chapter = None;
        self.selected_chunk = None;
        self.preview = None;
        self.highlight = None;
        self.search_hits.clear();
        self.search_elapsed_ms = None;
        self.open_consent = None;
        self.verify = None;
        self.verify_intent = None;
        self.notice = None;
        self.error = None;
        self.last_local_result = None;
    }

    pub fn store(&mut self) -> Result<IndexStore> {
        if let Some(store) = &self.store {
            return Ok(store.clone());
        }
        let store = IndexStore::open_default()?;
        self.store = Some(store.clone());
        Ok(store)
    }

    pub fn request_cancel(&mut self) {
        if let Some(job) = &self.job {
            job.cancel.store(true, Ordering::SeqCst);
            let request_id = job
                .request_id
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone();
            if !request_id.is_empty() {
                let _ = aa_agent_api::client::cancel(&request_id);
            }
            self.notice = Some(if job.kind == JobKind::VerifySource {
                "已请求取消来源校验；不会开始外发或产生模型请求".into()
            } else {
                "已请求取消当前索引任务；保留最后一次完整检查点".into()
            });
        }
    }

    pub fn select_chunk(&mut self, chapter_key: &str, chunk_id: &str) {
        let Some(runtime) = self.runtime.as_ref() else {
            return;
        };
        let Some(chapter) = runtime.chapter(chapter_key) else {
            return;
        };
        let Some(chunk) = chapter.chunks.iter().find(|chunk| chunk.id == chunk_id) else {
            return;
        };
        self.selected_chapter = Some(chapter.key.clone());
        self.selected_chunk = Some(chunk.id.clone());
        self.preview = Some(LibraryPreview {
            chunk_id: chunk.id.clone(),
            title: chapter.title.clone(),
            start: chunk.start,
            end: chunk.end,
            text: chunk.text.clone(),
        });
        self.highlight = None;
    }

    pub fn select_evidence(&mut self, doc: &Aascript, evidence_id: &str) -> bool {
        let Some(evidence) = doc.sources.evidence.iter().find(|item| item.id == evidence_id) else {
            return false;
        };
        let Some(runtime) = self.runtime.as_ref() else {
            self.notice = Some("本地索引尚未载入；已保存的原文摘录仍可离线查看".into());
            return false;
        };
        let Some(chunk) = runtime
            .all_chunks()
            .find(|chunk| chunk.source_id == evidence.source_id && chunk.start <= evidence.start && evidence.end <= chunk.end)
        else {
            self.notice = Some("原文证据在本地索引中无法定位；可能来源已变化或缺少对应章节".into());
            return false;
        };
        let chapter_key = chunk.chapter_key.clone();
        let chunk_id = chunk.id.clone();
        self.select_chunk(&chapter_key, &chunk_id);
        self.highlight = Some(Highlight {
            chunk_id,
            start: evidence.start,
            end: evidence.end,
            excerpt: evidence.excerpt.clone(),
            label: format!("证据 {}", evidence.id),
        });
        true
    }

    pub fn refresh_cache_runtime(&mut self, document_id: &str, portable: &PortableIndex) -> Result<()> {
        let store = self.store()?;
        let runtime = store.load_runtime(document_id, portable)?;
        self.runtime = Some(Arc::new(runtime));
        if self.selected_chapter.as_ref().is_none_or(|key| {
            !self.runtime.as_ref().unwrap().chapters.iter().any(|chapter| &chapter.key == key)
        }) {
            self.selected_chapter = self
                .runtime
                .as_ref()
                .unwrap()
                .chapters
                .iter()
                .find(|chapter| !chapter.chunks.is_empty())
                .map(|chapter| chapter.key.clone());
            self.preview = None;
            self.selected_chunk = None;
        }
        Ok(())
    }
}

pub(super) fn spawn_local_index(
    state: &mut SourceLibraryState,
    document_id: &str,
    source_id: &str,
    source_title: &str,
    path: PathBuf,
    inline_raw: Option<Vec<u8>>,
    binding: Option<screenplay_core::serial::Binding>,
    old: Option<PortableIndex>,
    model: &str,
) -> Result<()> {
    if state.job.is_some() {
        bail!("已有索引任务在运行，请先等待或取消");
    }
    let store = state.store()?;
    let job_id = state.next_job_id;
    state.next_job_id = state.next_job_id.saturating_add(1);
    let cancel = Arc::new(AtomicBool::new(false));
    let request_id = Arc::new(Mutex::new(String::new()));
    let (sender, receiver) = mpsc::channel();
    state.receiver = Some(receiver);
    state.progress_done = 0;
    state.progress_total = 0;
    state.progress_message = "正在读取来源并规范化…".into();
    state.error = None;
    state.notice = None;
    state.material = MaterialProgress::default();
    state.job = Some(JobHandle {
        id: job_id,
        kind: JobKind::LocalIndex,
        document_id: document_id.to_owned(),
        cancel: cancel.clone(),
        request_id,
        started: Instant::now(),
    });
    let doc_id = document_id.to_owned();
    let source_id = source_id.to_owned();
    let source_title = source_title.to_owned();
    let model = model.to_owned();
    std::thread::Builder::new()
        .name("sp05-local-index".into())
        .spawn(move || {
            let started = Instant::now();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<()> {
                let raw = match inline_raw {
                    Some(raw) => raw,
                    None => std::fs::read(&path)
                        .with_context(|| format!("无法读取来源文件（{}）；请确认仍存在且有读取权限", path.display()))?,
                };
                let request = LocalBuildRequest {
                    document_id: &doc_id,
                    source_id: &source_id,
                    source_title: &source_title,
                    raw: &raw,
                    old: old.as_ref(),
                    model: &model,
                    prompt_version: MATERIAL_PROMPT_VERSION,
                    spec_version: screenplay_core::source_index::chapter::CHUNK_SPEC_VERSION,
                    chunk_chars: screenplay_core::source_index::DEFAULT_CHUNK_CHARS,
                };
                let progress_sender = sender.clone();
                let job_doc = doc_id.clone();
                let progress_cancel = cancel.clone();
                let mut last_progress = Instant::now() - std::time::Duration::from_secs(1);
                let result = store.build_scoped(&request, binding.as_ref(), &|| cancel.load(Ordering::SeqCst), &mut |done, total| {
                    if last_progress.elapsed() >= std::time::Duration::from_millis(80) {
                        let _ = progress_sender.send(IndexJobEvent::Progress {
                            job_id,
                            document_id: job_doc.clone(),
                            done,
                            total,
                            message: format!("本地索引：已处理 {done} / {total} 章（尚未切换代际）"),
                        });
                        last_progress = Instant::now();
                    }
                    let _ = progress_cancel.load(Ordering::SeqCst);
                })?;
                let runtime = Arc::new(store.load_runtime(&doc_id, &result.portable)?);
                let _ = sender.send(IndexJobEvent::LocalDone {
                    job_id,
                    document_id: doc_id.clone(),
                    result: Box::new(result),
                    runtime,
                    elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                });
                Ok(())
            }));
            match result {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    let message = format!("{error:#}");
                    let _ = sender.send(if cancel.load(Ordering::SeqCst) {
                        IndexJobEvent::Cancelled {
                            job_id,
                            document_id: doc_id,
                            portable: None,
                            message: "已取消本地索引；未切换代际，旧索引保持可用".into(),
                        }
                    } else {
                        IndexJobEvent::Failed { job_id, document_id: doc_id, message }
                    });
                }
                Err(_) => {
                    let _ = sender.send(IndexJobEvent::Failed {
                        job_id,
                        document_id: doc_id,
                        message: "本地索引工作线程异常终止；未切换到新代际".into(),
                    });
                }
            }
        })?;
    Ok(())
}

/// Load a previously built generation from the local SQLite cache on a worker
/// thread. Opening a document never reads the external source path; this only
/// touches the app-local cache keyed by the document's stable ID.
pub(super) fn spawn_cache_load(
    state: &mut SourceLibraryState,
    document_id: &str,
    portable: PortableIndex,
) -> Result<()> {
    if state.job.is_some() || portable.generation.trim().is_empty() {
        return Ok(());
    }
    let store = state.store()?;
    let job_id = state.next_job_id;
    state.next_job_id = state.next_job_id.saturating_add(1);
    let cancel = Arc::new(AtomicBool::new(false));
    let (sender, receiver) = mpsc::channel();
    state.receiver = Some(receiver);
    state.job = Some(JobHandle {
        id: job_id,
        kind: JobKind::LoadCache,
        document_id: document_id.to_owned(),
        cancel: cancel.clone(),
        request_id: Arc::new(Mutex::new(String::new())),
        started: Instant::now(),
    });
    state.progress_message = "正在载入本地索引缓存…".into();
    let doc_id = document_id.to_owned();
    std::thread::Builder::new()
        .name("sp05-load-cache".into())
        .spawn(move || {
            match store.load_runtime(&doc_id, &portable) {
                Ok(runtime) => {
                    let _ = sender.send(IndexJobEvent::CacheLoaded {
                        job_id,
                        document_id: doc_id,
                        runtime: Arc::new(runtime),
                    });
                }
                Err(error) => {
                    let _ = sender.send(IndexJobEvent::Failed {
                        job_id,
                        document_id: doc_id,
                        message: format!("{error:#}"),
                    });
                }
            }
        })?;
    Ok(())
}

pub(super) fn spawn_material_job(
    state: &mut SourceLibraryState,
    document: Aascript,
    runtime: Arc<IndexedContext>,
    model: String,
) -> Result<()> {
    if state.job.is_some() {
        bail!("已有索引任务在运行，请先等待或取消");
    }
    let store = state.store()?;
    let job_id = state.next_job_id;
    state.next_job_id = state.next_job_id.saturating_add(1);
    let cancel = Arc::new(AtomicBool::new(false));
    let request_id = Arc::new(Mutex::new(String::new()));
    let paused = state.paused.clone();
    paused.store(false, Ordering::SeqCst);
    let (sender, receiver) = mpsc::channel();
    state.receiver = Some(receiver);
    state.job = Some(JobHandle {
        id: job_id,
        kind: JobKind::Materialize,
        document_id: document.header().id.clone(),
        cancel: cancel.clone(),
        request_id: request_id.clone(),
        started: Instant::now(),
    });
    state.material = MaterialProgress {
        running: true,
        message: "正在整理资料卡（默认串行）…".into(),
        ..Default::default()
    };
    state.notice = None;
    state.error = None;
    std::thread::Builder::new()
        .name("sp05-material".into())
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                material_worker(
                    &store,
                    &document,
                    runtime,
                    &model,
                    job_id,
                    &cancel,
                    &paused,
                    &request_id,
                    &sender,
                )
            }));
            match result {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    let _ = sender.send(if cancel.load(Ordering::SeqCst) {
                        IndexJobEvent::Cancelled {
                            job_id,
                            document_id: document.header().id.clone(),
                            portable: None,
                            message: "已取消资料整理；已完成的检查点保留，续跑不会重做已完成片段".into(),
                        }
                    } else {
                        IndexJobEvent::Failed {
                            job_id,
                            document_id: document.header().id.clone(),
                            message: format!("资料整理失败：{error:#}"),
                        }
                    });
                }
                Err(_) => {
                    let _ = sender.send(IndexJobEvent::Failed {
                        job_id,
                        document_id: document.header().id.clone(),
                        message: "资料整理工作线程异常终止；未完成卡片不会计入索引".into(),
                    });
                }
            }
        })?;
    Ok(())
}

fn material_worker(
    store: &IndexStore,
    document: &Aascript,
    runtime: Arc<IndexedContext>,
    model: &str,
    job_id: u64,
    cancel: &Arc<AtomicBool>,
    paused: &Arc<AtomicBool>,
    request_id: &Arc<Mutex<String>>,
    sender: &Sender<IndexJobEvent>,
) -> Result<()> {
    let doc_id = document.header().id.clone();
    let started_job = Instant::now();
    let mut portable = document.sources.index.clone();
    portable.model = model.to_owned();
    portable.prompt_version = MATERIAL_PROMPT_VERSION;
    portable.last_error = None;
    let range_keys = portable
        .range_chapters()
        .into_iter()
        .filter(|chapter| chapter.chunk_count > 0)
        .map(|chapter| chapter.key.clone())
        .collect::<std::collections::HashSet<_>>();
    let chunks = runtime
        .chapters
        .iter()
        .filter(|chapter| range_keys.contains(&chapter.key))
        .flat_map(|chapter| chapter.chunks.iter().cloned())
        .collect::<Vec<_>>();
    let total = chunks.len();
    let mut failed = 0usize;
    let mut reused = 0usize;
    let mut rebuilt = 0usize;
    let mut done = 0usize;
    let mut last_message;
    for chunk in &chunks {
        if cancel.load(Ordering::SeqCst) {
            bail!("cancelled");
        }
        wait_while_paused(paused, cancel);
        let cache_key = material_cache_key(chunk, model, MATERIAL_PROMPT_VERSION, CHUNK_SPEC_VERSION);
        let task_index = ensure_task(&mut portable.tasks, chunk, &cache_key);
        let existing_card = portable
            .cards
            .iter()
            .position(|card| card.chunk_key == chunk.stable_key && card.cache_key == cache_key && card.content_hash == chunk.content_hash);
        if let Some(card_index) = existing_card {
            portable.tasks[task_index].status = TaskStatus::Done;
            portable.tasks[task_index].error.clear();
            let card = portable.cards[card_index].clone();
            let _ = store.put_cached_card(&card);
            done += 1;
            reused += 1;
            send_checkpoint(sender, store, job_id, &doc_id, &portable, done, total, reused, rebuilt, failed, "复用已核验的资料卡", cancel)?;
            continue;
        }
        if let Ok(Some(cached)) = store.get_cached_card(&cache_key)
            && cached.content_hash == chunk.content_hash
            && cached.chunk_key == chunk.stable_key
        {
            portable.cards.retain(|card| card.chunk_key != chunk.stable_key);
            portable.cards.push(cached);
            portable.tasks[task_index].status = TaskStatus::Done;
            portable.tasks[task_index].error.clear();
            done += 1;
            reused += 1;
            send_checkpoint(sender, store, job_id, &doc_id, &portable, done, total, reused, rebuilt, failed, "命中 SQLite 资料卡缓存", cancel)?;
            continue;
        }
        let request_id_string = format!("sp05-{doc_id}-{job_id}-{done}-{}", portable.generation);
        {
            let mut current = request_id.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            *current = request_id_string.clone();
        }
        let request = material_request(document, chunk, &request_id_string, model)?;
        portable.tasks[task_index].status = TaskStatus::Running;
        portable.tasks[task_index].attempts = portable.tasks[task_index].attempts.saturating_add(1);
        let outcome = run_material_call(&request, cancel);
        match outcome {
            DllOutcome::Completed { raw, usage } => {
                portable.usage.record(usage);
                if !completed_result_may_be_applied(cancel) {
                    bail!("已取消资料整理并丢弃迟到结果；不写入资料卡");
                }
                match parse_material_card(
                    &raw,
                    chunk,
                    model,
                    MATERIAL_PROMPT_VERSION,
                    &portable.generation,
                ) {
                    Ok(card) => {
                        store.put_cached_card(&card)?;
                        portable.cards.retain(|item| item.chunk_key != chunk.stable_key);
                        portable.cards.push(card);
                        portable.tasks[task_index].status = TaskStatus::Done;
                        portable.tasks[task_index].error.clear();
                        done += 1;
                        rebuilt += 1;
                        last_message = format!("已整理 {}", chunk.id);
                    }
                    Err(error) => {
                        portable.tasks[task_index].status = TaskStatus::Failed;
                        portable.tasks[task_index].error = error.to_string();
                        failed += 1;
                        done += 1;
                        last_message = format!("{} 资料卡未采用：{error}", chunk.id);
                    }
                }
            }
            DllOutcome::Failed { message, usage } => {
                portable.usage.record(usage);
                portable.tasks[task_index].status = TaskStatus::Failed;
                portable.tasks[task_index].error = message.clone();
                failed += 1;
                done += 1;
                last_message = format!("{} 请求失败：{message}", chunk.id);
            }
            DllOutcome::Cancelled { usage } => {
                portable.usage.record(usage);
                bail!("cancelled");
            }
        }
        portable.status = IndexStatus::Partial;
        send_checkpoint(sender, store, job_id, &doc_id, &portable, done, total, reused, rebuilt, failed, &last_message, cancel)?;
        if cancel.load(Ordering::SeqCst) {
            bail!("cancelled");
        }
    }
    // Recursive summaries consume accepted compact cards/nodes only. The
    // background planner builds every needed parent level, reuses unchanged
    // branches and pauses explicitly at budget/depth/compression limits.
    if cancel.load(Ordering::SeqCst) {
        bail!("cancelled");
    }
    wait_while_paused(paused, cancel);
    let mut material = MaterialProgress {
        running: true,
        total,
        done,
        reused,
        rebuilt,
        failed,
        message: "资料卡阶段结束，准备分层摘要".into(),
        total_chapters: range_keys.len(),
        ..Default::default()
    };
    let tree = build_summary_tree(
        document,
        &runtime,
        &mut portable,
        store,
        model,
        job_id,
        &doc_id,
        cancel,
        paused,
        request_id,
        sender,
        &mut material,
    )?;
    let failed_total = failed.saturating_add(tree.failed);
    let tasks_done = !range_keys.is_empty()
        && portable
            .tasks
            .iter()
            .filter(|task| range_keys.contains(&task.chapter_key))
            .all(|task| task.status == TaskStatus::Done);
    portable.status = if failed_total == 0 && tree.complete && tasks_done {
        IndexStatus::Ready
    } else {
        IndexStatus::Partial
    };
    let summary_label = format!(
        "分层摘要 L1–L{}：复用 {}、新生成 {}、失败 {}",
        tree.max_level.max(1),
        tree.reused,
        tree.rebuilt,
        tree.failed
    );
    let message = if failed_total > 0 || !tree.complete || portable.last_error.is_some() {
        format!(
            "资料整理部分完成：{failed} 个资料卡、{} 个摘要节点失败；{summary_label}。{}",
            tree.failed,
            portable.last_error.as_deref().unwrap_or("可重试失败节点，已完成节点不会重复请求")
        )
    } else {
        format!(
            "资料整理完成：{done}/{total} 片段（复用 {}，新整理 {}）；{summary_label}；摘要覆盖 {} 章",
            material.reused, material.rebuilt, material.coverage_chapters
        )
    };
    let _ = sender.send(IndexJobEvent::MaterialDone {
        job_id,
        document_id: doc_id,
        portable,
        done,
        total,
        reused: material.reused,
        rebuilt: material.rebuilt,
        failed: failed_total,
        elapsed_ms: started_job.elapsed().as_secs_f64() * 1000.0,
        message,
    });
    Ok(())
}

fn ensure_task(tasks: &mut Vec<MaterialTask>, chunk: &screenplay_core::source_index::ScopedChunk, cache_key: &str) -> usize {
    if let Some(index) = tasks.iter().position(|task| task.chunk_key == chunk.stable_key) {
        tasks[index].chapter_key = chunk.chapter_key.clone();
        tasks[index].cache_key = cache_key.to_owned();
        return index;
    }
    tasks.push(MaterialTask {
        chunk_key: chunk.stable_key.clone(),
        chapter_key: chunk.chapter_key.clone(),
        cache_key: cache_key.to_owned(),
        ..Default::default()
    });
    tasks.len() - 1
}

pub(super) fn wait_while_paused(paused: &Arc<AtomicBool>, cancel: &Arc<AtomicBool>) {
    while paused.load(Ordering::SeqCst) && !cancel.load(Ordering::SeqCst) {
        std::thread::sleep(std::time::Duration::from_millis(80));
    }
}

pub(super) fn send_checkpoint(
    sender: &Sender<IndexJobEvent>,
    store: &IndexStore,
    job_id: u64,
    document_id: &str,
    portable: &PortableIndex,
    done: usize,
    total: usize,
    reused: usize,
    rebuilt: usize,
    failed: usize,
    message: &str,
    cancel: &Arc<AtomicBool>,
) -> Result<()> {
    let ack = new_ack();
    sender
        .send(IndexJobEvent::Checkpoint {
            job_id,
            document_id: document_id.to_owned(),
            portable: portable.clone(),
            done,
            total,
            reused,
            rebuilt,
            failed,
            message: message.to_owned(),
            ack: ack.clone(),
        })
        .map_err(|_| anyhow::anyhow!("界面已关闭，停止资料整理"))?;
    let _ = store; // cache writes already committed before the checkpoint event
    let _ = wait_ack(&ack, cancel);
    Ok(())
}

pub(super) fn run_material_call(
    request: &aa_agent_api::SingleStageRequest,
    cancel: &Arc<AtomicBool>,
) -> DllOutcome {
    let request_id = request.request_id.clone();
    let finished = Arc::new(AtomicBool::new(false));
    let watcher_cancel = cancel.clone();
    let watcher_finished = finished.clone();
    let watcher = std::thread::spawn(move || {
        while !watcher_finished.load(Ordering::SeqCst) {
            if watcher_cancel.load(Ordering::SeqCst) {
                let _ = aa_agent_api::client::cancel(&request_id);
            }
            std::thread::sleep(std::time::Duration::from_millis(60));
        }
    });
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| call_dll(request, cancel)))
        .unwrap_or_else(|_| DllOutcome::Failed {
            message: "Agent 请求线程异常终止".into(),
            usage: None,
        });
    finished.store(true, Ordering::SeqCst);
    let _ = watcher.join();
    outcome
}

/// A late `Completed` event after the user cancelled must never be applied.
pub(super) fn completed_result_may_be_applied(cancel: &AtomicBool) -> bool {
    !cancel.load(Ordering::SeqCst)
}

pub(super) fn consent_context_matches(
    consent: &MaterialConsent,
    document_id: &str,
    generation: &str,
    range: &Option<screenplay_core::source_index::AdaptationRange>,
    model: &str,
) -> bool {
    consent.document_id == document_id
        && consent.generation == generation
        && &consent.range == range
        && consent.model == model
}

/// Job/document identity is checked before any late event can mutate state.
pub(super) fn index_event_matches(
    event_job: u64,
    event_document: &str,
    current_job: u64,
    job_document: &str,
    current_document: &str,
) -> bool {
    event_job == current_job
        && event_document == job_document
        && job_document == current_document
}

#[cfg(test)]
mod tests {
    use super::*;

    fn consent() -> MaterialConsent {
        MaterialConsent {
            generation: "gen-1".into(),
            range: Some(screenplay_core::source_index::AdaptationRange {
                start_chapter: "a".into(),
                end_chapter: "b".into(),
            }),
            document_id: "doc-1".into(),
            kind: InputKind::Novel,
            model: "model-a".into(),
            source_title: "测试来源".into(),
            chapter_count: 2,
            chunk_count: 2,
            uncached_chunks: 2,
            estimated_requests: 3,
            summary_requests_estimate: 1,
            summary_requests_upper: 2048,
            summary_levels_estimate: vec![1],
            reusable_summary_nodes: 0,
            range_label: "第 1–2 章".into(),
        }
    }

    #[test]
    fn consent_invalidated_after_generation_change() {
        let consent = consent();
        let range = consent.range.clone();
        assert!(consent_context_matches(
            &consent,
            "doc-1",
            "gen-1",
            &range,
            "model-a"
        ));
        assert!(!consent_context_matches(
            &consent,
            "doc-1",
            "gen-2",
            &range,
            "model-a"
        ));
    }

    #[test]
    fn consent_invalidated_after_model_change() {
        let consent = consent();
        let range = consent.range.clone();
        assert!(!consent_context_matches(
            &consent,
            "doc-1",
            "gen-1",
            &range,
            "model-b"
        ));
    }

    #[test]
    fn stale_verification_event_is_ignored() {
        assert!(index_event_matches(7, "doc-1", 7, "doc-1", "doc-1"));
        assert!(!index_event_matches(6, "doc-1", 7, "doc-1", "doc-1"));
        assert!(!index_event_matches(7, "doc-old", 7, "doc-old", "doc-new"));
    }

    #[test]
    fn cancel_discards_late_summary_result() {
        let cancel = AtomicBool::new(false);
        assert!(completed_result_may_be_applied(&cancel));
        cancel.store(true, Ordering::SeqCst);
        assert!(!completed_result_may_be_applied(&cancel));
    }

    #[test]
    fn pause_prevents_next_material_request() {
        let paused = Arc::new(AtomicBool::new(true));
        let cancel = Arc::new(AtomicBool::new(false));
        let paused_thread = paused.clone();
        let cancel_thread = cancel.clone();
        let started = std::time::Instant::now();
        let gate = std::thread::spawn(move || {
            wait_while_paused(&paused_thread, &cancel_thread);
        });
        std::thread::sleep(std::time::Duration::from_millis(60));
        assert!(!gate.is_finished());
        assert!(started.elapsed() >= std::time::Duration::from_millis(50));
        paused.store(false, Ordering::SeqCst);
        gate.join().unwrap();
    }

    #[test]
    fn pause_prevents_next_summary_request() {
        let paused = Arc::new(AtomicBool::new(true));
        let cancel = Arc::new(AtomicBool::new(false));
        let paused_thread = paused.clone();
        let cancel_thread = cancel.clone();
        let gate = std::thread::spawn(move || {
            wait_while_paused(&paused_thread, &cancel_thread);
        });
        std::thread::sleep(std::time::Duration::from_millis(60));
        assert!(!gate.is_finished());
        paused.store(false, Ordering::SeqCst);
        gate.join().unwrap();
    }
}
