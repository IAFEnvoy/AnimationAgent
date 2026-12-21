//! Recursive summary-tree work items for the SP05 background material job.
//! The model only fills allowed summary fields; node IDs, child links,
//! coverage, fingerprints and cache keys are computed deterministically here.

use super::source_jobs::{
    IndexJobEvent, MaterialProgress, run_material_call, send_checkpoint, wait_while_paused,
};
use anyhow::{Result, bail};
use screenplay_core::source_index::retrieval::IndexedContext;
use screenplay_core::source_index::summary::{
    IndexStatus, PortableGroupSummary, PortableIndex, PortableMaterialCard, TaskStatus,
    SUMMARY_MAX_CHILDREN, SUMMARY_MAX_LEVEL, SUMMARY_MAX_NODES, SUMMARY_MAX_REQUESTS,
    SUMMARY_PROMPT_VERSION, SUMMARY_PROTOCOL_VERSION, SUMMARY_TREE_TARGET_CHARS,
};
use screenplay_core::source_index::summary_tree::{
    SummaryChildFingerprint, mark_failed_summary,
    summary_cache_key, summary_content_hash, summary_node_id,
    summary_source_fingerprint, summary_tree_coverage,
};
use screenplay_core::workflow::material::{
    SummaryChild, parse_material_group, summary_children_payload_chars,
    summary_group_request,
};
use screenplay_core::Aascript;
use std::collections::BTreeSet;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::Sender,
};
use std::time::Instant;
use crate::workflow::DllOutcome;

#[derive(Default)]
pub(super) struct TreeOutcome {
    pub failed: usize,
    pub reused: usize,
    pub rebuilt: usize,
    pub max_level: u32,
    pub levels: Vec<u32>,
    pub complete: bool,
    pub error: Option<String>,
}

#[derive(Clone)]
enum TreeRecord {
    Card(PortableMaterialCard),
    Node(PortableGroupSummary),
}

impl TreeRecord {
    fn id(&self) -> &str {
        match self {
            Self::Card(card) => &card.id,
            Self::Node(node) => &node.id,
        }
    }

    fn fingerprint(&self) -> &str {
        match self {
            Self::Card(card) => &card.cache_key,
            Self::Node(node) => &node.content_hash,
        }
    }

    fn source_fingerprint(&self) -> &str {
        match self {
            Self::Card(card) => &card.cache_key,
            Self::Node(node) => &node.source_fingerprint,
        }
    }

    fn chapter_keys(&self) -> Vec<String> {
        match self {
            Self::Card(card) => vec![card.chapter_key.clone()],
            Self::Node(node) => node.member_chapters.clone(),
        }
    }

    fn source_ids(&self) -> Vec<String> {
        match self {
            Self::Card(card) => vec![card.source_id.clone()],
            Self::Node(node) => node.source_ids.clone(),
        }
    }

    fn as_child(&self) -> SummaryChild<'_> {
        match self {
            Self::Card(card) => SummaryChild::Card(card),
            Self::Node(node) => SummaryChild::Node(node),
        }
    }
}

#[derive(Clone)]
struct GroupSpec {
    id: String,
    level: u32,
    child_ids: Vec<String>,
    member_chapters: Vec<String>,
    source_ids: Vec<String>,
    source_fingerprint: String,
    content_hash: String,
    cache_key: String,
}

fn group_spec(records: &[TreeRecord], level: u32, model: &str) -> GroupSpec {
    let child_ids = records.iter().map(|r| r.id().to_owned()).collect::<Vec<_>>();
    let fingerprints = records
        .iter()
        .map(|r| SummaryChildFingerprint {
            id: r.id().to_owned(),
            fingerprint: r.fingerprint().to_owned(),
        })
        .collect::<Vec<_>>();
    let mut member_chapters = Vec::new();
    let mut sources = Vec::new();
    let mut child_sources = Vec::new();
    for record in records {
        for chapter in record.chapter_keys() {
            if !member_chapters.contains(&chapter) {
                member_chapters.push(chapter);
            }
        }
        for source in record.source_ids() {
            if !sources.contains(&source) {
                sources.push(source);
            }
        }
        child_sources.push(record.source_fingerprint().to_owned());
    }
    sources.sort();
    let id = summary_node_id(level, &child_ids);
    let content_hash = summary_content_hash(level, &fingerprints);
    let source_fingerprint = summary_source_fingerprint(&child_sources);
    let cache_key = summary_cache_key(
        &id,
        level,
        &content_hash,
        &member_chapters,
        &source_fingerprint,
        model,
        SUMMARY_PROMPT_VERSION,
        SUMMARY_PROTOCOL_VERSION,
    );
    GroupSpec {
        id,
        level,
        child_ids,
        member_chapters,
        source_ids: sources,
        source_fingerprint,
        content_hash,
        cache_key,
    }
}

fn build_request(
    document: &Aascript,
    spec: &GroupSpec,
    records: &[TreeRecord],
    request_id: &str,
) -> std::result::Result<aa_agent_api::SingleStageRequest, screenplay_core::workflow::WorkflowError> {
    let children = records.iter().map(TreeRecord::as_child).collect::<Vec<_>>();
    summary_group_request(
        document,
        &spec.id,
        spec.level,
        &spec.member_chapters,
        &spec.child_ids,
        &children,
        &spec.content_hash,
        &spec.source_ids,
        &spec.source_fingerprint,
        request_id,
    )
}

/// Greedily consumes up to `SUMMARY_MAX_CHILDREN` children, shrinking the
/// candidate until its complete serialized structured request fits the op 3
/// limit. If even one child cannot fit, the caller stops that branch explicitly.
fn pack_children(
    document: &Aascript,
    records: &[TreeRecord],
    level: u32,
    model: &str,
) -> std::result::Result<Vec<(GroupSpec, std::ops::Range<usize>)>, String> {
    let mut out = Vec::new();
    let mut start = 0usize;
    while start < records.len() {
        let max_end = (start + SUMMARY_MAX_CHILDREN).min(records.len());
        let mut chosen = None;
        for end in (start + 1..=max_end).rev() {
            let spec = group_spec(&records[start..end], level, model);
            if build_request(document, &spec, &records[start..end], "plan-probe").is_ok() {
                chosen = Some((spec, start..end));
                break;
            }
        }
        let Some((spec, range)) = chosen else {
            let single = &records[start];
            let spec = group_spec(std::slice::from_ref(single), level, model);
            let error = format!(
                "子节点「{}」本身已无法放入 L{level} 的分层摘要输入预算，拒绝截断或跳过；请拆小来源范围",
                single.id()
            );
            let _ = spec;
            return Err(error);
        };
        start = range.end;
        out.push((spec, range));
    }
    Ok(out)
}

fn serialized_node_chars(node: &PortableGroupSummary) -> usize {
    serde_json::to_string(&screenplay_core::source_index::retrieval::summary_to_json(node))
        .map(|text| text.chars().count())
        .unwrap_or(usize::MAX)
}

fn cached_node(
    store: &crate::index_store::IndexStore,
    portable: &PortableIndex,
    spec: &GroupSpec,
    model: &str,
) -> Result<Option<PortableGroupSummary>> {
    let matches = |node: &PortableGroupSummary| {
        node.id == spec.id
            && node.level == spec.level
            && node.cache_key == spec.cache_key
            && node.content_hash == spec.content_hash
            && node.child_ids == spec.child_ids
            && node.member_chapters == spec.member_chapters
            && node.source_fingerprint == spec.source_fingerprint
            && node.model == model
            && node.prompt_version == SUMMARY_PROMPT_VERSION
            && node.protocol_version == SUMMARY_PROTOCOL_VERSION
            && node.status == TaskStatus::Done
            && node.is_done()
    };
    if let Some(node) = portable.groups.iter().find(|node| matches(node)) {
        return Ok(Some(node.clone()));
    }
    if let Some(node) = store.get_cached_group(&spec.cache_key)?
        && matches(&node)
    {
        return Ok(Some(node));
    }
    Ok(None)
}

fn send_progress(
    sender: &Sender<IndexJobEvent>,
    job_id: u64,
    doc_id: &str,
    material: &MaterialProgress,
) {
    let _ = sender.send(IndexJobEvent::MaterialProgress {
        job_id,
        document_id: doc_id.to_owned(),
        progress: material.clone(),
    });
}

#[allow(clippy::too_many_arguments)]
fn process_level(
    document: &Aascript,
    portable: &mut PortableIndex,
    records: &[TreeRecord],
    level: u32,
    store: &crate::index_store::IndexStore,
    model: &str,
    job_id: u64,
    doc_id: &str,
    cancel: &Arc<AtomicBool>,
    paused: &Arc<AtomicBool>,
    request_id: &Arc<Mutex<String>>,
    sender: &Sender<IndexJobEvent>,
    material: &mut MaterialProgress,
    outcome: &mut TreeOutcome,
    requests: &mut usize,
) -> Result<Vec<TreeRecord>> {
    let plans = match pack_children(document, records, level, model) {
        Ok(plans) => plans,
        Err(error) => {
            outcome.error = Some(error.clone());
            portable.last_error = Some(error);
            outcome.failed += 1;
            return Ok(Vec::new());
        }
    };
    if portable.groups.len().saturating_add(plans.len()) > SUMMARY_MAX_NODES {
        let error = format!(
            "摘要节点数将超过安全上限 {SUMMARY_MAX_NODES}，已停止继续递归；没有丢弃任何章节或静默截断"
        );
        outcome.error = Some(error.clone());
        portable.last_error = Some(error);
        outcome.failed += 1;
        return Ok(Vec::new());
    }
    let total = plans.len();
    material.level = level;
    material.level_total = total;
    material.level_done = 0;
    material.level_reused = 0;
    material.level_rebuilt = 0;
    material.level_failed = 0;
    material.message = level_label(level, total, 0, 0, 0);
    {
        let mut current = request_id.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        current.clear();
    }
    send_progress(sender, job_id, doc_id, material);
    let mut produced = Vec::new();
    let mut final_groups = portable.groups.clone();
    let started = Instant::now();
    for (node_no, (spec, range)) in plans.iter().enumerate() {
        wait_while_paused(paused, cancel);
        if cancel.load(Ordering::SeqCst) {
            bail!("cancelled");
        }
        let children = &records[range.clone()];
        if let Some(node) = cached_node(store, portable, spec, model)? {
            final_groups.retain(|item| item.id != node.id);
            final_groups.push(node.clone());
            produced.push(TreeRecord::Node(node));
            material.level_done += 1;
            material.level_reused += 1;
            outcome.reused += 1;
            material.reused += 1;
            material.message = level_label(
                level,
                total,
                material.level_done,
                material.level_reused,
                material.level_rebuilt,
            );
            portable.groups = final_groups.clone();
            portable.status = IndexStatus::Partial;
            send_checkpoint(
                sender,
                store,
                job_id,
                doc_id,
                portable,
                material.done,
                material.total,
                material.reused,
                material.rebuilt,
                material.failed,
                &format!("L{level} 摘要复用 {}/{}", material.level_done, total),
                cancel,
            )?;
            send_progress(sender, job_id, doc_id, material);
            continue;
        }
        if *requests >= SUMMARY_MAX_REQUESTS {
            let error = format!(
                "摘要请求数达到安全上限 {SUMMARY_MAX_REQUESTS}，已暂停；请保留检查点后重新评估范围"
            );
            outcome.error = Some(error.clone());
            portable.last_error = Some(error);
            outcome.failed += 1;
            return Ok(Vec::new());
        }
        *requests += 1;
        let request_id_string = format!(
            "sp05-sum-{doc_id}-{job_id}-l{level}-n{node_no}-{}",
            portable.generation
        );
        {
            let mut current = request_id.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            *current = request_id_string.clone();
        }
        let request = match build_request(document, spec, children, &request_id_string) {
            Ok(request) => request,
            Err(error) => {
                let message = format!("L{level} 摘要请求无法安全构造：{error}");
                let node = failed_node(spec, model, message.clone());
                final_groups.retain(|item| item.id != node.id);
                final_groups.push(node.clone());
                produced.push(TreeRecord::Node(node));
                outcome.error = Some(message.clone());
                outcome.failed += 1;
                material.level_failed += 1;
                material.failed += 1;
                material.level_done += 1;
                continue;
            }
        };
        let outcome_call = run_material_call(&request, cancel);
        let child_payload = summary_children_payload_chars(
            &children.iter().map(TreeRecord::as_child).collect::<Vec<_>>(),
        );
        let node_result: std::result::Result<PortableGroupSummary, String> = match outcome_call {
            DllOutcome::Completed { raw, usage } => {
                portable.usage.record(usage);
                if cancel.load(Ordering::SeqCst) {
                    bail!("已取消摘要生成并丢弃迟到结果；不写入节点");
                }
                parse_material_group(
                    &raw,
                    &spec.id,
                    level,
                    &spec.member_chapters,
                    &spec.child_ids,
                    &spec.content_hash,
                    &spec.source_ids,
                    &spec.source_fingerprint,
                    child_payload,
                    model,
                    SUMMARY_PROMPT_VERSION,
                )
                .map_err(|error| error.to_string())
            }
            DllOutcome::Failed { message, usage } => {
                portable.usage.record(usage);
                Err(format!("请求失败：{message}"))
            }
            DllOutcome::Cancelled { usage } => {
                portable.usage.record(usage);
                bail!("已取消当前摘要请求；迟到或未完成结果未写入");
            }
        };
        material.level_done += 1;
        match node_result {
            Ok(node) => {
                store.put_cached_group(&node)?;
                final_groups.retain(|item| item.id != node.id);
                final_groups.push(node.clone());
                produced.push(TreeRecord::Node(node));
                material.level_rebuilt += 1;
                material.rebuilt += 1;
                outcome.rebuilt += 1;
            }
            Err(error) => {
                if cancel.load(Ordering::SeqCst) {
                    bail!("已取消摘要生成；失败/迟到结果不写入");
                }
                let node = failed_node(spec, model, error.clone());
                final_groups.retain(|item| item.id != node.id);
                final_groups.push(node);
                outcome.error = Some(format!("L{level} 摘要未采用：{error}"));
                portable.last_error = outcome.error.clone();
                outcome.failed += 1;
                material.failed += 1;
                material.level_failed += 1;
            }
        }
        material.message = level_label(
            level,
            total,
            material.level_done,
            material.level_reused,
            material.level_rebuilt,
        );
        portable.groups = final_groups.clone();
        portable.status = IndexStatus::Partial;
        send_checkpoint(
            sender,
            store,
            job_id,
            doc_id,
            portable,
            material.done,
            material.total,
            material.reused,
            material.rebuilt,
            material.failed,
            &material.message,
            cancel,
        )?;
        send_progress(sender, job_id, doc_id, material);
    }
    portable.groups = final_groups;
    material.elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    if !outcome.levels.contains(&level) {
        outcome.levels.push(level);
    }
    outcome.max_level = outcome.max_level.max(level);
    Ok(produced)
}

fn failed_node(spec: &GroupSpec, model: &str, error: String) -> PortableGroupSummary {
    mark_failed_summary(
        spec.id.clone(),
        spec.level,
        if spec.source_ids.len() == 1 {
            spec.source_ids[0].as_str()
        } else {
            "all".into()
        },
        spec.child_ids.clone(),
        spec.member_chapters.clone(),
        spec.source_ids.clone(),
        spec.source_fingerprint.clone(),
        spec.content_hash.clone(),
        model,
        SUMMARY_PROMPT_VERSION,
        error,
    )
}

fn level_label(level: u32, total: usize, done: usize, reused: usize, rebuilt: usize) -> String {
    let kind = match level {
        1 => "章节组摘要（L1）",
        2 => "卷级摘要（L2）",
        _ => "更高层摘要",
    };
    format!(
        "正在生成{kind}：完成 {done}/{total} · 复用 {reused} · 新生成 {rebuilt}"
    )
}

/// Build every necessary parent level. A level is accepted only when its
/// frontier covers every selected chapter with a valid done node. Growth stops
/// when the serialized frontier fits `SUMMARY_TREE_TARGET_CHARS`, or at an
/// explicit depth/node/request/compression failure.
#[allow(clippy::too_many_arguments)]
pub(super) fn build_summary_tree(
    document: &Aascript,
    runtime: &IndexedContext,
    portable: &mut PortableIndex,
    store: &crate::index_store::IndexStore,
    model: &str,
    job_id: u64,
    doc_id: &str,
    cancel: &Arc<AtomicBool>,
    paused: &Arc<AtomicBool>,
    request_id: &Arc<Mutex<String>>,
    sender: &Sender<IndexJobEvent>,
    material: &mut MaterialProgress,
) -> Result<TreeOutcome> {
    let mut outcome = TreeOutcome::default();
    let base_failed = material.failed;
    let allowed_chapters = portable
        .range_chapters()
        .into_iter()
        .filter(|chapter| chapter.chunk_count > 0)
        .map(|chapter| chapter.key.clone())
        .collect::<BTreeSet<_>>();
    let allowed = allowed_chapters.iter().map(String::as_str).collect::<BTreeSet<_>>();
    if allowed.is_empty() {
        let error = "所选改编范围为空或端点失效，未生成任何摘要请求".to_owned();
        outcome.error = Some(error.clone());
        portable.last_error = Some(error);
        return Ok(outcome);
    }
    let runtime_chapters = runtime
        .chapters
        .iter()
        .filter(|chapter| allowed_chapters.contains(&chapter.key))
        .collect::<Vec<_>>();
    let mut leaves = Vec::new();
    for chapter in runtime_chapters {
        if chapter.chunks.is_empty() {
            continue;
        }
        let mut chapter_cards = Vec::new();
        let mut all_ready = true;
        for chunk in &chapter.chunks {
            let key = screenplay_core::workflow::material::material_cache_key(
                chunk,
                model,
                screenplay_core::source_index::summary::MATERIAL_PROMPT_VERSION,
                screenplay_core::source_index::chapter::CHUNK_SPEC_VERSION,
            );
            if let Some(card) = portable.cards.iter().find(|card| {
                card.chunk_key == chunk.stable_key
                    && card.content_hash == chunk.content_hash
                    && card.cache_key == key
            }) {
                chapter_cards.push(card.clone());
            } else {
                all_ready = false;
                break;
            }
        }
        if all_ready {
            leaves.extend(chapter_cards.into_iter().map(TreeRecord::Card));
        }
    }
    if leaves.is_empty() {
        let error = "选定范围尚未完成有效资料卡，未生成上层摘要；失败/缺失节点没有被假定为成功"
            .to_owned();
        outcome.error = Some(error.clone());
        portable.last_error = Some(error);
        return Ok(outcome);
    }
    let mut current = leaves;
    let mut level = 1u32;
    let mut requests = 0usize;
    let mut previous_count = current.len();
    let mut previous_chars = usize::MAX;
    loop {
        if level > SUMMARY_MAX_LEVEL {
            let error = format!(
                "摘要树达到最大深度 {SUMMARY_MAX_LEVEL}，当前摘要仍超过目标上下文预算；已暂停，不会无限递归或丢弃尾部章节"
            );
            outcome.error = Some(error.clone());
            portable.last_error = Some(error);
            outcome.failed += 1;
            break;
        }
        let produced = process_level(
            document,
            portable,
            &current,
            level,
            store,
            model,
            job_id,
            doc_id,
            cancel,
            paused,
            request_id,
            sender,
            material,
            &mut outcome,
            &mut requests,
        )?;
        if cancel.load(Ordering::SeqCst) {
            bail!("cancelled");
        }
        if outcome.error.is_some() || produced.is_empty() {
            break;
        }
        portable.groups.retain(|node| {
            node.level < level
                || node.level == level && node.is_done()
        });
        // Validate based on actual descendant chapter sets, not counts.
        let coverage = summary_tree_coverage(portable, &allowed);
        material.coverage_chapters = coverage.covered_chapters.len();
        if !coverage.complete {
            let error = format!(
                "摘要树覆盖不完整，缺少 {} 个选定章节（不会生成假定下层成功的上层摘要）；请重试失败节点或缩小范围",
                coverage.missing_chapters.len()
            );
            outcome.error = Some(error.clone());
            portable.last_error = Some(error);
            break;
        }
        let current_cost = produced
            .iter()
            .map(|record| match record {
                TreeRecord::Node(node) => serialized_node_chars(node),
                TreeRecord::Card(card) => card.summary.chars().count(),
            })
            .sum::<usize>();
        if current_cost <= SUMMARY_TREE_TARGET_CHARS {
            outcome.complete = true;
            break;
        }
        if level > 1 {
            let count_not_reduced = produced.len() >= previous_count;
            let weak_compression =
                current_cost.saturating_mul(100) > previous_chars.saturating_mul(95);
            if count_not_reduced && weak_compression {
                let error = format!(
                    "L{level} 摘要没有有效压缩（{} 个节点 / {current_cost} 字符，上一层 {} 个 / {previous_chars} 字符），已暂停，不会继续递归或丢弃后续内容",
                    produced.len(),
                    previous_count
                );
                outcome.error = Some(error.clone());
                portable.last_error = Some(error);
                outcome.failed += 1;
                break;
            }
        }
        previous_count = produced.len();
        previous_chars = current_cost;
        current = produced;
        level += 1;
    }
    if outcome.error.is_none() && !outcome.complete {
        let coverage = summary_tree_coverage(portable, &allowed);
        outcome.complete = coverage.complete
            && coverage
                .frontier_ids
                .iter()
                .filter_map(|id| portable.groups.iter().find(|node| &node.id == id))
                .map(serialized_node_chars)
                .sum::<usize>()
                <= SUMMARY_TREE_TARGET_CHARS;
        if !outcome.complete {
            let error = "摘要树未能在安全上限内达到完整且预算内的覆盖；已暂停，请缩小范围或重试"
                .to_owned();
            outcome.error = Some(error.clone());
            portable.last_error = Some(error);
        }
    }
    // Persist the final frontier/status before the terminal event. Failed nodes
    // stay visible for retry but are never selected as usable summaries.
    portable.groups = portable
        .groups
        .iter()
        .filter(|node| {
            node.is_done()
                && node.protocol_version == SUMMARY_PROTOCOL_VERSION
                && node.member_chapters.iter().all(|key| allowed_chapters.contains(key))
                || node.status == TaskStatus::Failed
                    && node.protocol_version == SUMMARY_PROTOCOL_VERSION
                    && node.member_chapters.iter().all(|key| allowed_chapters.contains(key))
        })
        .cloned()
        .collect();
    let final_coverage = summary_tree_coverage(portable, &allowed);
    outcome.complete = outcome.error.is_none() && final_coverage.complete;
    if let Some(error) = &outcome.error {
        portable.last_error = Some(error.clone());
    }
    material.max_level = outcome.max_level;
    material.coverage_chapters = final_coverage.covered_chapters.len();
    material.total_chapters = allowed_chapters.len();
    material.failed = base_failed.saturating_add(outcome.failed);
    Ok(outcome)
}
