//! Deterministic workflow transitions, validation, adoption and recovery.
//!
//! Public mutating entry points clone the document first and return a new
//! document only on success. The UI worker validates a response against its
//! snapshot, then the UI applies it through [`apply_model_output`] before the
//! same transaction is saved. A failed validation, stale basis or save never
//! leaves a half-applied candidate in the session.

use super::dto::*;
use super::prompt::{PromptPlan, build_prompt, output_constraint, scene_order};
use super::source::WorkflowSources;
use super::state::*;
use super::{
    MAX_AUTO_REVISIONS, MAX_SOURCE_CHARS, RepairHint, WORKFLOW_MAX_BLOCKS, WorkflowError,
};
use crate::artifact::*;
use crate::document::{Aascript, next_id};
use aa_agent_api::{ContextBundle, ServerUsage, SingleStageRequest, StructuredPrompt};
use serde::Serialize;
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static RUN_COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn new_run_id() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    let counter = RUN_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("wf-{}-{millis}-{counter}", std::process::id())
}

#[derive(Clone, Debug)]
pub enum ValidatedOutput {
    Analysis(AnalysisDraft),
    Outline(OutlineDraft),
    Plan(PlanDraft),
    Scene(SceneDraft),
    Revision(SceneDraft),
    Audit(AuditDraft),
    Ledger(LedgerDraft),
}

impl ValidatedOutput {
    pub fn action_kind(&self) -> &'static str {
        match self {
            Self::Analysis(_) => "analysis",
            Self::Outline(_) => "outline",
            Self::Plan(_) => "plan",
            Self::Scene(_) => "scene",
            Self::Revision(_) => "revision",
            Self::Audit(_) => "audit",
            Self::Ledger(_) => "ledger",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidationReport {
    pub changed_scenes: Vec<String>,
    pub ledger_changed: bool,
    pub paused: bool,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct ApplyReport {
    pub phase: WorkflowPhase,
    pub message: String,
}

#[derive(Serialize)]
struct SceneDependency<'a> {
    kind: InputKind,
    input: &'a InputSpec,
    language: &'a str,
    title: &'a str,
    bible: &'a Bible,
    characters: Vec<&'a Character>,
    locations: Vec<&'a Location>,
    events: Vec<V>,
    threads: Vec<V>,
    scene_title: &'a str,
    plan: &'a ScenePlan,
}

/// Any edit changes this token; a result generated from an older snapshot is
/// never applied to a newer document.
pub fn document_version(document: &Aascript) -> String {
    hash_value(document, b"AnimationAgentWorkflowDocumentV1\0")
}

pub fn input_fingerprint(document: &Aascript) -> String {
    let input = &document.header().input;
    let source_meta = input
        .source_refs
        .iter()
        .map(|id| {
            document
                .sources
                .materials
                .iter()
                .find(|material| &material.id == id)
                .map(|material| {
                    let content_hash = material.content.as_ref().map(|text| {
                        Sha256::digest(text.as_bytes())
                            .iter()
                            .map(|byte| format!("{byte:02x}"))
                            .collect::<String>()
                    });
                    json!({
                        "id": material.id,
                        "title": material.title,
                        "external": material.external_reference,
                        "contentHash": content_hash,
                    })
                })
        })
        .collect::<Vec<_>>();
    let mut basis = json!({
            "kind": input.kind,
            "ingest": input.ingest,
            "brief": input.brief,
            "sourceRefs": input.source_refs,
            "sources": source_meta,
            "constraints": input.constraints,
            "target": input.target,
            "language": document.header().language,
            "style": document.bible.style,
            "worldRules": document.bible.world_rules,
        });
    if let Some(binding) = document.header().extra.get(crate::serial::CHILD) {
        basis["serialEpisode"] = binding.clone();
    }
    hash_value(
        &basis,
        b"AnimationAgentWorkflowInputV1\0",
    )
}

pub fn outline_fingerprint(document: &Aascript) -> String {
    let workflow = &document.header().workflow;
    let events = document
        .plot
        .events
        .iter()
        .map(|event| {
            json!({
                "id": event.id,
                "participants": event.participants,
                "causes": event.causes,
                "effects": event.effects,
                "reason": event.reason,
                "consequence": event.consequence,
                "importance": event.importance,
                "status": event.status,
                "mergeTarget": event.merge_target,
                "origin": event.origin,
                "evidence": event.evidence,
            })
        })
        .collect::<Vec<_>>();
    let threads = document
        .plot
        .threads
        .iter()
        .map(|thread| {
            json!({
                "id": thread.id,
                "kind": thread.kind,
                "title": thread.title,
                "description": thread.description,
                "relatedEvents": thread.related_events,
                "origin": thread.origin,
                "evidence": thread.evidence,
            })
        })
        .collect::<Vec<_>>();
    hash_value(
        &json!({
            "title": document.title(),
            "kind": document.header().input.kind,
            "language": document.header().language,
            "constraints": document.header().input.constraints,
            "target": document.header().input.target,
            "bible": document.bible,
            "entities": document.entities,
            "events": events,
            "threads": threads,
            "outlineRelations": workflow.outline_relations,
            "episodes": document.header().episodes.iter().map(|episode| episode.id.clone()).collect::<Vec<_>>(),
        }),
        b"AnimationAgentWorkflowOutlineV1\0",
    )
}

pub fn plan_fingerprint(document: &Aascript) -> String {
    let scenes = scene_order(document);
    let mut ordered = document.scenes.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|scene| scenes.get(&scene.id).copied().unwrap_or(usize::MAX));
    let value = ordered
        .iter()
        .map(|scene| {
            json!({
                "id": scene.id,
                "episodeId": scene.episode_id,
                "order": scene.order,
                "title": scene.title,
                "plan": scene.plan,
            })
        })
        .collect::<Vec<_>>();
    hash_value(&value, b"AnimationAgentWorkflowPlanV1\0")
}

/// Upstream facts used by one scene. Mutable story state (ledger, accepted
/// text, later event occurrence, relation changes) is deliberately excluded so
/// committing one scene does not invalidate every later scene.
pub fn scene_dependency_fingerprint(document: &Aascript, scene_id: &str) -> String {
    let Some(scene) = document.scene(scene_id) else {
        return String::new();
    };
    let mut ids = BTreeSet::new();
    for id in &scene.plan.cast {
        ids.insert(id.clone());
    }
    for beat in &scene.plan.beats {
        for id in &beat.who {
            ids.insert(id.clone());
        }
    }
    for event in &document.plot.events {
        if scene.plan.event_ids.contains(&event.id) {
            for id in &event.participants {
                if document.character(id).is_some() {
                    ids.insert(id.clone());
                }
            }
        }
    }
    let characters = ids
        .iter()
        .filter_map(|id| document.character(id))
        .collect::<Vec<_>>();
    let locations = scene
        .plan
        .location_id
        .as_ref()
        .and_then(|id| document.entities.locations.iter().find(|location| &location.id == id))
        .into_iter()
        .collect::<Vec<_>>();
    let events = scene
        .plan
        .event_ids
        .iter()
        .filter_map(|id| document.plot.events.iter().find(|event| &event.id == id))
        .map(|event| {
            json!({
                "id": event.id,
                "participants": event.participants,
                "causes": event.causes,
                "effects": event.effects,
                "reason": event.reason,
                "consequence": event.consequence,
                "importance": event.importance,
                "origin": event.origin,
                "evidence": event.evidence,
            })
        })
        .collect::<Vec<_>>();
    let threads = scene
        .plan
        .thread_ids
        .iter()
        .filter_map(|id| document.plot.threads.iter().find(|thread| &thread.id == id))
        .map(|thread| {
            json!({
                "id": thread.id,
                "kind": thread.kind,
                "title": thread.title,
                "description": thread.description,
                "relatedEvents": thread.related_events,
                "origin": thread.origin,
                "evidence": thread.evidence,
            })
        })
        .collect::<Vec<_>>();
    let mut plan = scene.plan.clone();
    plan.context_version.clear();
    let value = SceneDependency {
        kind: document.header().input.kind,
        input: &document.header().input,
        language: &document.header().language,
        title: document.title(),
        bible: &document.bible,
        characters,
        locations,
        events,
        threads,
        scene_title: &scene.title,
        plan: &plan,
    };
    hash_value(&value, b"AnimationAgentWorkflowSceneV1\0")
}

fn hash_value<T: Serialize>(value: &T, domain: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(domain);
    match serde_json::to_vec(value) {
        Ok(bytes) => hasher.update(bytes),
        Err(error) => hasher.update(error.to_string().as_bytes()),
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Build one validated, capability-gated request. Returns a new document
/// because scheduling records the in-flight action and a unique request ID.
pub fn schedule_next(
    document: &Aascript,
    sources: &WorkflowSources,
) -> Result<(Aascript, Option<WorkflowCall>), WorkflowError> {
    let mut next = document.clone();
    let call = schedule_in_place(&mut next, sources)?;
    Ok((next, call))
}

fn schedule_in_place(
    document: &mut Aascript,
    sources: &WorkflowSources,
) -> Result<Option<WorkflowCall>, WorkflowError> {
    if document.header().workflow.in_flight.is_some() {
        return Err(WorkflowError::InvalidPhase(
            "当前阶段仍有模型请求在进行".into(),
        ));
    }
    let phase = document.header().workflow.phase;
    let action = match phase {
        WorkflowPhase::Preparing | WorkflowPhase::GeneratingOutline | WorkflowPhase::GeneratingPlan => {
            match phase {
                WorkflowPhase::Preparing => Some(WorkflowAction::GenerateAnalysis),
                WorkflowPhase::GeneratingOutline => Some(WorkflowAction::GenerateOutline),
                WorkflowPhase::GeneratingPlan => Some(WorkflowAction::GeneratePlan),
                _ => None,
            }
        }
        WorkflowPhase::WritingScene => {
            let target = document
                .header()
                .workflow
                .target_scene_id
                .clone()
                .filter(|id| document.scene(id).is_some());
            let target = match target {
                Some(id) => Some(id),
                None => choose_next_scene(document),
            };
            match target {
                Some(id) => {
                    {
                        let workflow = &mut document.header_mut().workflow;
                        workflow.target_scene_id = Some(id.clone());
                        workflow.revision_attempts = 0;
                        workflow.touch();
                    }
                    Some(WorkflowAction::WriteScene { scene_id: id })
                }
                None => {
                    complete_workflow(document, "所有场次均已采纳")?;
                    return Ok(None);
                }
            }
        }
        WorkflowPhase::ValidatingScene => {
            let scene_id = target_scene(document)?;
            document
                .header_mut()
                .workflow
                .transition(WorkflowPhase::ReviewingScene)
                .map_err(WorkflowError::InvalidTransition)?;
            Some(WorkflowAction::ReviewScene { scene_id })
        }
        WorkflowPhase::ReviewingScene => Some(WorkflowAction::ReviewScene {
            scene_id: target_scene(document)?,
        }),
        WorkflowPhase::RevisingScene => Some(WorkflowAction::ReviseScene {
            scene_id: target_scene(document)?,
        }),
        WorkflowPhase::ExtractingLedger => Some(WorkflowAction::ExtractLedger {
            scene_id: target_scene(document)?,
        }),
        _ => None,
    };
    let Some(action) = action else {
        document.header_mut().workflow.clear_in_flight();
        return Ok(None);
    };
    let plan = build_prompt(&action, document, sources, None)?;
    let mut request = make_request(document, action.clone(), &plan, format!("sp03-{}-{}", document.header().workflow.run_id, document.header().workflow.request_sequence.saturating_add(1)))?;
    {
        let workflow = &mut document.header_mut().workflow;
        workflow.in_flight = Some(action.clone());
        workflow.request_sequence = workflow.request_sequence.saturating_add(1);
        workflow.format_attempts = 0;
        workflow.last_error = None;
        workflow.interaction = None;
        workflow.last_context = Some(plan.manifest.clone());
        workflow.touch();
    }
    sync_coarse(document);
    let version = document_version(document);
    request.input_version = version.clone();
    request
        .validate()
        .map_err(|message| WorkflowError::Invalid(message))?;
    let basis = WorkflowBasis {
        run_id: document.header().workflow.run_id.clone(),
        document_version: version,
        action: action.clone(),
    };
    let evidence_scope = plan.evidence_scope.clone();
    Ok(Some(WorkflowCall {
        request,
        action,
        contract: plan.contract,
        basis,
        manifest: plan.manifest,
        sources: sources.descriptors(),
        evidence_scope,
    }))
}

fn make_request(
    document: &Aascript,
    action: WorkflowAction,
    plan: &PromptPlan,
    request_id: String,
) -> Result<SingleStageRequest, WorkflowError> {
    Ok(SingleStageRequest {
        request_id,
        document_id: document.header().id.clone(),
        input_version: String::new(),
        stage: action.stage(),
        context: ContextBundle::default(),
        question: plan.question.clone(),
        output: output_constraint(document, plan.max_chars),
        structured: Some(StructuredPrompt {
            contract: plan.contract.name().into(),
            version: plan.contract.version(),
            system: plan.system.clone(),
            input: plan.input.clone(),
            schema: plan.schema.clone(),
        }),
    })
}

/// Build a bounded repair request with a fresh request ID. Used after a JSON
/// contract failure; it does not mutate workflow state.
pub fn build_repair_call(
    call: &WorkflowCall,
    document: &Aascript,
    sources: &WorkflowSources,
    repair: &RepairHint,
    attempt: u32,
) -> Result<WorkflowCall, WorkflowError> {
    let plan = build_prompt(&call.action, document, sources, Some(repair))?;
    let mut request = make_request(
        document,
        call.action.clone(),
        &plan,
        format!("{}-repair{attempt}", call.request.request_id),
    )?;
    request.input_version = call.basis.document_version.clone();
    request
        .validate()
        .map_err(|message| WorkflowError::Invalid(message))?;
    Ok(WorkflowCall {
        request,
        action: call.action.clone(),
        contract: call.contract,
        basis: call.basis.clone(),
        manifest: plan.manifest,
        sources: sources.descriptors(),
        evidence_scope: plan.evidence_scope.clone(),
    })
}

fn choose_next_scene(document: &Aascript) -> Option<String> {
    let order = scene_order(document);
    let mut scenes = document.scenes.iter().collect::<Vec<_>>();
    scenes.sort_by_key(|scene| order.get(&scene.id).copied().unwrap_or(usize::MAX));
    scenes
        .into_iter()
        .find(|scene| scene.stale || !(scene.status.is_accepted() && scene.accepted.is_some()))
        .map(|scene| scene.id.clone())
}

fn target_scene(document: &Aascript) -> Result<String, WorkflowError> {
    document
        .header()
        .workflow
        .target_scene_id
        .clone()
        .filter(|id| document.scene(id).is_some())
        .ok_or_else(|| WorkflowError::InvalidPhase("当前阶段缺少目标场次".into()))
}

fn complete_workflow(document: &mut Aascript, reason: &str) -> Result<(), WorkflowError> {
    let ledger_revision = document.header().ledger_revision;
    document
        .header_mut()
        .workflow
        .transition(WorkflowPhase::Completed)
        .map_err(WorkflowError::InvalidTransition)?;
    {
        let workflow = &mut document.header_mut().workflow;
        workflow.in_flight = None;
        workflow.interaction = None;
        workflow.target_scene_id = None;
        workflow.clear_in_flight();
        workflow.set_checkpoint_at(ledger_revision, reason);
    }
    sync_coarse(document);
    Ok(())
}

fn sync_coarse(document: &mut Aascript) {
    let phase = document.header().workflow.phase;
    document.header_mut().workflow_stage = phase.coarse();
}

pub fn synchronize(document: &Aascript) -> Result<(Aascript, InvalidationReport), WorkflowError> {
    let mut next = document.clone();
    let mut changed = Vec::new();
    let mut removed_ledger = false;
    if next
        .scenes
        .iter()
        .all(|scene| scene.plan.context_version.is_empty())
    {
        return Ok((next, InvalidationReport {
            changed_scenes: Vec::new(),
            ledger_changed: false,
            paused: false,
            message: "没有已绑定上下文的场次".into(),
        }));
    }
    let scene_ids = next.scenes.iter().map(|scene| scene.id.clone()).collect::<Vec<_>>();
    for scene_id in scene_ids {
        let stored = next
            .scene(&scene_id)
            .map(|scene| scene.plan.context_version.clone())
            .unwrap_or_default();
        if stored.is_empty() {
            continue;
        }
        let current = scene_dependency_fingerprint(&next, &scene_id);
        if current == stored {
            continue;
        }
        let Some(scene) = next.scene_mut(&scene_id) else { continue; };
        let accepted = scene.status.is_accepted() && scene.accepted.is_some();
        if accepted {
            if !scene.stale {
                scene.stale = true;
                removed_ledger = true;
            }
            if scene.continuity.is_some() {
                scene.continuity = None;
            }
        } else {
            if scene.status != SceneStatus::Stale {
                scene.status = SceneStatus::Stale;
            }
            scene.stale = true;
            scene.audit = AuditState {
                status: AuditStatus::NotAudited,
                note: "上游事实已变化，需要重新生成并审校".into(),
                ..Default::default()
            };
            scene.continuity = None;
        }
        changed.push(scene_id);
    }
    if !changed.is_empty() {
        if removed_ledger {
            let stale = next
                .scenes
                .iter()
                .filter(|scene| scene.stale)
                .map(|scene| scene.id.clone())
                .collect::<HashSet<_>>();
            let before = next.ledger.entries.len();
            next.ledger
                .entries
                .retain(|entry| !stale.contains(&entry.scene_id));
            if next.ledger.entries.len() != before {
                next.ledger.revision = next.ledger.revision.saturating_add(1);
                next.header_mut().ledger_revision = next.ledger.revision;
                next.header_mut().revision = next.header_mut().revision.saturating_add(1);
            }
        }
        let first = changed
            .iter()
            .find(|id| next.scene(id).is_some())
            .cloned();
        let ledger_revision = next.header().ledger_revision;
        let workflow = &mut next.header_mut().workflow;
        if workflow.phase != WorkflowPhase::Idle && workflow.phase != WorkflowPhase::Cancelled {
            if workflow.phase != WorkflowPhase::Paused {
                workflow.pause_phase = Some(WorkflowPhase::WritingScene);
                workflow
                    .transition(WorkflowPhase::Paused)
                    .map_err(WorkflowError::InvalidTransition)?;
            } else {
                workflow.pause_phase = Some(WorkflowPhase::WritingScene);
            }
            workflow.in_flight = None;
            workflow.target_scene_id = first;
            workflow.interaction = Some(
                InteractionRequest::new(
                    InteractionKind::UpstreamChanged,
                    "上游事实已变化，受影响场次已标记过期",
                )
                .with_detail("已保留原有文本供对比；旧场次的连续性账本条目不再作为上下文。继续后从第一个受影响场次重新生成/审校。")
                .with_options(&["resume", "stop"]),
            );
            workflow.set_checkpoint_at(
                ledger_revision,
                "上游事实变化后标记受影响场次过期",
            );
            workflow.touch();
        } else if workflow.phase == WorkflowPhase::Completed {
            // A completed delivery no longer matches its accepted scenes after
            // an upstream edit; require an explicit resume decision.
            if let Ok(()) = workflow.transition(WorkflowPhase::Paused) {
                workflow.pause_phase = Some(WorkflowPhase::WritingScene);
                workflow.in_flight = None;
                workflow.target_scene_id = changed.first().cloned();
                workflow.interaction = Some(
                    InteractionRequest::new(
                        InteractionKind::UpstreamChanged,
                        "已完成剧本的上游事实已变化",
                    )
                    .with_detail("受影响场次已标记过期；确认后可只重新生成受影响的位置。")
                    .with_options(&["resume", "stop"]),
                );
            }
            workflow.set_checkpoint_at(
                ledger_revision,
                "上游事实变化后标记受影响场次过期",
            );
            workflow.touch();
        }
    }
    if changed.is_empty() {
        return Ok((
            next,
            InvalidationReport {
                message: "未发现受影响场次".into(),
                changed_scenes: Vec::new(),
                ledger_changed: false,
                paused: false,
            },
        ));
    }
    if next.header().workflow.interaction.as_ref().is_some_and(|interaction| {
        interaction.kind == InteractionKind::UpstreamChanged
    }) {
        sync_coarse(&mut next);
    }
    next.sync_script_index();
    let paused = next
        .header()
        .workflow
        .interaction
        .as_ref()
        .is_some_and(|interaction| interaction.kind == InteractionKind::UpstreamChanged);
    Ok((
        next,
        InvalidationReport {
            message: if changed.is_empty() {
                "未发现受影响场次".into()
            } else {
                format!("已将 {} 个受影响场次标记为过期", changed.len())
            },
            changed_scenes: changed,
            ledger_changed: removed_ledger,
            paused,
        },
    ))
}

/// Invalidate only scenes whose source evidence could not be uniquely
/// relocated after an explicitly rebuilt source index. Other accepted scenes
/// and their ledger entries remain untouched. The stale ledger rows are
/// excluded by every context assembler and by SP04's accepted-version check.
pub fn invalidate_source_scenes(
    document: &Aascript,
    affected: &[String],
    detail: &str,
) -> Result<(Aascript, InvalidationReport), WorkflowError> {
    let mut next = document.clone();
    let affected = affected
        .iter()
        .filter(|id| next.scene(id).is_some())
        .cloned()
        .collect::<BTreeSet<_>>();
    let mut changed = Vec::new();
    let mut removed_ledger = false;
    for scene_id in &affected {
        let Some(scene) = next.scene_mut(scene_id) else {
            continue;
        };
        let accepted = scene.status.is_accepted() && scene.accepted.is_some();
        if accepted {
            if !scene.stale {
                scene.stale = true;
                removed_ledger = true;
            }
            scene.continuity = None;
            changed.push(scene_id.clone());
        } else {
            scene.status = SceneStatus::Stale;
            scene.stale = true;
            scene.audit = AuditState {
                status: AuditStatus::NotAudited,
                note: "来源证据变化且无法唯一定位，需要重新整理并审校".into(),
                ..Default::default()
            };
            scene.continuity = None;
            changed.push(scene_id.clone());
        }
    }
    if changed.is_empty() {
        return Ok((
            next,
            InvalidationReport {
                changed_scenes: Vec::new(),
                ledger_changed: false,
                paused: false,
                message: "来源变化未影响任何场次证据".into(),
            },
        ));
    }
    if removed_ledger {
        let stale = next
            .scenes
            .iter()
            .filter(|scene| scene.stale)
            .map(|scene| scene.id.clone())
            .collect::<HashSet<_>>();
        let before = next.ledger.entries.len();
        next.ledger
            .entries
            .retain(|entry| !stale.contains(&entry.scene_id));
        if next.ledger.entries.len() != before {
            next.ledger.revision = next.ledger.revision.saturating_add(1);
            next.header_mut().ledger_revision = next.ledger.revision;
            next.header_mut().revision = next.header_mut().revision.saturating_add(1);
        }
    }
    let ledger_revision = next.header().ledger_revision;
    let workflow = &mut next.header_mut().workflow;
    let phase = workflow.phase;
    if !matches!(
        phase,
        WorkflowPhase::Idle | WorkflowPhase::Cancelled | WorkflowPhase::Paused
    ) {
        if phase == WorkflowPhase::Completed {
            let _ = workflow.transition(WorkflowPhase::Paused);
        } else if phase.is_model_phase() || phase.is_waiting() {
            workflow.pause_phase = Some(WorkflowPhase::WritingScene);
            let _ = workflow.transition(WorkflowPhase::Paused);
        }
        workflow.pause_phase = Some(WorkflowPhase::WritingScene);
        workflow.in_flight = None;
        workflow.target_scene_id = changed.first().cloned();
        workflow.interaction = Some(
            InteractionRequest::new(
                InteractionKind::UpstreamChanged,
                "来源变化后部分场次的证据无法唯一定位",
            )
            .with_detail(detail)
            .with_options(&["resume", "stop"]),
        );
        workflow.set_checkpoint_at(ledger_revision, "来源变化：仅受影响场次过期");
        workflow.touch();
    }
    sync_coarse(&mut next);
    next.sync_script_index();
    Ok((
        next,
        InvalidationReport {
            message: format!("来源变化：{} 个受影响场次标记为过期", changed.len()),
            changed_scenes: changed,
            ledger_changed: removed_ledger,
            paused: true,
        },
    ))
}

/// Invalidate a scene's audit when its candidate text changed. The caller has
/// already bumped the draft revision. This never touches an accepted version.
pub fn note_draft_edited(
    document: &Aascript,
    scene_id: &str,
) -> Result<(Aascript, bool), WorkflowError> {
    let mut next = document.clone();
    let Some(scene) = next.scene(scene_id) else {
        return Err(WorkflowError::Invalid(format!("找不到目标场次：{scene_id}")));
    };
    let Some(draft) = &scene.draft else {
        return Ok((next, false));
    };
    if scene.audit.audited_revision == Some(draft.revision) {
        return Ok((next, false));
    }
    {
        let scene = next.scene_mut(scene_id).expect("checked");
        scene.audit = AuditState {
            status: AuditStatus::NotAudited,
            note: "候选稿已修改，旧审校结果失效".into(),
            ..Default::default()
        };
        scene.continuity = None;
        if !scene.status.is_accepted() && !scene.draft.as_ref().is_some_and(|draft| draft.blocks.is_empty()) {
            scene.status = SceneStatus::Drafted;
        }
    }
    let ledger_revision = next.header().ledger_revision;
    let workflow = &mut next.header_mut().workflow;
    let target = workflow.target_scene_id.as_deref() == Some(scene_id);
    let mut changed = true;
    if target
        && matches!(
            workflow.phase,
            WorkflowPhase::AwaitingSceneAcceptance
                | WorkflowPhase::WritingScene
                | WorkflowPhase::ValidatingScene
                | WorkflowPhase::ReviewingScene
                | WorkflowPhase::RevisingScene
                | WorkflowPhase::ExtractingLedger
        )
        && workflow.phase != WorkflowPhase::Paused
    {
        workflow.pause_phase = Some(WorkflowPhase::ReviewingScene);
        workflow.in_flight = None;
        if workflow.phase != WorkflowPhase::Paused {
            workflow
                .transition(WorkflowPhase::Paused)
                .map_err(WorkflowError::InvalidTransition)?;
        }
        workflow.interaction = Some(
            InteractionRequest::new(
                InteractionKind::RevalidationRequired,
                "候选稿已修改，需要重新审校",
            )
            .with_detail("旧审校结果和连续性建议已失效；确认后从本场重新审校开始，不会自动发起付费请求。")
            .with_scene(Some(scene_id.to_owned()))
            .with_options(&["resume", "regenerate_scene", "stop"]),
        );
        changed = true;
    }
    if changed {
        workflow.touch();
        workflow.set_checkpoint_at(ledger_revision, "候选稿人工修改后失效审校");
    }
    if changed {
        sync_coarse(&mut next);
        next.sync_script_index();
    }
    Ok((next, changed))
}

pub fn parse_and_validate(
    action: WorkflowAction,
    raw: &str,
    document: &Aascript,
    sources: &WorkflowSources,
    max_chars: u32,
) -> Result<ValidatedOutput, WorkflowError> {
    parse_and_validate_inner(action, raw, document, sources, max_chars, None)
}

/// Parse and validate a model answer against the exact allowed-chunk scope
/// carried by the call. Raw chunk evidence is resolved by Rust before the
/// existing typed validators run.
pub fn parse_and_validate_for_call(
    call: &WorkflowCall,
    raw: &str,
    document: &Aascript,
    sources: &WorkflowSources,
    max_chars: u32,
) -> Result<ValidatedOutput, WorkflowError> {
    let scoped = sources.with_scope(call.evidence_scope.clone());
    let scope = scoped.scope.as_deref();
    parse_and_validate_inner(
        call.action.clone(),
        raw,
        document,
        &scoped,
        max_chars,
        scope,
    )
}

fn parse_and_validate_inner(
    action: WorkflowAction,
    raw: &str,
    document: &Aascript,
    sources: &WorkflowSources,
    max_chars: u32,
    scope: Option<&crate::source_index::EvidenceScope>,
) -> Result<ValidatedOutput, WorkflowError> {
    let raw = raw.trim();
    if raw.chars().count() > max_chars as usize {
        return Err(WorkflowError::Output(format!(
            "输出 {} 字符，超过本阶段上限 {max_chars}",
            raw.chars().count()
        )));
    }
    let value = extract_object(raw).map_err(WorkflowError::Output)?;
    let kind = document.header().input.kind;
    let (version, output) = match action {
        WorkflowAction::GenerateAnalysis => {
            let draft: AnalysisDraft = decode_dto(value)?;
            let version = draft.version;
            validate_analysis(&draft, document)?;
            (version, ValidatedOutput::Analysis(draft))
        }
        WorkflowAction::GenerateOutline => {
            let draft: OutlineDraft = decode_dto(value)?;
            let version = draft.version;
            let mut output = ValidatedOutput::Outline(draft);
            super::indexed::normalize_output_evidence(&mut output, scope)?;
            if let ValidatedOutput::Outline(draft) = &output {
                validate_outline(draft, document, kind, sources)?;
            }
            (version, output)
        }
        WorkflowAction::GeneratePlan => {
            let draft: PlanDraft = decode_dto(value)?;
            let version = draft.version;
            let mut output = ValidatedOutput::Plan(draft);
            super::indexed::normalize_output_evidence(&mut output, scope)?;
            if let ValidatedOutput::Plan(draft) = &output {
                validate_plan(draft, document, kind, sources)?;
            }
            (version, output)
        }
        WorkflowAction::WriteScene { scene_id } => {
            let draft: SceneDraft = decode_dto(value)?;
            let version = draft.version;
            let mut output = ValidatedOutput::Scene(draft);
            super::indexed::normalize_output_evidence(&mut output, scope)?;
            if let ValidatedOutput::Scene(draft) = &output {
                validate_scene_draft(draft, document, &scene_id, kind, sources, false)?;
            }
            (version, output)
        }
        WorkflowAction::ReviewScene { scene_id } => {
            let draft: AuditDraft = decode_dto(value)?;
            let version = draft.version;
            validate_audit(&draft, document, &scene_id)?;
            (version, ValidatedOutput::Audit(draft))
        }
        WorkflowAction::ReviseScene { scene_id } => {
            let draft: SceneDraft = decode_dto(value)?;
            let version = draft.version;
            let mut output = ValidatedOutput::Revision(draft);
            super::indexed::normalize_output_evidence(&mut output, scope)?;
            if let ValidatedOutput::Revision(draft) = &output {
                validate_scene_draft(draft, document, &scene_id, kind, sources, true)?;
            }
            (version, output)
        }
        WorkflowAction::ExtractLedger { scene_id } => {
            let draft: LedgerDraft = decode_dto(value)?;
            let version = draft.version;
            let mut output = ValidatedOutput::Ledger(draft);
            super::indexed::normalize_output_evidence(&mut output, scope)?;
            if let ValidatedOutput::Ledger(draft) = &output {
                validate_ledger(draft, document, &scene_id, kind, sources)?;
            }
            (version, output)
        }
    };
    if version != DTO_VERSION {
        return Err(WorkflowError::Output(format!(
            "不支持的结构版本 {version}，当前支持 {DTO_VERSION}"
        )));
    }
    Ok(output)
}

fn decode_dto<T: serde::de::DeserializeOwned>(value: V) -> Result<T, WorkflowError> {
    serde_json::from_value(value).map_err(|error| WorkflowError::Output(error.to_string()))
}

pub(crate) fn extract_object(raw: &str) -> Result<V, String> {
    if raw.is_empty() {
        return Err("模型返回空内容".into());
    }
    let stripped = if let Some(rest) = raw.strip_prefix("```") {
        let (head, body) = rest
            .split_once('\n')
            .ok_or_else(|| "代码围栏不完整".to_owned())?;
        let head = head.trim();
        if !(head.is_empty() || head.eq_ignore_ascii_case("json")) {
            return Err("只接受 json 代码围栏".into());
        }
        let mut body = body.trim_end();
        let mut closed = false;
        if let Some(without) = body.strip_suffix("```") {
            body = without.trim_end();
            closed = true;
        }
        if !closed {
            return Err("代码围栏未完整闭合".into());
        }
        if body.contains("```") {
            return Err("模型输出包含多个代码围栏".into());
        }
        body.trim()
    } else {
        raw
    };
    if !stripped.starts_with('{') || !stripped.ends_with('}') {
        return Err("必须是一个完整 JSON 对象，不能夹带说明文字".into());
    }
    let value: V = serde_json::from_str(stripped).map_err(|error| format!("JSON 格式错误：{error}"))?;
    if !value.is_object() {
        return Err("JSON 顶层必须是对象".into());
    }
    Ok(value)
}

fn validate_analysis(draft: &AnalysisDraft, document: &Aascript) -> Result<(), WorkflowError> {
    if draft.version != DTO_VERSION {
        return Err(WorkflowError::Output(format!(
            "不支持的分析版本 {}",
            draft.version
        )));
    }
    if draft.input_kind != document.header().input.kind {
        return Err(WorkflowError::Output("分析结果的输入类型与文档不一致".into()));
    }
    for (label, value) in [
        ("summary", &draft.summary),
        ("coreConflict", &draft.core_conflict),
        ("theme", &draft.theme),
        ("notes", &draft.notes),
    ] {
        if value.trim().is_empty() {
            return Err(WorkflowError::Output(format!("分析结果的 {label} 为空")));
        }
    }
    for constraint in &draft.constraints {
        if constraint.text.trim().is_empty() {
            return Err(WorkflowError::Output("分析结果包含空约束".into()));
        }
    }
    for conflict in &draft.conflicts {
        check_conflict(conflict)?;
    }
    Ok(())
}

fn check_conflict(conflict: &ConflictDraft) -> Result<(), WorkflowError> {
    if conflict.title.trim().is_empty() || conflict.detail.trim().is_empty() {
        return Err(WorkflowError::Output("冲突缺少标题或说明".into()));
    }
    Ok(())
}

fn validate_outline(
    draft: &OutlineDraft,
    document: &Aascript,
    kind: InputKind,
    sources: &WorkflowSources,
) -> Result<(), WorkflowError> {
    if document.header().extra.contains_key(crate::serial::CHILD) && draft.episodes.len() != 1 {
        return Err(WorkflowError::Output("连载分集只允许生成一集".into()));
    }
    if draft.version != DTO_VERSION {
        return Err(WorkflowError::Output(format!("不支持的提纲版本 {}", draft.version)));
    }
    for (label, value) in [
        ("title", &draft.title),
        ("logline", &draft.logline),
        ("premise", &draft.premise),
        ("theme", &draft.theme),
        ("mainConflict", &draft.main_conflict),
        ("ending", &draft.ending),
        ("outline", &draft.outline),
        ("style.summary", &draft.style.summary),
    ] {
        if value.trim().is_empty() {
            return Err(WorkflowError::Output(format!("提纲的 {label} 为空")));
        }
    }
    if draft.characters.is_empty() {
        return Err(WorkflowError::Output("提纲没有人物，属于空结果".into()));
    }
    if draft.episodes.is_empty() {
        return Err(WorkflowError::Output("提纲没有分集，属于空结果".into()));
    }
    if draft.events.is_empty() {
        return Err(WorkflowError::Output("提纲没有关键事件，属于空结果".into()));
    }
    let mut names = HashSet::new();
    for character in &draft.characters {
        let name = character.name.trim();
        if name.is_empty() {
            return Err(WorkflowError::Output("人物缺少姓名".into()));
        }
        if !names.insert(name.to_owned()) {
            return Err(WorkflowError::Output(format!("人物姓名重复：{name}")));
        }
        for (label, value) in [
            ("identity", &character.identity),
            ("description", &character.description),
            ("arcStart", &character.arc_start),
            ("arcEnd", &character.arc_end),
        ] {
            if value.trim().is_empty() {
                return Err(WorkflowError::Output(format!(
                    "人物 {name} 的 {label} 为空"
                )));
            }
        }
        for fact in &character.facts {
            validate_fact_draft(fact, kind, sources, &format!("人物 {name}"))?;
        }
    }
    for (label, entities) in [
        ("地点", &draft.locations),
        ("组织", &draft.organizations),
        ("道具", &draft.props),
    ] {
        let mut seen = HashSet::new();
        for entity in entities {
            if entity.name.trim().is_empty() {
                return Err(WorkflowError::Output(format!("{label}缺少名称")));
            }
            if !seen.insert(entity.name.trim().to_owned()) {
                return Err(WorkflowError::Output(format!("{label}名称重复：{}", entity.name)));
            }
            for fact in &entity.facts {
                validate_fact_draft(fact, kind, sources, &format!("{label} {}", entity.name))?;
            }
        }
    }
    for rule in &draft.world_rules {
        if rule.text.trim().is_empty() {
            return Err(WorkflowError::Output("世界规则为空".into()));
        }
        validate_origin(kind, rule.origin, &rule.evidence, sources, &rule.text, "世界规则")?;
    }
    for relation in &draft.relations {
        if !names.contains(relation.from.trim()) || !names.contains(relation.to.trim()) {
            return Err(WorkflowError::Output(format!(
                "关系引用了不存在的人物：{} → {}",
                relation.from, relation.to
            )));
        }
        if relation.from == relation.to {
            return Err(WorkflowError::Output("关系不能指向同一人物".into()));
        }
        if relation.kind.trim().is_empty() || relation.state.trim().is_empty() {
            return Err(WorkflowError::Output("关系缺少类型或状态".into()));
        }
        validate_origin(
            kind,
            relation.origin,
            &relation.evidence,
            sources,
            &format!("{} → {}", relation.from, relation.to),
            "人物关系",
        )?;
    }
    let mut event_keys = HashSet::new();
    for event in &draft.events {
        if event.key.trim().is_empty() {
            return Err(WorkflowError::Output("事件缺少 key".into()));
        }
        if !event_keys.insert(event.key.clone()) {
            return Err(WorkflowError::Output(format!("事件 key 重复：{}", event.key)));
        }
        if event.reason.trim().is_empty() || event.consequence.trim().is_empty() {
            return Err(WorkflowError::Output(format!("事件 {} 缺少原因或后果", event.key)));
        }
        if !(1..=10).contains(&event.importance) {
            return Err(WorkflowError::Output(format!(
                "事件 {} 的重要度应在 1–10",
                event.key
            )));
        }
        for participant in &event.participants {
            if !names.contains(participant.trim()) {
                return Err(WorkflowError::Output(format!(
                    "事件 {} 引用了不存在的人物：{participant}",
                    event.key
                )));
            }
        }
        if kind == InputKind::Novel && event.status != EventStatus::Cut && !event.evidence.is_empty() {
            // evidence is checked below; an empty list is rejected by validate_origin only for Source.
        }
        if event.status == EventStatus::Merged && event.merge_target.is_none() {
            return Err(WorkflowError::Output(format!(
                "合并事件 {} 缺少 mergeTarget",
                event.key
            )));
        }
        let require = kind == InputKind::Novel && event.status != EventStatus::Cut;
        validate_origin_with_requirement(
            kind,
            event.origin,
            &event.evidence,
            sources,
            &event.reason,
            &format!("事件 {}", event.key),
            require,
        )?;
    }
    for event in &draft.events {
        for cause in event.causes.iter().chain(event.effects.iter()) {
            if !event_keys.contains(cause) {
                return Err(WorkflowError::Output(format!(
                    "事件 {} 引用了不存在的事件：{cause}",
                    event.key
                )));
            }
            if cause == &event.key {
                return Err(WorkflowError::Output(format!(
                    "事件 {} 不能引用自身",
                    event.key
                )));
            }
        }
        if let Some(target) = &event.merge_target
            && (!event_keys.contains(target) || target == &event.key)
        {
            return Err(WorkflowError::Output(format!(
                "事件 {} 的合并目标无效：{target}",
                event.key
            )));
        }
    }
    if has_event_cycle(&draft.events) {
        return Err(WorkflowError::Output("事件因果关系存在循环".into()));
    }
    let mut thread_keys = HashSet::new();
    for thread in &draft.threads {
        if thread.key.trim().is_empty() || !thread_keys.insert(thread.key.clone()) {
            return Err(WorkflowError::Output(format!(
                "剧情线程 key 为空或重复：{}",
                thread.key
            )));
        }
        if thread.kind.trim().is_empty()
            || thread.title.trim().is_empty()
            || thread.description.trim().is_empty()
        {
            return Err(WorkflowError::Output(format!("线程 {} 内容不完整", thread.key)));
        }
        for event in &thread.related_events {
            if !event_keys.contains(event) {
                return Err(WorkflowError::Output(format!(
                    "线程 {} 引用了不存在的事件：{event}",
                    thread.key
                )));
            }
        }
        validate_origin(
            kind,
            thread.origin,
            &thread.evidence,
            sources,
            &thread.title,
            &format!("线程 {}", thread.key),
        )?;
    }
    for episode in &draft.episodes {
        if episode.title.trim().is_empty() || episode.purpose.trim().is_empty() {
            return Err(WorkflowError::Output("分集缺少标题或目的".into()));
        }
    }
    for conflict in &draft.conflicts {
        check_conflict(conflict)?;
    }
    let _ = (document, MAX_SOURCE_CHARS);
    Ok(())
}

fn has_event_cycle(events: &[EventDraft]) -> bool {
    let index = events
        .iter()
        .enumerate()
        .map(|(i, event)| (event.key.as_str(), i))
        .collect::<HashMap<_, _>>();
    let mut visiting = vec![0u8; events.len()];
    fn visit(
        i: usize,
        events: &[EventDraft],
        index: &HashMap<&str, usize>,
        visiting: &mut [u8],
    ) -> bool {
        if visiting[i] == 1 {
            return true;
        }
        if visiting[i] == 2 {
            return false;
        }
        visiting[i] = 1;
        for next in events[i].causes.iter().chain(events[i].effects.iter()) {
            if let Some(j) = index.get(next.as_str())
                && visit(*j, events, index, visiting)
            {
                return true;
            }
        }
        visiting[i] = 2;
        false
    }
    (0..events.len()).any(|i| visit(i, events, &index, &mut visiting))
}

fn validate_fact_draft(
    fact: &FactDraft,
    kind: InputKind,
    sources: &WorkflowSources,
    owner: &str,
) -> Result<(), WorkflowError> {
    if fact.text.trim().is_empty() {
        return Err(WorkflowError::Output(format!("{owner} 包含空事实")));
    }
    validate_origin(
        kind,
        fact.origin,
        &fact.evidence,
        sources,
        &fact.text,
        &format!("{owner} 的事实"),
    )
}

fn validate_plan(
    draft: &PlanDraft,
    document: &Aascript,
    kind: InputKind,
    sources: &WorkflowSources,
) -> Result<(), WorkflowError> {
    if document.header().extra.contains_key(crate::serial::CHILD) && draft.episodes.len() != 1 {
        return Err(WorkflowError::Output("连载分集只允许生成一集".into()));
    }
    if draft.version != DTO_VERSION {
        return Err(WorkflowError::Output(format!("不支持的规划版本 {}", draft.version)));
    }
    if draft.episodes.is_empty() {
        return Err(WorkflowError::Output("分场规划没有分集".into()));
    }
    if draft
        .episodes
        .iter()
        .all(|episode| episode.scenes.is_empty())
    {
        return Err(WorkflowError::Output("分场规划没有任何场次".into()));
    }
    if crate::serial::binding(document).map_err(|e| WorkflowError::Invalid(e.to_string()))?.is_some_and(|b| b.ordered) {
        let mut last = 0;
        for scene in draft.episodes.iter().flat_map(|ep| &ep.scenes) {
            let direct = scene.evidence.iter().chain(scene.beats.iter().flat_map(|b| &b.evidence)).map(|e| e.start);
            let linked = document.plot.events.iter().filter(|e| scene.event_ids.contains(&e.id)).flat_map(|e| &e.evidence).map(|e| e.start);
            let Some(start) = direct.min().or_else(|| linked.min()) else {
                return Err(WorkflowError::Output(format!("顺序改编需要可定位的场次证据：{}",scene.key)));
            };
            if start < last {return Err(WorkflowError::Output(format!("场次 {} 的原文证据早于前场，请按原文顺序排列",scene.key)));}
            last = start;
        }
    }
    let episode_ids = document
        .header()
        .episodes
        .iter()
        .map(|episode| episode.id.as_str())
        .collect::<HashSet<_>>();
    let character_ids = document
        .entities
        .characters
        .iter()
        .map(|character| character.id.as_str())
        .collect::<HashSet<_>>();
    let location_ids = document
        .entities
        .locations
        .iter()
        .map(|location| location.id.as_str())
        .collect::<HashSet<_>>();
    let event_ids = document
        .plot
        .events
        .iter()
        .filter(|event| event.status != EventStatus::Cut)
        .map(|event| event.id.as_str())
        .collect::<HashSet<_>>();
    let thread_ids = document
        .plot
        .threads
        .iter()
        .map(|thread| thread.id.as_str())
        .collect::<HashSet<_>>();
    let mut seen_episodes = HashSet::new();
    let mut seen_scene_keys = HashSet::new();
    for episode in &draft.episodes {
        if !seen_episodes.insert(episode.episode_id.clone()) {
            return Err(WorkflowError::Output(format!(
                "分场规划重复分集：{}",
                episode.episode_id
            )));
        }
        if !episode_ids.contains(episode.episode_id.as_str()) {
            return Err(WorkflowError::Output(format!(
                "分场规划引用了不存在的分集：{}",
                episode.episode_id
            )));
        }
        if episode.title.trim().is_empty() || episode.purpose.trim().is_empty() {
            return Err(WorkflowError::Output(format!(
                "分集 {} 缺少标题或目的",
                episode.episode_id
            )));
        }
        for scene in &episode.scenes {
            if scene.key.trim().is_empty() || !seen_scene_keys.insert(scene.key.clone()) {
                return Err(WorkflowError::Output(format!(
                    "场次 key 为空或重复：{}",
                    scene.key
                )));
            }
            if scene.title.trim().is_empty() || scene.purpose.trim().is_empty() {
                return Err(WorkflowError::Output(format!("场次 {} 缺少标题或目的", scene.key)));
            }
            if scene.beats.is_empty() {
                return Err(WorkflowError::Output(format!("场次 {} 没有节拍", scene.key)));
            }
            if scene.cast.is_empty() {
                return Err(WorkflowError::Output(format!("场次 {} 没有出场人物", scene.key)));
            }
            let cast = scene.cast.iter().map(String::as_str).collect::<HashSet<_>>();
            for id in &scene.cast {
                if !character_ids.contains(id.as_str()) {
                    return Err(WorkflowError::Output(format!(
                        "场次 {} 引用了不存在的人物：{id}",
                        scene.key
                    )));
                }
            }
            if let Some(location) = &scene.location_id
                && !location_ids.contains(location.as_str())
            {
                return Err(WorkflowError::Output(format!(
                    "场次 {} 引用了不存在的地点：{location}",
                    scene.key
                )));
            }
            for event in &scene.event_ids {
                if !event_ids.contains(event.as_str()) {
                    return Err(WorkflowError::Output(format!(
                        "场次 {} 引用了不存在或已删除的事件：{event}",
                        scene.key
                    )));
                }
            }
            for thread in &scene.thread_ids {
                if !thread_ids.contains(thread.as_str()) {
                    return Err(WorkflowError::Output(format!(
                        "场次 {} 引用了不存在的剧情线程：{thread}",
                        scene.key
                    )));
                }
            }
            for beat in &scene.beats {
                if beat.action.trim().is_empty()
                    || beat.intent.trim().is_empty()
                    || beat.turn.trim().is_empty()
                    || beat.change.trim().is_empty()
                {
                    return Err(WorkflowError::Output(format!(
                        "场次 {} 存在内容不完整的节拍",
                        scene.key
                    )));
                }
                for who in &beat.who {
                    if !cast.contains(who.as_str()) {
                        return Err(WorkflowError::Output(format!(
                            "场次 {} 的节拍人物 {who} 不在场次 cast 中",
                            scene.key
                        )));
                    }
                }
                let require = kind == InputKind::Novel && beat.origin == FactOrigin::Source;
                validate_origin_with_requirement(
                    kind,
                    beat.origin,
                    &beat.evidence,
                    sources,
                    &beat.action,
                    &format!("场次 {} 的节拍", scene.key),
                    require,
                )?;
            }
            for evidence in &scene.evidence {
                validate_evidence(kind, evidence, sources, &format!("场次 {} 的来源证据", scene.key))?;
            }
            if kind == InputKind::Novel && scene.evidence.is_empty() && scene.event_ids.is_empty() {
                return Err(WorkflowError::Output(format!(
                    "小说改编的场次 {} 缺少来源证据或来源事件",
                    scene.key
                )));
            }
        }
    }
    for conflict in &draft.conflicts {
        check_conflict(conflict)?;
    }
    Ok(())
}

fn validate_scene_draft(
    draft: &SceneDraft,
    document: &Aascript,
    scene_id: &str,
    kind: InputKind,
    sources: &WorkflowSources,
    revision: bool,
) -> Result<(), WorkflowError> {
    if draft.version != DTO_VERSION {
        return Err(WorkflowError::Output(format!("不支持的场次版本 {}", draft.version)));
    }
    let scene = document
        .scene(scene_id)
        .ok_or_else(|| WorkflowError::Output(format!("找不到目标场次：{scene_id}")))?;
    if draft.blocks.is_empty() {
        return Err(WorkflowError::Output("场次没有剧本块，属于空结果".into()));
    }
    if draft.blocks.len() > WORKFLOW_MAX_BLOCKS {
        return Err(WorkflowError::Output(format!(
            "场次块数 {} 超过上限 {WORKFLOW_MAX_BLOCKS}",
            draft.blocks.len()
        )));
    }
    let existing = scene
        .draft
        .as_ref()
        .map(|draft| {
            draft
                .blocks
                .iter()
                .map(|block| block.key.clone())
                .collect::<HashSet<_>>()
        })
        .unwrap_or_default();
    let cast = scene.plan.cast.iter().map(String::as_str).collect::<HashSet<_>>();
    let characters = document
        .entities
        .characters
        .iter()
        .map(|character| character.id.as_str())
        .collect::<HashSet<_>>();
    let beats = scene
        .plan
        .beats
        .iter()
        .map(|beat| beat.id.as_str())
        .collect::<HashSet<_>>();
    let mut keys = HashSet::new();
    let mut texts = 0usize;
    for block in &draft.blocks {
        if let Some(key) = &block.key {
            if key.trim().is_empty() {
                return Err(WorkflowError::Output("剧本块 key 为空".into()));
            }
            if !existing.contains(key) {
                return Err(WorkflowError::Output(format!(
                    "剧本块引用了不存在的已有 key：{key}"
                )));
            }
            if !keys.insert(key.clone()) {
                return Err(WorkflowError::Output(format!("剧本块 key 重复：{key}")));
            }
        }
        if block.text.trim().is_empty() {
            return Err(WorkflowError::Output("剧本块正文为空".into()));
        }
        texts = texts.saturating_add(block.text.chars().count());
        match block.kind {
            BlockKind::Dialogue => {
                let Some(speaker) = &block.speaker else {
                    return Err(WorkflowError::Output("对白缺少说话人".into()));
                };
                if !characters.contains(speaker.as_str()) || !cast.contains(speaker.as_str()) {
                    return Err(WorkflowError::Output(format!(
                        "对白说话人不在本场 cast 中：{speaker}"
                    )));
                }
            }
            BlockKind::Narration | BlockKind::VisualNote => {
                if block.speaker.is_some() {
                    return Err(WorkflowError::Output("旁白或画面提示不应指定说话人".into()));
                }
            }
        }
        if let Some(beat) = &block.beat
            && !beats.contains(beat.as_str())
        {
            return Err(WorkflowError::Output(format!(
                "剧本块引用了不存在的节拍：{beat}"
            )));
        }
        let require = kind == InputKind::Novel && block.origin == FactOrigin::Source;
        validate_origin_with_requirement(
            kind,
            block.origin,
            &block.evidence,
            sources,
            &block.text,
            "剧本块",
            require,
        )?;
    }
    if texts > 80_000 {
        return Err(WorkflowError::Output("场次正文过大".into()));
    }
    if revision && scene.draft.is_none() {
        return Err(WorkflowError::Output("当前场次没有可供修订的草稿".into()));
    }
    Ok(())
}

fn validate_audit(
    draft: &AuditDraft,
    document: &Aascript,
    scene_id: &str,
) -> Result<(), WorkflowError> {
    if draft.version != DTO_VERSION {
        return Err(WorkflowError::Output(format!("不支持的审校版本 {}", draft.version)));
    }
    if draft.summary.trim().is_empty() {
        return Err(WorkflowError::Output("审校摘要为空".into()));
    }
    if draft.issues.len() > 500 {
        return Err(WorkflowError::Output("审校问题数量过大".into()));
    }
    let scene = document
        .scene(scene_id)
        .ok_or_else(|| WorkflowError::Output(format!("找不到目标场次：{scene_id}")))?;
    let draft_blocks = scene
        .draft
        .as_ref()
        .map(|draft| {
            draft
                .blocks
                .iter()
                .map(|block| block.key.as_str())
                .collect::<HashSet<_>>()
        })
        .unwrap_or_default();
    let beats = scene
        .plan
        .beats
        .iter()
        .map(|beat| beat.id.as_str())
        .collect::<HashSet<_>>();
    for issue in &draft.issues {
        for (label, value) in [
            ("kind", &issue.kind),
            ("target", &issue.target),
            ("message", &issue.message),
            ("reason", &issue.reason),
            ("suggestion", &issue.suggestion),
        ] {
            if value.trim().is_empty() {
                return Err(WorkflowError::Output(format!("审校问题缺少 {label}")));
            }
        }
        if let Some(block) = &issue.block_key
            && !draft_blocks.contains(block.as_str())
        {
            return Err(WorkflowError::Output(format!(
                "审校问题引用了不存在的剧本块：{block}"
            )));
        }
        if let Some(beat) = &issue.beat_id
            && !beats.contains(beat.as_str())
        {
            return Err(WorkflowError::Output(format!(
                "审校问题引用了不存在的节拍：{beat}"
            )));
        }
    }
    Ok(())
}

fn validate_ledger(
    draft: &LedgerDraft,
    document: &Aascript,
    scene_id: &str,
    kind: InputKind,
    sources: &WorkflowSources,
) -> Result<(), WorkflowError> {
    if draft.version != DTO_VERSION {
        return Err(WorkflowError::Output(format!("不支持的场记版本 {}", draft.version)));
    }
    let scene = document
        .scene(scene_id)
        .ok_or_else(|| WorkflowError::Output(format!("找不到目标场次：{scene_id}")))?;
    let cast = scene.plan.cast.iter().map(String::as_str).collect::<HashSet<_>>();
    let characters = document
        .entities
        .characters
        .iter()
        .map(|character| character.id.as_str())
        .collect::<HashSet<_>>();
    let event_ids = document
        .plot
        .events
        .iter()
        .map(|event| event.id.as_str())
        .collect::<HashSet<_>>();
    let thread_ids = document
        .plot
        .threads
        .iter()
        .map(|thread| thread.id.as_str())
        .collect::<HashSet<_>>();
    let mut seen_characters = HashSet::new();
    for delta in &draft.characters {
        if !seen_characters.insert(delta.character_id.clone()) {
            return Err(WorkflowError::Output(format!(
                "场记重复列出人物：{}",
                delta.character_id
            )));
        }
        if !characters.contains(delta.character_id.as_str())
            || !cast.contains(delta.character_id.as_str())
        {
            return Err(WorkflowError::Output(format!(
                "场记引用了不在本场 cast 中的人物：{}",
                delta.character_id
            )));
        }
        if delta.changes.is_empty() {
            return Err(WorkflowError::Output(format!(
                "场记人物 {} 没有任何变化",
                delta.character_id
            )));
        }
        for change in &delta.changes {
            let may_be_empty = change.kind == StateChangeKind::Heal;
            if change.value.trim().is_empty() && !may_be_empty {
                return Err(WorkflowError::Output("连续性变化缺少值".into()));
            }
        }
        validate_origin(
            kind,
            delta.origin,
            &delta.evidence,
            sources,
            &delta.character_id,
            "场记人物变化",
        )?;
    }
    let mut seen_relations = HashSet::new();
    for relation in &draft.relations {
        if !characters.contains(relation.from.as_str())
            || !characters.contains(relation.to.as_str())
        {
            return Err(WorkflowError::Output(format!(
                "关系变化引用了不存在的人物：{} → {}",
                relation.from, relation.to
            )));
        }
        if relation.from == relation.to
            || !seen_relations.insert((relation.from.clone(), relation.to.clone(), relation.kind.clone()))
        {
            return Err(WorkflowError::Output(
                "关系变化指向自身或重复".into(),
            ));
        }
        if relation.kind.trim().is_empty() || relation.state.trim().is_empty() {
            return Err(WorkflowError::Output("关系变化缺少类型或状态".into()));
        }
        validate_origin(
            kind,
            relation.origin,
            &relation.evidence,
            sources,
            &format!("{} → {}", relation.from, relation.to),
            "关系变化",
        )?;
    }
    for (label, list, set) in [
        ("已发生事件", &draft.occurred_events, &event_ids),
        ("埋设伏笔", &draft.planted_threads, &thread_ids),
        ("回收伏笔", &draft.paid_off_threads, &thread_ids),
    ] {
        let mut seen = HashSet::new();
        for id in list {
            if !set.contains(id.as_str()) {
                return Err(WorkflowError::Output(format!(
                    "{label}引用了不存在的 ID：{id}"
                )));
            }
            if !seen.insert(id) {
                return Err(WorkflowError::Output(format!("{label}包含重复 ID：{id}")));
            }
        }
        if label == "已发生事件" {
            for id in list {
                if let Some(event) = document.plot.events.iter().find(|event| &event.id == id) {
                    if event.status == EventStatus::Cut {
                        return Err(WorkflowError::Output(format!(
                            "已删除的事件不能标记为已发生：{id}"
                        )));
                    }
                    if event
                        .scene_id
                        .as_deref()
                        .is_some_and(|scene| scene != scene_id)
                    {
                        return Err(WorkflowError::Output(format!(
                            "事件已属于其他场次：{id}"
                        )));
                    }
                }
            }
        }
    }
    for id in &draft.planted_threads {
        if let Some(thread) = document.plot.threads.iter().find(|thread| &thread.id == id)
            && (thread.status == ThreadStatus::PaidOff
                || thread
                    .setup_scene
                    .as_deref()
                    .is_some_and(|scene| scene != scene_id))
        {
            return Err(WorkflowError::Output(format!(
                "剧情线程不能在此场再次埋设：{id}"
            )));
        }
    }
    for id in &draft.paid_off_threads {
        if let Some(thread) = document.plot.threads.iter().find(|thread| &thread.id == id)
            && thread
                .payoff_scene
                .as_deref()
                .is_some_and(|scene| scene != scene_id)
        {
            return Err(WorkflowError::Output(format!(
                "剧情线程已由其他场次回收：{id}"
            )));
        }
    }
    Ok(())
}

fn validate_origin(
    kind: InputKind,
    origin: FactOrigin,
    evidence: &[EvidenceDraft],
    sources: &WorkflowSources,
    text: &str,
    owner: &str,
) -> Result<(), WorkflowError> {
    validate_origin_with_requirement(
        kind,
        origin,
        evidence,
        sources,
        text,
        owner,
        kind == InputKind::Novel && origin == FactOrigin::Source,
    )
}

fn validate_origin_with_requirement(
    kind: InputKind,
    origin: FactOrigin,
    evidence: &[EvidenceDraft],
    sources: &WorkflowSources,
    _text: &str,
    owner: &str,
    require_evidence: bool,
) -> Result<(), WorkflowError> {
    let allowed = match kind {
        InputKind::Idea => matches!(origin, FactOrigin::User | FactOrigin::Invented),
        InputKind::Description => matches!(origin, FactOrigin::User | FactOrigin::Inferred),
        InputKind::Novel => matches!(
            origin,
            FactOrigin::User | FactOrigin::Source | FactOrigin::Inferred
        ),
    };
    if !allowed {
        return Err(WorkflowError::Output(format!(
            "{owner} 的来源标记 {} 不适用于 {} 输入",
            origin.label(),
            kind.label()
        )));
    }
    if kind != InputKind::Novel && !evidence.is_empty() {
        return Err(WorkflowError::Output(format!(
            "{owner} 在 {} 输入中不应附带 source 证据",
            kind.label()
        )));
    }
    if kind == InputKind::Novel && origin == FactOrigin::Source && evidence.is_empty() {
        return Err(WorkflowError::Output(format!("{owner} 标记为 source，却缺少来源证据")));
    }
    if require_evidence && evidence.is_empty() {
        return Err(WorkflowError::Output(format!("{owner} 缺少必需的来源证据")));
    }
    for span in evidence {
        validate_evidence(kind, span, sources, owner)?;
    }
    Ok(())
}

fn validate_evidence(
    kind: InputKind,
    span: &EvidenceDraft,
    sources: &WorkflowSources,
    owner: &str,
) -> Result<(), WorkflowError> {
    if kind != InputKind::Novel {
        return Err(WorkflowError::Output(format!(
            "{owner} 在非小说输入中不能引用来源证据"
        )));
    }
    if let Some(scope) = sources.scope.as_deref() {
        let Some(chunk_id) = span.chunk_id.as_deref() else {
            return Err(WorkflowError::Output(format!(
                "{owner} 在长篇索引模式缺少 chunkId；不能直接引用来源或摘要"
            )));
        };
        let resolved = crate::source_index::evidence::resolve_excerpt(
            scope,
            chunk_id,
            Some(span.source_id.as_str()),
            &span.excerpt,
            span.context_before.as_deref(),
            span.context_after.as_deref(),
        )
        .map_err(|error| WorkflowError::Output(format!("{owner} 证据定位失败：{error}")))?;
        if resolved.source_id != span.source_id
            || resolved.start != span.start
            || resolved.end != span.end
        {
            return Err(WorkflowError::Output(format!(
                "{owner} 的偏移不是 Rust 从允许片段解析出的坐标，已拒绝"
            )));
        }
        return Ok(());
    }
    if sources.index.is_some() {
        return Err(WorkflowError::Output(format!(
            "{owner} 缺少本阶段允许片段作用域，不能验证来源证据"
        )));
    }
    let source = find_source(sources, &span.source_id)
        .ok_or_else(|| WorkflowError::Output(format!("{owner} 引用了不存在的来源：{}", span.source_id)))?;
    if span.start >= span.end {
        return Err(WorkflowError::Output(format!(
            "{owner} 的来源范围无效：{}–{}",
            span.start, span.end
        )));
    }
    if span.end > source.chars as u64 {
        return Err(WorkflowError::Output(format!(
            "{owner} 的来源范围超出原文：{}–{} > {}",
            span.start, span.end, source.chars
        )));
    }
    let excerpt = source
        .text
        .chars()
        .skip(span.start as usize)
        .take((span.end - span.start) as usize)
        .collect::<String>();
    if span.excerpt.trim().is_empty() || excerpt != span.excerpt {
        return Err(WorkflowError::Output(format!(
            "{owner} 的原文摘录与来源范围不一致（{}–{}）",
            span.start, span.end
        )));
    }
    Ok(())
}

fn find_source<'a>(sources: &'a WorkflowSources, source_id: &str) -> Option<&'a super::WorkflowSource> {
    if source_id.trim().is_empty() {
        if sources.items.len() == 1 {
            sources.items.first()
        } else {
            None
        }
    } else {
        sources.get(source_id)
    }
}

/// Convert an evidence span into the persisted reference. Deduplicates source
/// evidence records by source and exact range.
fn resolve_evidence(
    document: &mut Aascript,
    kind: InputKind,
    evidence: &[EvidenceDraft],
    sources: &WorkflowSources,
    owner: &str,
) -> Result<Vec<EvidenceRef>, WorkflowError> {
    if kind != InputKind::Novel || evidence.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for span in evidence {
        validate_evidence(kind, span, sources, owner)?;
        let source = find_source(sources, &span.source_id).expect("validated evidence source");
        let source_id = source.id.clone();
        let existing = document.sources.evidence.iter().find(|item| {
            item.source_id == source_id && item.start == span.start && item.end == span.end
        });
        let evidence_id = if let Some(existing) = existing {
            existing.id.clone()
        } else {
            let id = next_id(
                "evidence_",
                4,
                document.sources.evidence.iter().map(|item| item.id.clone()),
            );
            document.sources.evidence.push(SourceEvidence {
                id: id.clone(),
                source_id: source_id.clone(),
                start: span.start,
                end: span.end,
                excerpt: span.excerpt.clone(),
                origin: FactOrigin::Source,
                ..Default::default()
            });
            id
        };
        out.push(EvidenceRef {
            source_id,
            start: span.start,
            end: span.end,
            excerpt: span.excerpt.clone(),
            evidence_id: Some(evidence_id),
            ..Default::default()
        });
    }
    Ok(out)
}

fn validate_input(document: &Aascript, sources: &WorkflowSources) -> Result<(), WorkflowError> {
    let kind = document.header().input.kind;
    let brief = document.header().input.brief.trim();
    match kind {
        InputKind::Idea | InputKind::Description => {
            if brief.is_empty() {
                return Err(WorkflowError::NoInput(
                    "请先填写原始创意或故事描述".into(),
                ));
            }
            let indexed_description = kind == InputKind::Description
                && document.header().input.ingest != IngestPath::Direct
                && sources.index.is_some();
            if brief.chars().count() > MAX_SOURCE_CHARS && !indexed_description {
                return Err(WorkflowError::TooLong(format!(
                    "输入约 {} 字，超过 SP03 上限 {MAX_SOURCE_CHARS} 字；请缩小范围，不会静默截断",
                    brief.chars().count()
                )));
            }
        }
        InputKind::Novel => {
            let refs = &document.header().input.source_refs;
            if refs.is_empty() {
                return Err(WorkflowError::NoSource(
                    "小说改编需要先绑定一个原文来源".into(),
                ));
            }
            if sources.items.is_empty() {
                return Err(WorkflowError::NoSource(
                    "未读取到小说原文；请重新绑定来源文件".into(),
                ));
            }
            let source_ids = sources
                .items
                .iter()
                .map(|source| source.id.as_str())
                .collect::<HashSet<_>>();
            if refs.iter().any(|id| !source_ids.contains(id.as_str())) {
                return Err(WorkflowError::NoSource(
                    "来源材料与已绑定的来源不一致，请重新绑定".into(),
                ));
            }
        }
    }
    if let Some(target) = document.header().input.target.episodes
        && target == 0
    {
        return Err(WorkflowError::Invalid(
            "目标集数必须大于 0，或保持未设置".into(),
        ));
    }
    if let Some(target) = document.header().input.target.scenes
        && target == 0
    {
        return Err(WorkflowError::Invalid(
            "目标场数必须大于 0，或保持未设置".into(),
        ));
    }
    Ok(())
}

pub fn start_workflow(
    document: &Aascript,
    run_id: &str,
    sources: &WorkflowSources,
) -> Result<Aascript, WorkflowError> {
    let mut next = document.clone();
    start_in_place(&mut next, run_id, sources)?;
    Ok(next)
}

fn start_in_place(
    document: &mut Aascript,
    run_id: &str,
    sources: &WorkflowSources,
) -> Result<(), WorkflowError> {
    if document.header().extra.contains_key(crate::serial::CHILD) && (sources.index.is_none() || document.header().input.kind != InputKind::Novel || document.header().input.target.episodes != Some(1)) {
        return Err(WorkflowError::Source("连载分集须使用小说模式、单集目标与本集索引".into()));
    }
    if run_id.trim().is_empty() {
        return Err(WorkflowError::Invalid("工作流运行 ID 为空".into()));
    }
    if document.header().workflow.run_id == run_id {
        return Err(WorkflowError::Invalid(
            "工作流运行 ID 与上次运行相同，请重新生成".into(),
        ));
    }
    if document.header().workflow.has_active_run() {
        return Err(WorkflowError::InvalidPhase(
            "当前文档已有尚未结束的创作工作流".into(),
        ));
    }
    if !document.scenes.is_empty() {
        return Err(WorkflowError::Invalid(
            "SP03 自动创作从尚无场次的剧本开始；已有场次请继续当前工作流或手动编辑".into(),
        ));
    }
    if document
        .scenes
        .iter()
        .any(|scene| scene.status.is_accepted() || scene.accepted.is_some())
    {
        return Err(WorkflowError::Blocked(
            "文档已有已采纳场次，不能直接重新生成整份提纲".into(),
        ));
    }
    validate_input(document, sources)?;
    let kind = document.header().input.kind;
    let parameters = WorkflowParameters::from_document(document);
    let input_fingerprint = input_fingerprint(document);
    let ledger_revision = document.header().ledger_revision;
    {
        let workflow = &mut document.header_mut().workflow;
        workflow
            .begin_new_run(run_id, kind, parameters, &input_fingerprint)
            .map_err(WorkflowError::Invalid)?;
        workflow.analysis = None;
        workflow.outline_relations.clear();
        workflow.interaction = None;
        workflow.target_scene_id = None;
        workflow.last_error = None;
        workflow.set_checkpoint_at(ledger_revision, "开始创作工作流");
    }
    sync_coarse(document);
    document.header_mut().workflow.touch();
    Ok(())
}

/// Apply one validated model answer. The caller must have built the call from
/// this exact document snapshot; any edit in between causes `Stale`.
pub fn apply_model_output(
    document: &Aascript,
    call: &WorkflowCall,
    output: &ValidatedOutput,
    usages: &[Option<ServerUsage>],
    sources: &WorkflowSources,
) -> Result<Aascript, WorkflowError> {
    let mut next = document.clone();
    apply_model_in_place(&mut next, call, output, usages, sources)?;
    Ok(next)
}

fn apply_model_in_place(
    document: &mut Aascript,
    call: &WorkflowCall,
    output: &ValidatedOutput,
    usages: &[Option<ServerUsage>],
    sources: &WorkflowSources,
) -> Result<(), WorkflowError> {
    let scoped_sources = sources.with_scope(call.evidence_scope.clone());
    let sources = &scoped_sources;
    let workflow = &document.header().workflow;
    if workflow.in_flight.as_ref() != Some(&call.action) {
        return Err(WorkflowError::InvalidPhase(
            "当前请求不是工作流正在进行的阶段".into(),
        ));
    }
    if workflow.run_id != call.basis.run_id {
        return Err(WorkflowError::Stale("工作流运行 ID 已变化".into()));
    }
    if document_version(document) != call.basis.document_version {
        return Err(WorkflowError::Stale(
            "文档已变化，旧模型结果已丢弃，不会覆盖当前编辑".into(),
        ));
    }
    let kind = document.header().input.kind;
    let scene_id = call.action.scene_id().map(str::to_owned);
    match (&call.action, output) {
        (WorkflowAction::GenerateAnalysis, ValidatedOutput::Analysis(result)) => {
            validate_analysis(result, document)?;
            let entry = document.header_mut();
            entry.workflow.analysis = Some(result.clone());
            entry.workflow.conflicts = result.conflicts.clone();
            entry
                .workflow
                .transition(WorkflowPhase::GeneratingOutline)
                .map_err(WorkflowError::InvalidTransition)?;
            if let Some(conflict) = result.conflicts.first() {
                entry.workflow.interaction = Some(
                    InteractionRequest::new(InteractionKind::InputConflict, "创作输入存在约束冲突")
                        .with_detail(format!(
                            "共 {} 项；请先处理或确认，再继续生成提纲。首个冲突：{}",
                            result.conflicts.len(),
                            conflict.detail
                        ))
                        .with_options(&["regenerate_outline", "acknowledge_conflicts"]),
                );
            } else {
                entry.workflow.interaction = None;
            }
            entry.workflow.target_scene_id = None;
            entry.workflow.touch();
            let ledger_revision = entry.ledger_revision;
            entry
                .workflow
                .set_checkpoint_at(ledger_revision, "分析创作需求完成");
        }
        (WorkflowAction::GenerateOutline, ValidatedOutput::Outline(result)) => {
            validate_outline(result, document, kind, sources)?;
            apply_outline(document, result, kind, sources)?;
            let ledger_revision = document.header().ledger_revision;
            let entry = document.header_mut();
            entry.workflow.conflicts = result.conflicts.clone();
            entry.workflow.outline_relations = result.relations.clone();
            entry.workflow.outline_fingerprint = None;
            entry.workflow.plan_fingerprint = None;
            entry.workflow.revision_attempts = 0;
            entry
                .workflow
                .transition(WorkflowPhase::AwaitingOutlineApproval)
                .map_err(WorkflowError::InvalidTransition)?;
            entry.workflow.interaction = Some(if result.conflicts.is_empty() {
                InteractionRequest::new(InteractionKind::OutlineApproval, "故事提纲已生成")
                    .with_detail("请查看左侧提纲、人物、事件和伏笔；可直接编辑后再确认。")
                    .with_options(&["view_outline", "regenerate_outline", "confirm_outline"])
            } else {
                InteractionRequest::new(InteractionKind::InputConflict, "故事提纲已生成，但存在创作冲突")
                    .with_detail(format!(
                        "共有 {} 项冲突；需要先处理，或在明确确认冲突后继续。",
                        result.conflicts.len()
                    ))
                    .with_counts(result.conflicts.len(), 0)
                    .with_options(&[
                        "view_outline",
                        "regenerate_outline",
                        "acknowledge_conflicts",
                        "confirm_outline",
                    ])
            });
            entry.workflow.set_checkpoint_at(ledger_revision, "提纲生成完成");
            entry.workflow.touch();
        }
        (WorkflowAction::GeneratePlan, ValidatedOutput::Plan(result)) => {
            validate_plan(result, document, kind, sources)?;
            apply_plan(document, result, kind, sources)?;
            let ledger_revision = document.header().ledger_revision;
            let entry = document.header_mut();
            entry.workflow.conflicts = result.conflicts.clone();
            entry.workflow.plan_fingerprint = None;
            entry.workflow.revision_attempts = 0;
            entry.workflow.target_scene_id = None;
            entry
                .workflow
                .transition(WorkflowPhase::AwaitingPlanApproval)
                .map_err(WorkflowError::InvalidTransition)?;
            entry.workflow.interaction = Some(if result.conflicts.is_empty() {
                InteractionRequest::new(InteractionKind::PlanApproval, "分集与分场规划已生成")
                    .with_detail("请查看场次目标、节拍、出场人物和来源引用；可直接编辑后再确认。")
                    .with_options(&["view_plan", "regenerate_plan", "confirm_plan"])
            } else {
                InteractionRequest::new(InteractionKind::InputConflict, "分场规划存在创作冲突")
                    .with_detail(format!("共有 {} 项冲突需要确认。", result.conflicts.len()))
                    .with_counts(result.conflicts.len(), 0)
                    .with_options(&[
                        "view_plan",
                        "regenerate_plan",
                        "acknowledge_conflicts",
                        "confirm_plan",
                    ])
            });
            entry.workflow.set_checkpoint_at(ledger_revision, "分场规划生成完成");
            entry.workflow.touch();
        }
        (WorkflowAction::WriteScene { scene_id }, ValidatedOutput::Scene(result)) => {
            validate_scene_draft(result, document, scene_id, kind, sources, false)?;
            apply_scene_draft(document, result, scene_id, kind, sources)?;
            let ledger_revision = document.header().ledger_revision;
            let entry = document.header_mut();
            entry
                .workflow
                .transition(WorkflowPhase::ValidatingScene)
                .map_err(WorkflowError::InvalidTransition)?;
            entry.workflow.interaction = None;
            entry.workflow.set_checkpoint_at(ledger_revision, "场次草稿生成");
            entry.workflow.touch();
        }
        (WorkflowAction::ReviewScene { scene_id }, ValidatedOutput::Audit(result)) => {
            validate_audit(result, document, scene_id)?;
            apply_audit(document, result, scene_id)?;
            let scene = document.scene(scene_id).expect("audit target exists");
            let blocking = scene
                .audit
                .issues
                .iter()
                .filter(|issue| issue.severity == Severity::Blocking)
                .count();
            let warnings = scene
                .audit
                .issues
                .iter()
                .filter(|issue| issue.severity == Severity::Warning)
                .count();
            let ledger_revision = document.header().ledger_revision;
            let entry = document.header_mut();
            if blocking > 0 {
                if entry.workflow.revision_attempts < MAX_AUTO_REVISIONS {
                    entry.workflow.revision_attempts =
                        entry.workflow.revision_attempts.saturating_add(1);
                    entry
                        .workflow
                        .transition(WorkflowPhase::RevisingScene)
                        .map_err(WorkflowError::InvalidTransition)?;
                    entry.workflow.interaction = None;
                    entry.workflow.set_checkpoint_at(
                        ledger_revision,
                        "审校发现阻断问题，开始定向修订",
                    );
                } else {
                    entry
                        .workflow
                        .transition(WorkflowPhase::AwaitingSceneAcceptance)
                        .map_err(WorkflowError::InvalidTransition)?;
                    entry.workflow.interaction = Some(
                        InteractionRequest::new(
                            InteractionKind::RevisionLimit,
                            "当前场自动修订已达到上限，仍有阻断问题",
                        )
                        .with_detail(
                            "可以手动修改候选稿、重新生成当前场、再次审校，或暂停任务；也可以停止工作流。不能直接采纳。",
                        )
                        .with_scene(Some(scene_id.clone()))
                        .with_counts(blocking, warnings)
                        .with_options(&[
                            "manual_edit",
                            "regenerate_scene",
                            "review_again",
                            "pause",
                        ]),
                    );
                    entry.workflow.set_checkpoint_at(
                        ledger_revision,
                        "自动修订达到上限，等待用户处理",
                    );
                }
            } else {
                entry
                    .workflow
                    .transition(WorkflowPhase::ExtractingLedger)
                    .map_err(WorkflowError::InvalidTransition)?;
                entry.workflow.interaction = None;
                entry.workflow.set_checkpoint_at(ledger_revision, "场次审校通过");
            }
            entry.workflow.touch();
        }
        (WorkflowAction::ReviseScene { scene_id }, ValidatedOutput::Revision(result)) => {
            validate_scene_draft(result, document, scene_id, kind, sources, true)?;
            apply_scene_draft(document, result, scene_id, kind, sources)?;
            let ledger_revision = document.header().ledger_revision;
            let entry = document.header_mut();
            entry
                .workflow
                .transition(WorkflowPhase::ValidatingScene)
                .map_err(WorkflowError::InvalidTransition)?;
            entry.workflow.interaction = None;
            entry.workflow.set_checkpoint_at(ledger_revision, "定向修订完成");
            entry.workflow.touch();
        }
        (WorkflowAction::ExtractLedger { scene_id }, ValidatedOutput::Ledger(result)) => {
            validate_ledger(result, document, scene_id, kind, sources)?;
            apply_ledger(document, result, scene_id, kind, sources)?;
            let ledger_revision = document.header().ledger_revision;
            let scene = document.scene(scene_id).expect("ledger target exists");
            let blocking = scene
                .audit
                .issues
                .iter()
                .filter(|issue| issue.severity == Severity::Blocking)
                .count();
            let warnings = scene
                .audit
                .issues
                .iter()
                .filter(|issue| issue.severity == Severity::Warning)
                .count();
            if blocking > 0 {
                return Err(WorkflowError::Blocked(
                    "存在阻断问题时不能进入采纳阶段".into(),
                ));
            }
            let entry = document.header_mut();
            entry.workflow.interaction = Some(
                InteractionRequest::new(InteractionKind::SceneAcceptance, "场次审校通过，等待采纳")
                    .with_detail("草稿尚未写入正式版本或连续性账本；确认后才提交。")
                    .with_scene(Some(scene_id.clone()))
                    .with_counts(blocking, warnings)
                    .with_options(&[
                        "view_diff",
                        "view_audit",
                        "regenerate_scene",
                        "accept_scene",
                    ]),
            );
            entry
                .workflow
                .transition(WorkflowPhase::AwaitingSceneAcceptance)
                .map_err(WorkflowError::InvalidTransition)?;
            entry.workflow.set_checkpoint_at(ledger_revision, "场记完成，等待采纳");
            entry.workflow.touch();
        }
        _ => {
            return Err(WorkflowError::InvalidPhase(format!(
                "阶段 {} 收到了不匹配的结果 {}",
                call.action.label(),
                output.action_kind()
            )));
        }
    }
    {
        let ledger_revision = document.header().ledger_revision;
        let action_label = call.action.label().to_owned();
        let stage_usage = WorkflowUsage::from_records(usages);
        let entry = document.header_mut();
        entry.workflow.in_flight = None;
        entry.workflow.format_attempts = 0;
        entry.workflow.last_error = None;
        let mut usage = entry.workflow.usage;
        for item in usages {
            usage.record(item.clone());
        }
        entry.workflow.usage = usage;
        entry.workflow.last_stage_label = action_label;
        entry.workflow.last_stage_usage = stage_usage;
        entry.workflow.target_scene_id = scene_id.clone();
        entry.workflow.set_checkpoint_at(ledger_revision, "阶段完成");
        entry.workflow.touch();
    }
    sync_coarse(document);
    document.sync_script_index();
    let revision = document.header().revision.saturating_add(1);
    document.header_mut().revision = revision;
    document.validate().map_err(|error| {
        WorkflowError::Invalid(format!("应用模型结果后文档校验失败：{error:#}"))
    })?;
    Ok(())
}

fn all_fact_ids(document: &Aascript) -> HashSet<String> {
    document
        .entities
        .characters
        .iter()
        .flat_map(|entity| entity.facts.iter())
        .chain(
            document
                .entities
                .locations
                .iter()
                .flat_map(|entity| entity.facts.iter()),
        )
        .chain(
            document
                .entities
                .organizations
                .iter()
                .flat_map(|entity| entity.facts.iter()),
        )
        .chain(
            document
                .entities
                .props
                .iter()
                .flat_map(|entity| entity.facts.iter()),
        )
        .map(|fact| fact.id.clone())
        .collect()
}

fn apply_outline(
    document: &mut Aascript,
    draft: &OutlineDraft,
    kind: InputKind,
    sources: &WorkflowSources,
) -> Result<(), WorkflowError> {
    if !document.scenes.is_empty() {
        return Err(WorkflowError::Blocked(
            "当前有场次，不能用新提纲覆盖已有场次".into(),
        ));
    }
    if document.scenes.iter().any(|scene| scene.status.is_accepted() || scene.accepted.is_some()) {
        return Err(WorkflowError::Blocked(
            "当前已有已采纳场次，不能覆盖提纲".into(),
        ));
    }
    if (document.title().trim().is_empty() || document.title().trim() == "未命名剧本")
        && !draft.title.trim().is_empty()
    {
        document.header_mut().title = draft.title.clone();
    }
    document.bible.logline = draft.logline.clone();
    document.bible.premise = draft.premise.clone();
    document.bible.theme = draft.theme.clone();
    document.bible.main_conflict = draft.main_conflict.clone();
    document.bible.outline = draft.outline.clone();
    document.bible.ending = draft.ending.clone();
    if document.bible.style.summary.trim().is_empty() {
        document.bible.style.summary = draft.style.summary.clone();
    }
    {
        let mut texts = document
            .bible
            .style
            .rules
            .iter()
            .map(|rule| rule.text.trim().to_owned())
            .collect::<HashSet<_>>();
        for text in &draft.style.rules {
            if !text.trim().is_empty() && texts.insert(text.trim().to_owned()) {
                let id = next_id(
                    "style_",
                    3,
                    document.bible.style.rules.iter().map(|rule| rule.id.clone()),
                );
                document.bible.style.rules.push(StyleRule {
                    id,
                    text: text.clone(),
                    extra: Default::default(),
                });
            }
        }
    }
    {
        let mut rules = document
            .bible
            .world_rules
            .iter()
            .filter(|rule| rule.origin == FactOrigin::User)
            .cloned()
            .collect::<Vec<_>>();
        let mut ids = rules.iter().map(|rule| rule.id.clone()).collect::<HashSet<_>>();
        let texts = rules
            .iter()
            .map(|rule| rule.text.trim().to_owned())
            .collect::<HashSet<_>>();
        let mut seen = texts;
        for rule in &draft.world_rules {
            if rule.text.trim().is_empty() || !seen.insert(rule.text.trim().to_owned()) {
                continue;
            }
            let evidence = resolve_evidence(document, kind, &rule.evidence, sources, "世界规则")?;
            let id = next_id("rule_", 3, ids.iter().cloned());
            ids.insert(id.clone());
            rules.push(WorldRule {
                id,
                text: rule.text.clone(),
                origin: rule.origin,
                evidence,
                extra: Default::default(),
            });
        }
        document.bible.world_rules = rules;
    }
    let mut fact_ids = all_fact_ids(document);
    for character in &draft.characters {
        let mut facts = Vec::with_capacity(character.facts.len());
        for fact in &character.facts {
            let evidence = resolve_evidence(
                document,
                kind,
                &fact.evidence,
                sources,
                &format!("人物 {}", character.name),
            )?;
            let id = next_id("fact_", 4, fact_ids.iter().cloned());
            fact_ids.insert(id.clone());
            facts.push(Fact {
                id,
                text: fact.text.clone(),
                origin: fact.origin,
                evidence,
                extra: Default::default(),
            });
        }
        if let Some(existing) = document
            .entities
            .characters
            .iter_mut()
            .find(|item| item.name.trim() == character.name.trim())
        {
            existing.aliases = character.aliases.clone();
            existing.identity = character.identity.clone();
            existing.description = character.description.clone();
            existing.arc_start = character.arc_start.clone();
            existing.arc_end = character.arc_end.clone();
            existing.facts = facts;
        } else {
            let id = next_id(
                "char_",
                4,
                document.entities.characters.iter().map(|item| item.id.clone()),
            );
            document.entities.characters.push(Character {
                id,
                name: character.name.clone(),
                aliases: character.aliases.clone(),
                identity: character.identity.clone(),
                description: character.description.clone(),
                arc_start: character.arc_start.clone(),
                arc_end: character.arc_end.clone(),
                facts,
                project_actor_id: None,
                extra: Default::default(),
            });
        }
    }
    for (label, drafts) in [
        ("地点", &draft.locations),
        ("组织", &draft.organizations),
        ("道具", &draft.props),
    ] {
        for entity in drafts {
            let mut facts = Vec::new();
            for fact in &entity.facts {
                let evidence = resolve_evidence(
                    document,
                    kind,
                    &fact.evidence,
                    sources,
                    &format!("{label} {}", entity.name),
                )?;
                let id = next_id("fact_", 4, fact_ids.iter().cloned());
                fact_ids.insert(id.clone());
                facts.push(Fact {
                    id,
                    text: fact.text.clone(),
                    origin: fact.origin,
                    evidence,
                    extra: Default::default(),
                });
            }
            match label {
                "地点" => upsert_location(document, entity, facts),
                "组织" => upsert_organization(document, entity, facts),
                _ => upsert_prop(document, entity, facts),
            }
        }
    }
    let name_to_id = document
        .entities
        .characters
        .iter()
        .map(|character| (character.name.clone(), character.id.clone()))
        .collect::<HashMap<_, _>>();
    let mut key_to_id = HashMap::new();
    let mut events = Vec::with_capacity(draft.events.len());
    for event in &draft.events {
        let evidence = resolve_evidence(document, kind, &event.evidence, sources, &format!("事件 {}", event.key))?;
        let id = next_id("event_", 4, events.iter().map(|event: &Event| event.id.clone()));
        let mut extra = Extras::new();
        extra.insert("workflowKey".into(), json!(event.key));
        events.push(Event {
            id: id.clone(),
            scene_id: None,
            participants: event
                .participants
                .iter()
                .filter_map(|name| name_to_id.get(name.trim()).cloned())
                .collect(),
            causes: Vec::new(),
            effects: Vec::new(),
            reason: event.reason.clone(),
            consequence: event.consequence.clone(),
            importance: event.importance,
            status: event.status,
            merge_target: None,
            origin: event.origin,
            evidence,
            source_refs: Vec::new(),
            extra,
        });
        key_to_id.insert(event.key.clone(), id);
    }
    for draft_event in &draft.events {
        let Some(id) = key_to_id.get(&draft_event.key) else { continue; };
        if let Some(event) = events.iter_mut().find(|event| &event.id == id) {
            event.causes = draft_event
                .causes
                .iter()
                .filter_map(|key| key_to_id.get(key).cloned())
                .collect();
            event.effects = draft_event
                .effects
                .iter()
                .filter_map(|key| key_to_id.get(key).cloned())
                .collect();
            event.merge_target = draft_event
                .merge_target
                .as_ref()
                .and_then(|key| key_to_id.get(key).cloned());
        }
    }
    document.plot.events = events;
    let mut threads = Vec::with_capacity(draft.threads.len());
    for thread in &draft.threads {
        let evidence = resolve_evidence(document, kind, &thread.evidence, sources, &format!("线程 {}", thread.title))?;
        let id = next_id("thread_", 4, threads.iter().map(|thread: &PlotThread| thread.id.clone()));
        let mut extra = Extras::new();
        extra.insert("workflowKey".into(), json!(thread.key));
        threads.push(PlotThread {
            id,
            kind: thread.kind.clone(),
            title: thread.title.clone(),
            description: thread.description.clone(),
            setup_scene: None,
            due_scene: None,
            payoff_scene: None,
            related_events: thread
                .related_events
                .iter()
                .filter_map(|key| key_to_id.get(key).cloned())
                .collect(),
            status: thread.status,
            origin: thread.origin,
            evidence,
            extra,
        });
    }
    document.plot.threads = threads;
    document.relations.relations.clear();
    document.header_mut().episodes.clear();
    document.scenes.clear();
    for episode in &draft.episodes {
        document.add_episode(&episode.title).map_err(|error| {
            WorkflowError::Invalid(format!("无法创建分集：{error:#}"))
        })?;
        if let Some(created) = document.header_mut().episodes.last_mut() {
            created.purpose = episode.purpose.clone();
        }
    }
    document.header_mut().workflow.outline_relations = draft.relations.clone();
    document.sync_script_index();
    document.validate().map_err(|error| {
        WorkflowError::Invalid(format!("应用提纲后文档校验失败：{error:#}"))
    })?;
    Ok(())
}

fn upsert_location(document: &mut Aascript, draft: &EntityDraft, facts: Vec<Fact>) {
    if let Some(existing) = document
        .entities
        .locations
        .iter_mut()
        .find(|entity| entity.name.trim() == draft.name.trim())
    {
        existing.description = draft.description.clone();
        existing.facts = facts;
    } else {
        let id = next_id(
            "loc_",
            4,
            document.entities.locations.iter().map(|entity| entity.id.clone()),
        );
        document.entities.locations.push(Location {
            id,
            name: draft.name.clone(),
            description: draft.description.clone(),
            constraints: Vec::new(),
            facts,
            extra: Default::default(),
        });
    }
}

fn upsert_organization(document: &mut Aascript, draft: &EntityDraft, facts: Vec<Fact>) {
    if let Some(existing) = document
        .entities
        .organizations
        .iter_mut()
        .find(|entity| entity.name.trim() == draft.name.trim())
    {
        existing.description = draft.description.clone();
        existing.facts = facts;
    } else {
        let id = next_id(
            "org_",
            4,
            document.entities.organizations.iter().map(|entity| entity.id.clone()),
        );
        document.entities.organizations.push(Organization {
            id,
            name: draft.name.clone(),
            description: draft.description.clone(),
            facts,
            extra: Default::default(),
        });
    }
}

fn upsert_prop(document: &mut Aascript, draft: &EntityDraft, facts: Vec<Fact>) {
    if let Some(existing) = document
        .entities
        .props
        .iter_mut()
        .find(|entity| entity.name.trim() == draft.name.trim())
    {
        existing.description = draft.description.clone();
        existing.facts = facts;
    } else {
        let id = next_id(
            "prop_",
            4,
            document.entities.props.iter().map(|entity| entity.id.clone()),
        );
        document.entities.props.push(Prop {
            id,
            name: draft.name.clone(),
            description: draft.description.clone(),
            facts,
            extra: Default::default(),
        });
    }
}

fn apply_plan(
    document: &mut Aascript,
    draft: &PlanDraft,
    kind: InputKind,
    sources: &WorkflowSources,
) -> Result<(), WorkflowError> {
    if document
        .scenes
        .iter()
        .any(|scene| scene.status.is_accepted() || scene.accepted.is_some())
    {
        return Err(WorkflowError::Blocked(
            "已有已采纳场次，不能替换分场规划".into(),
        ));
    }
    let old_relations = document.header().workflow.outline_relations.clone();
    document.relations.relations.clear();
    document.scenes.clear();
    let fixed_title = crate::serial::binding(document).map_err(|e| WorkflowError::Invalid(e.to_string()))?.and_then(|b| b.title);
    for plan_episode in &draft.episodes {
        if let Some(episode) = document.episode_mut(&plan_episode.episode_id) {
            episode.title = fixed_title.clone().unwrap_or_else(|| plan_episode.title.clone());
            episode.purpose = plan_episode.purpose.clone();
        }
    }
    for plan_episode in &draft.episodes {
        for plan_scene in &plan_episode.scenes {
            let plan_evidence = resolve_evidence(
                document,
                kind,
                &plan_scene.evidence,
                sources,
                &format!("场次 {}", plan_scene.key),
            )?;
            let mut beat_evidence = Vec::with_capacity(plan_scene.beats.len());
            for beat in &plan_scene.beats {
                beat_evidence.push(resolve_evidence(
                    document,
                    kind,
                    &beat.evidence,
                    sources,
                    &format!("场次 {} 的节拍", plan_scene.key),
                )?);
            }
            let scene_id = document.add_scene(&plan_episode.episode_id, &plan_scene.title).map_err(|error| {
                WorkflowError::Invalid(format!("无法创建场次：{error:#}"))
            })?;
            let scene = document.scene_mut(&scene_id).expect("newly added scene");
            scene.plan.purpose = plan_scene.purpose.clone();
            scene.plan.cast = plan_scene.cast.clone();
            scene.plan.location_id = plan_scene.location_id.clone();
            scene.plan.time = plan_scene.time.clone();
            scene.plan.source_refs = plan_evidence
                .iter()
                .filter_map(|evidence| evidence.evidence_id.clone())
                .collect();
            scene.plan.event_ids = plan_scene.event_ids.clone();
            scene.plan.thread_ids = plan_scene.thread_ids.clone();
            scene.plan.lookahead = plan_scene.lookahead.clone();
            scene.plan.context_version = String::new();
            scene.extra.insert("workflowKey".into(), json!(plan_scene.key));
            let mut ids = HashSet::new();
            for (index, beat) in plan_scene.beats.iter().enumerate() {
                let id = next_id("b", 1, ids.iter().cloned());
                ids.insert(id.clone());
                scene.plan.beats.push(Beat {
                    id,
                    who: beat.who.clone(),
                    action: beat.action.clone(),
                    intent: beat.intent.clone(),
                    turn: beat.turn.clone(),
                    change: beat.change.clone(),
                    source_refs: beat_evidence[index]
                        .iter()
                        .filter_map(|evidence| evidence.evidence_id.clone())
                        .collect(),
                    origin: beat.origin,
                    extra: Default::default(),
                });
            }
            scene.status = SceneStatus::Planned;
        }
    }
    let names = document
        .entities
        .characters
        .iter()
        .map(|character| (character.name.clone(), character.id.clone()))
        .collect::<HashMap<_, _>>();
    let order = scene_order(document);
    let mut ordered = document
        .scenes
        .iter()
        .map(|scene| (scene.id.clone(), scene.plan.cast.clone()))
        .collect::<Vec<_>>();
    ordered.sort_by_key(|(id, _)| order.get(id).copied().unwrap_or(usize::MAX));
    let first_scene = ordered.first().map(|(id, _)| id.clone());
    let mut next_relation = document
        .relations
        .relations
        .iter()
        .map(|relation| relation.id.clone())
        .collect::<HashSet<_>>();
    for relation in &old_relations {
        let Some(from) = names.get(relation.from.trim()) else { continue; };
        let Some(to) = names.get(relation.to.trim()) else { continue; };
        let valid_from = ordered
            .iter()
            .find(|(_, cast)| cast.contains(from) && cast.contains(to))
            .map(|(id, _)| id.clone())
            .or_else(|| first_scene.clone());
        let Some(valid_from) = valid_from else { continue; };
        let evidence = resolve_evidence(
            document,
            kind,
            &relation.evidence,
            sources,
            &format!("关系 {} → {}", relation.from, relation.to),
        )?;
        let id = next_id("rel_", 4, next_relation.iter().cloned());
        next_relation.insert(id.clone());
        document.relations.relations.push(Relation {
            id,
            from: from.clone(),
            to: to.clone(),
            kind: relation.kind.clone(),
            state: relation.state.clone(),
            valid_from,
            valid_until: None,
            evidence,
            note: relation.note.clone(),
            origin: relation.origin,
            extra: Default::default(),
        });
    }
    document.sync_script_index();
    document.validate().map_err(|error| {
        WorkflowError::Invalid(format!("应用分场规划后文档校验失败：{error:#}"))
    })?;
    Ok(())
}

fn apply_scene_draft(
    document: &mut Aascript,
    draft: &SceneDraft,
    scene_id: &str,
    kind: InputKind,
    sources: &WorkflowSources,
) -> Result<(), WorkflowError> {
    let Some((old_draft, old_previous, plan_revision, was_accepted)) = document
        .scene(scene_id)
        .map(|scene| {
            (
                scene.draft.clone(),
                scene.previous_draft.clone(),
                scene.plan.revision,
                scene.status.is_accepted() && scene.accepted.is_some(),
            )
        })
    else {
        return Err(WorkflowError::Invalid(format!("找不到目标场次：{scene_id}")));
    };
    let mut keys = old_draft
        .as_ref()
        .map(|draft| draft.blocks.iter().map(|block| block.key.clone()).collect::<HashSet<_>>())
        .unwrap_or_default();
    let old_extras = old_draft
        .as_ref()
        .map(|draft| {
            draft
                .blocks
                .iter()
                .map(|block| (block.key.clone(), block.extra.clone()))
                .collect::<HashMap<_, _>>()
        })
        .unwrap_or_default();
    let mut blocks = Vec::with_capacity(draft.blocks.len());
    for block in &draft.blocks {
        let evidence = resolve_evidence(document, kind, &block.evidence, sources, "剧本块")?;
        let prefix = match block.kind {
            BlockKind::Dialogue => "d",
            BlockKind::Narration => "n",
            BlockKind::VisualNote => "v",
        };
        let key = if let Some(key) = &block.key {
            key.clone()
        } else {
            let key = next_id(prefix, 1, keys.iter().cloned());
            keys.insert(key.clone());
            key
        };
        let mut extra = old_extras.get(&key).cloned().unwrap_or_default();
        if let Some(value) = block_evidence_value(&evidence) {
            extra.insert("workflowEvidence".into(), value);
        }
        blocks.push(ScriptBlock {
            key,
            kind: block.kind,
            speaker: block.speaker.clone(),
            text: block.text.clone(),
            beat: block.beat.clone(),
            origin: block.origin,
            source_refs: evidence
                .iter()
                .filter_map(|evidence| evidence.evidence_id.clone())
                .collect(),
            extra,
        });
    }
    let revision = old_draft
        .as_ref()
        .filter(|draft| !draft.blocks.is_empty())
        .map(|draft| draft.revision)
        .unwrap_or(0)
        .saturating_add(1);
    let revision = revision.max(1);
    let ledger_revision = document.header().ledger_revision;
    {
        let scene = document.scene_mut(scene_id).expect("checked");
        if let Some(old) = &old_draft
            && !old.blocks.is_empty()
        {
            scene.previous_draft = Some(old.clone());
        } else if old_previous.is_some() {
            // Preserve an earlier comparison point across an empty initial draft.
        }
        scene.draft = Some(ScriptDraft {
            revision,
            basis: Basis {
                plan_revision: Some(plan_revision),
                ledger_revision: Some(ledger_revision),
                ..Default::default()
            },
            blocks,
            extra: Default::default(),
        });
        scene.audit = AuditState {
            status: AuditStatus::NotAudited,
            note: "新候选稿尚未审校".into(),
            ..Default::default()
        };
        scene.continuity = None;
        if !was_accepted {
            scene.status = SceneStatus::Drafted;
            scene.stale = false;
        }
    }
    if !was_accepted {
        let context_version = scene_dependency_fingerprint(document, scene_id);
        if let Some(scene) = document.scene_mut(scene_id) {
            scene.plan.context_version = context_version;
        }
    }
    Ok(())
}

fn block_evidence_value(evidence: &[EvidenceRef]) -> Option<V> {
    if evidence.is_empty() {
        None
    } else {
        Some(serde_json::to_value(evidence).unwrap_or(V::Null))
    }
}

fn local_audit_issues(
    document: &Aascript,
    scene_id: &str,
) -> Vec<AuditIssue> {
    let Some(scene) = document.scene(scene_id) else {
        return Vec::new();
    };
    let Some(draft) = &scene.draft else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for beat in &scene.plan.beats {
        if !draft
            .blocks
            .iter()
            .any(|block| block.beat.as_deref() == Some(beat.id.as_str()))
        {
            out.push(AuditIssue {
                severity: Severity::Warning,
                kind: "场次目标".into(),
                target: beat.id.clone(),
                message: format!("节拍 {} 没有对应的正文块", beat.id),
                beat_id: Some(beat.id.clone()),
                rule: "structure".into(),
                reason: format!("本场规划包含节拍：{}", beat.action),
                suggestion: "为本节拍补动作/对白，或确认由其他节拍承载后重新审校".into(),
                ..Default::default()
            });
        }
    }
    if document.header().input.kind == InputKind::Novel {
        for block in &draft.blocks {
            if block.origin == FactOrigin::Source && block.source_refs.is_empty() {
                out.push(AuditIssue {
                    severity: Severity::Blocking,
                    kind: "来源证据".into(),
                    target: block.key.clone(),
                    message: "来源事实缺少来源证据".into(),
                    block_key: Some(block.key.clone()),
                    rule: "structure".into(),
                    reason: "小说改编的 source 事实必须能定位到原文片段".into(),
                    suggestion: "补充精确的原文起止位置和摘录".into(),
                    ..Default::default()
                });
            }
        }
    }
    out
}

fn apply_audit(
    document: &mut Aascript,
    draft: &AuditDraft,
    scene_id: &str,
) -> Result<(), WorkflowError> {
    let Some(scene) = document.scene(scene_id) else {
        return Err(WorkflowError::Invalid(format!("找不到目标场次：{scene_id}")));
    };
    let draft_revision = scene.draft.as_ref().map(|draft| draft.revision).unwrap_or_default();
    let mut used = scene
        .audit
        .issues
        .iter()
        .map(|issue| issue.id.clone())
        .collect::<HashSet<_>>();
    let mut issues = Vec::with_capacity(draft.issues.len() + 4);
    for issue in &draft.issues {
        let id = next_id("issue_", 4, used.iter().cloned());
        used.insert(id.clone());
        issues.push(AuditIssue {
            id,
            severity: issue.severity,
            message: issue.message.clone(),
            block_key: issue.block_key.clone(),
            beat_id: issue.beat_id.clone(),
            rule: "audit".into(),
            kind: issue.kind.clone(),
            target: issue.target.clone(),
            reason: issue.reason.clone(),
            suggestion: issue.suggestion.clone(),
            extra: Default::default(),
        });
    }
    let local = local_audit_issues(document, scene_id);
    for mut issue in local {
        let id = next_id("issue_", 4, used.iter().cloned());
        used.insert(id.clone());
        issue.id = id;
        issues.push(issue);
    }
    let blocking = issues
        .iter()
        .filter(|issue| issue.severity == Severity::Blocking)
        .count();
    let was_accepted = scene.status.is_accepted() && scene.accepted.is_some();
    let scene = document.scene_mut(scene_id).expect("checked");
    scene.audit = AuditState {
        status: if blocking > 0 {
            AuditStatus::NeedsRevision
        } else {
            AuditStatus::Passed
        },
        issues,
        note: draft.summary.clone(),
        audited_revision: Some(draft_revision),
        ..Default::default()
    };
    if !was_accepted {
        scene.status = if blocking > 0 {
            SceneStatus::Drafted
        } else {
            SceneStatus::Audited
        };
    }
    Ok(())
}

fn apply_ledger(
    document: &mut Aascript,
    draft: &LedgerDraft,
    scene_id: &str,
    kind: InputKind,
    sources: &WorkflowSources,
) -> Result<(), WorkflowError> {
    let Some(scene) = document.scene(scene_id) else {
        return Err(WorkflowError::Invalid(format!("找不到目标场次：{scene_id}")));
    };
    let draft_revision = scene.draft.as_ref().map(|draft| draft.revision).unwrap_or_default();
    let ledger_revision = document.header().ledger_revision;
    let mut entry_ids = document
        .ledger
        .entries
        .iter()
        .map(|entry| entry.id.clone())
        .collect::<HashSet<_>>();
    let mut entries = Vec::new();
    for delta in &draft.characters {
        let evidence = resolve_evidence(
            document,
            kind,
            &delta.evidence,
            sources,
            &format!("场记人物 {}", delta.character_id),
        )?;
        let id = next_id("ledger_", 4, entry_ids.iter().cloned());
        entry_ids.insert(id.clone());
        entries.push(LedgerEntry {
            id,
            scene_id: scene_id.to_owned(),
            character_id: delta.character_id.clone(),
            scene_revision: Some(draft_revision),
            changes: delta
                .changes
                .iter()
                .map(|change| StateChange {
                    kind: change.kind,
                    value: change.value.clone(),
                    detail: change.detail.clone(),
                    extra: Default::default(),
                })
                .collect(),
            origin: delta.origin,
            evidence,
            extra: Default::default(),
        });
    }
    let mut relations = Vec::new();
    for relation in &draft.relations {
        let evidence = resolve_evidence(
            document,
            kind,
            &relation.evidence,
            sources,
            &format!("关系变化 {} → {}", relation.from, relation.to),
        )?;
        relations.push(RelationChange {
            from: relation.from.clone(),
            to: relation.to.clone(),
            kind: relation.kind.clone(),
            state: relation.state.clone(),
            note: relation.note.clone(),
            origin: relation.origin,
            close_previous: relation.close_previous,
            evidence,
            extra: Default::default(),
        });
    }
    let scene = document.scene_mut(scene_id).expect("checked");
    scene.continuity = Some(SceneContinuity {
        draft_revision: Some(draft_revision),
        ledger_revision: Some(ledger_revision),
        entries,
        relations,
        occurred_events: draft.occurred_events.clone(),
        planted_threads: draft.planted_threads.clone(),
        paid_off_threads: draft.paid_off_threads.clone(),
        note: draft.note.clone(),
        extra: Default::default(),
    });
    if !(scene.status.is_accepted() && scene.accepted.is_some()) {
        scene.status = SceneStatus::Audited;
    }
    Ok(())
}

pub fn confirm_outline(
    document: &Aascript,
    acknowledge_conflicts: bool,
) -> Result<Aascript, WorkflowError> {
    let mut next = document.clone();
    confirm_outline_in_place(&mut next, acknowledge_conflicts)?;
    Ok(next)
}

fn confirm_outline_in_place(
    document: &mut Aascript,
    acknowledge_conflicts: bool,
) -> Result<(), WorkflowError> {
    let workflow = &document.header().workflow;
    if workflow.phase != WorkflowPhase::AwaitingOutlineApproval {
        return Err(WorkflowError::InvalidPhase(format!(
            "当前阶段 {} 不能确认提纲",
            workflow.phase.label()
        )));
    }
    if workflow.in_flight.is_some() {
        return Err(WorkflowError::InvalidPhase(
            "有模型请求正在进行，不能同时确认提纲".into(),
        ));
    }
    if !workflow.conflicts.is_empty() && !acknowledge_conflicts {
        return Err(WorkflowError::Blocked(format!(
            "提纲仍有 {} 项创作冲突，请先处理或明确确认后再继续",
            workflow.conflicts.len()
        )));
    }
    if !document.scenes.is_empty() {
        return Err(WorkflowError::Blocked(
            "当前已有场次，不能重新确认整份提纲".into(),
        ));
    }
    if document.bible.outline.trim().is_empty()
        || document.entities.characters.is_empty()
        || document.header().episodes.is_empty()
    {
        return Err(WorkflowError::Blocked(
            "确认提纲前至少需要一个故事大纲、一个人物和一个分集".into(),
        ));
    }
    document.validate().map_err(|error| {
        WorkflowError::Blocked(format!("当前提纲未通过文档校验：{error:#}"))
    })?;
    let outline = outline_fingerprint(document);
    let ledger_revision = document.header().ledger_revision;
    {
        let workflow = &mut document.header_mut().workflow;
        workflow.outline_fingerprint = Some(outline);
        workflow.plan_fingerprint = None;
        workflow.conflicts.clear();
        workflow.interaction = None;
        workflow.target_scene_id = None;
        workflow.in_flight = None;
        workflow
            .transition(WorkflowPhase::GeneratingPlan)
            .map_err(WorkflowError::InvalidTransition)?;
        workflow.set_checkpoint_at(ledger_revision, "提纲确认");
    }
    sync_coarse(document);
    Ok(())
}

pub fn confirm_plan(
    document: &Aascript,
    acknowledge_conflicts: bool,
) -> Result<Aascript, WorkflowError> {
    let mut next = document.clone();
    confirm_plan_in_place(&mut next, acknowledge_conflicts)?;
    Ok(next)
}

fn confirm_plan_in_place(
    document: &mut Aascript,
    acknowledge_conflicts: bool,
) -> Result<(), WorkflowError> {
    let workflow = &document.header().workflow;
    if workflow.phase != WorkflowPhase::AwaitingPlanApproval {
        return Err(WorkflowError::InvalidPhase(format!(
            "当前阶段 {} 不能确认分场规划",
            workflow.phase.label()
        )));
    }
    if workflow.in_flight.is_some() {
        return Err(WorkflowError::InvalidPhase(
            "有模型请求正在进行，不能同时确认分场规划".into(),
        ));
    }
    if !workflow.conflicts.is_empty() && !acknowledge_conflicts {
        return Err(WorkflowError::Blocked(format!(
            "分场规划仍有 {} 项创作冲突，请先处理或明确确认",
            workflow.conflicts.len()
        )));
    }
    if document
        .scenes
        .iter()
        .any(|scene| scene.status.is_accepted() || scene.accepted.is_some())
    {
        return Err(WorkflowError::Blocked(
            "已有已采纳场次，不能重新确认分场规划".into(),
        ));
    }
    let expected = workflow
        .outline_fingerprint
        .clone()
        .ok_or_else(|| WorkflowError::InvalidPhase("分场规划缺少已确认提纲的版本".into()))?;
    if outline_fingerprint(document) != expected {
        return Err(WorkflowError::Stale(
            "故事纲、人物或关键事件在分场规划生成后发生变化，请重新生成分场规划".into(),
        ));
    }
    if document.scenes.is_empty() {
        return Err(WorkflowError::Blocked(
            "分场规划没有任何场次".into(),
        ));
    }
    let scene_ids = document.scenes.iter().map(|scene| scene.id.clone()).collect::<Vec<_>>();
    let versions = scene_ids
        .iter()
        .map(|id| (id.clone(), scene_dependency_fingerprint(document, id)))
        .collect::<Vec<_>>();
    {
        for (id, version) in versions {
            if let Some(scene) = document.scene_mut(&id) {
                scene.plan.context_version = version;
                scene.stale = false;
                if scene.status == SceneStatus::Stale {
                    scene.status = if scene.audit.status == AuditStatus::Passed {
                        SceneStatus::Audited
                    } else if scene.draft.as_ref().is_some_and(|draft| !draft.blocks.is_empty()) {
                        SceneStatus::Drafted
                    } else {
                        SceneStatus::Planned
                    };
                }
            }
        }
        let plan_fingerprint = plan_fingerprint(document);
        let ledger_revision = document.header().ledger_revision;
        let workflow = &mut document.header_mut().workflow;
        workflow.plan_fingerprint = Some(plan_fingerprint);
        workflow.conflicts.clear();
        workflow.interaction = None;
        workflow.target_scene_id = None;
        workflow.in_flight = None;
        workflow.revision_attempts = 0;
        workflow
            .transition(WorkflowPhase::WritingScene)
            .map_err(WorkflowError::InvalidTransition)?;
        workflow.set_checkpoint_at(ledger_revision, "分场规划确认");
    }
    sync_coarse(document);
    Ok(())
}

pub fn accept_scene(
    document: &Aascript,
    confirm_warnings: bool,
) -> Result<Aascript, WorkflowError> {
    let mut next = document.clone();
    accept_scene_in_place(&mut next, confirm_warnings)?;
    Ok(next)
}

fn accept_scene_in_place(document: &mut Aascript, confirm_warnings: bool) -> Result<(), WorkflowError> {
    let workflow = &document.header().workflow;
    if workflow.phase != WorkflowPhase::AwaitingSceneAcceptance {
        return Err(WorkflowError::InvalidPhase(format!(
            "当前阶段 {} 不在等待采纳",
            workflow.phase.label()
        )));
    }
    if workflow.in_flight.is_some() {
        return Err(WorkflowError::InvalidPhase(
            "有模型请求正在进行，不能同时采纳场次".into(),
        ));
    }
    let scene_id = workflow
        .target_scene_id
        .clone()
        .ok_or_else(|| WorkflowError::InvalidPhase("当前没有待采纳场次".into()))?;
    let scene = document
        .scene(&scene_id)
        .ok_or_else(|| WorkflowError::InvalidPhase("待采纳场次不存在".into()))?;
    let draft = scene
        .draft
        .clone()
        .ok_or_else(|| WorkflowError::Blocked("待采纳场次没有候选稿".into()))?;
    if scene.audit.status != AuditStatus::Passed
        || scene.audit.audited_revision != Some(draft.revision)
    {
        return Err(WorkflowError::Blocked(
            "候选稿尚未通过当前版本的审校，不能采纳".into(),
        ));
    }
    let blocking_issues = scene
        .audit
        .issues
        .iter()
        .filter(|issue| issue.severity == Severity::Blocking)
        .count();
    if blocking_issues > 0 {
        return Err(WorkflowError::Blocked(format!(
            "仍有 {blocking_issues} 项阻断问题，不能采纳"
        )));
    }
    let warning_issues = scene
        .audit
        .issues
        .iter()
        .filter(|issue| issue.severity == Severity::Warning)
        .count();
    if warning_issues > 0 && !confirm_warnings {
        return Err(WorkflowError::NeedsWarningConfirmation);
    }
    let expected_context = scene_dependency_fingerprint(document, &scene_id);
    if scene.plan.context_version.is_empty() || scene.plan.context_version != expected_context {
        return Err(WorkflowError::Stale(
            "上游事实或场次计划已变化，请重新审校当前场后再采纳".into(),
        ));
    }
    let continuity = scene
        .continuity
        .clone()
        .ok_or_else(|| WorkflowError::Blocked("当前场次缺少连续性变化建议，不能采纳".into()))?;
    if continuity.draft_revision != Some(draft.revision) {
        return Err(WorkflowError::Stale(
            "连续性变化建议基于旧候选稿，请重新审校".into(),
        ));
    }
    let current_ledger_revision = document.header().ledger_revision;
    if continuity
        .ledger_revision
        .is_some_and(|revision| revision != current_ledger_revision)
    {
        return Err(WorkflowError::Stale(
            "连续性账本已变化，请重新审校当前场".into(),
        ));
    }
    let old_accepted = scene.accepted.clone();
    let old_was_accepted = scene.status.is_accepted() && old_accepted.is_some();
    let accepted_revision = old_accepted
        .as_ref()
        .map(|accepted| accepted.revision.saturating_add(1).max(draft.revision))
        .unwrap_or(draft.revision);
    let mut accepted = draft.clone();
    accepted.revision = accepted_revision;
    accepted.basis = Basis {
        plan_revision: Some(scene.plan.revision),
        ledger_revision: Some(current_ledger_revision),
        ..Default::default()
    };
    let scene_index = document
        .scenes
        .iter()
        .position(|item| item.id == scene_id)
        .ok_or_else(|| WorkflowError::InvalidPhase("待采纳场次不存在".into()))?;
    if old_was_accepted {
        document.relations.relations.retain(|relation| relation.valid_from != scene_id);
        let new_events = continuity
            .occurred_events
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>();
        for event in &mut document.plot.events {
            if event.scene_id.as_deref() == Some(scene_id.as_str())
                && !new_events.contains(event.id.as_str())
            {
                event.scene_id = None;
            }
        }
        let new_planted = continuity
            .planted_threads
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>();
        let new_paid = continuity
            .paid_off_threads
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>();
        for thread in &mut document.plot.threads {
            if thread.setup_scene.as_deref() == Some(scene_id.as_str())
                && !new_planted.contains(thread.id.as_str())
            {
                thread.setup_scene = None;
            }
            if thread.payoff_scene.as_deref() == Some(scene_id.as_str())
                && !new_paid.contains(thread.id.as_str())
            {
                thread.payoff_scene = None;
            }
            if thread.status == ThreadStatus::PaidOff && thread.payoff_scene.is_none() {
                thread.status = if thread.setup_scene.is_some() {
                    ThreadStatus::Planted
                } else {
                    ThreadStatus::Open
                };
            } else if thread.status == ThreadStatus::Planted && thread.setup_scene.is_none() {
                thread.status = ThreadStatus::Open;
            }
        }
    }
    let mut entry_ids = document
        .ledger
        .entries
        .iter()
        .filter(|entry| entry.scene_id != scene_id)
        .map(|entry| entry.id.clone())
        .collect::<HashSet<_>>();
    document.ledger.entries.retain(|entry| entry.scene_id != scene_id);
    for entry in &continuity.entries {
        let id = if entry_ids.contains(&entry.id) || entry.id.trim().is_empty() {
            let id = next_id("ledger_", 4, entry_ids.iter().cloned());
            entry_ids.insert(id.clone());
            id
        } else {
            entry_ids.insert(entry.id.clone());
            entry.id.clone()
        };
        let mut next_entry = entry.clone();
        next_entry.id = id;
        next_entry.scene_id = scene_id.clone();
        next_entry.scene_revision = Some(accepted_revision);
        document.ledger.entries.push(next_entry);
    }
    for change in &continuity.relations {
        let from = change.from.clone();
        let to = change.to.clone();
        if change.close_previous {
            for relation in &mut document.relations.relations {
                if relation.from == from
                    && relation.to == to
                    && relation.kind == change.kind
                    && relation.valid_from != scene_id
                    && relation.valid_until.is_none()
                {
                    relation.valid_until = Some(scene_id.clone());
                }
            }
        }
        if document.relations.relations.iter().any(|relation| {
            relation.from == from
                && relation.to == to
                && relation.kind == change.kind
                && relation.valid_from != scene_id
                && relation.valid_until.is_none()
        }) {
            return Err(WorkflowError::Blocked(format!(
                "关系 {} → {}（{}）已有有效区间；请先关闭旧关系再变更",
                from, to, change.kind
            )));
        }
        let id = next_id(
            "rel_",
            4,
            document.relations.relations.iter().map(|relation| relation.id.clone()),
        );
        document.relations.relations.push(Relation {
            id,
            from,
            to,
            kind: change.kind.clone(),
            state: change.state.clone(),
            valid_from: scene_id.clone(),
            valid_until: None,
            evidence: change.evidence.clone(),
            note: change.note.clone(),
            origin: change.origin,
            extra: Default::default(),
        });
    }
    for event_id in &continuity.occurred_events {
        let event = document
            .plot
            .events
            .iter_mut()
            .find(|event| &event.id == event_id)
            .ok_or_else(|| WorkflowError::Stale(format!("事件已不存在：{event_id}")))?;
        if event
            .scene_id
            .as_deref()
            .is_some_and(|scene| scene != scene_id)
        {
            return Err(WorkflowError::Blocked(format!(
                "事件已属于其他场次：{event_id}"
            )));
        }
        event.scene_id = Some(scene_id.clone());
    }
    for thread_id in &continuity.planted_threads {
        let thread = document
            .plot
            .threads
            .iter_mut()
            .find(|thread| &thread.id == thread_id)
            .ok_or_else(|| WorkflowError::Stale(format!("剧情线程已不存在：{thread_id}")))?;
        if thread
            .setup_scene
            .as_deref()
            .is_some_and(|scene| scene != scene_id)
        {
            return Err(WorkflowError::Blocked(format!(
                "剧情线程已在其他场次埋设：{thread_id}"
            )));
        }
        thread.setup_scene = Some(scene_id.clone());
        if thread.status == ThreadStatus::Open {
            thread.status = ThreadStatus::Planted;
        }
    }
    for thread_id in &continuity.paid_off_threads {
        let thread = document
            .plot
            .threads
            .iter_mut()
            .find(|thread| &thread.id == thread_id)
            .ok_or_else(|| WorkflowError::Stale(format!("剧情线程已不存在：{thread_id}")))?;
        if thread
            .payoff_scene
            .as_deref()
            .is_some_and(|scene| scene != scene_id)
        {
            return Err(WorkflowError::Blocked(format!(
                "剧情线程已在其他场次回收：{thread_id}"
            )));
        }
        thread.payoff_scene = Some(scene_id.clone());
        thread.status = ThreadStatus::PaidOff;
    }
    document.ledger.revision = document.ledger.revision.saturating_add(1);
    let next_ledger_revision = document.ledger.revision;
    {
        let header = document.header_mut();
        header.ledger_revision = next_ledger_revision;
        header.revision = header.revision.saturating_add(1);
    }
    {
        let scene = &mut document.scenes[scene_index];
        scene.accepted = Some(accepted);
        scene.status = SceneStatus::Accepted;
        scene.stale = false;
        scene.continuity = None;
        scene.plan.context_version = expected_context;
    }
    document.sync_script_index();
    {
        let ledger_revision = document.header().ledger_revision;
        let workflow = &mut document.header_mut().workflow;
        workflow
            .transition(WorkflowPhase::WritingScene)
            .map_err(WorkflowError::InvalidTransition)?;
        workflow.interaction = None;
        workflow.in_flight = None;
        workflow.target_scene_id = None;
        workflow.revision_attempts = 0;
        workflow.set_checkpoint_at(ledger_revision, "场次采纳");
        workflow.touch();
    }
    sync_coarse(document);
    document.validate().map_err(|error| {
        WorkflowError::Blocked(format!("采纳事务校验失败，未提交：{error:#}"))
    })?;
    Ok(())
}

pub fn pause_workflow(document: &Aascript) -> Result<Aascript, WorkflowError> {
    let mut next = document.clone();
    let workflow = &next.header().workflow;
    if matches!(
        workflow.phase,
        WorkflowPhase::Idle | WorkflowPhase::Paused | WorkflowPhase::Completed | WorkflowPhase::Cancelled
    ) {
        return Err(WorkflowError::InvalidPhase(format!(
            "当前阶段 {} 不能暂停",
            workflow.phase.label()
        )));
    }
    if workflow.phase == WorkflowPhase::Failed {
        return Err(WorkflowError::InvalidPhase(
            "失败的阶段请使用重试或停止".into(),
        ));
    }
    let old = workflow.phase;
    let ledger_revision = next.header().ledger_revision;
    {
        let workflow = &mut next.header_mut().workflow;
        workflow.pause_phase = Some(old);
        workflow
            .transition(WorkflowPhase::Paused)
            .map_err(WorkflowError::InvalidTransition)?;
        workflow.in_flight = None;
        workflow.interaction = Some(
            InteractionRequest::new(InteractionKind::Paused, "创作工作流已暂停")
                .with_detail(format!(
                    "已保留当前产物和检查点；继续时从「{}」恢复。",
                    old.label()
                ))
                .with_options(&["resume", "stop"]),
        );
        workflow.set_checkpoint_at(ledger_revision, "用户主动暂停");
        workflow.touch();
    }
    sync_coarse(&mut next);
    Ok(next)
}

pub fn resume_workflow(document: &Aascript) -> Result<Aascript, WorkflowError> {
    let mut next = document.clone();
    let workflow = &next.header().workflow;
    if workflow.phase != WorkflowPhase::Paused {
        return Err(WorkflowError::InvalidPhase(format!(
            "当前阶段 {} 不是暂停状态",
            workflow.phase.label()
        )));
    }
    let resume = workflow
        .pause_phase
        .ok_or_else(|| WorkflowError::InvalidPhase("暂停状态缺少恢复点".into()))?;
    if matches!(resume, WorkflowPhase::Paused | WorkflowPhase::Failed | WorkflowPhase::Cancelled | WorkflowPhase::Completed | WorkflowPhase::Idle) {
        return Err(WorkflowError::InvalidPhase("恢复点无效".into()));
    }
    let ledger_revision = next.header().ledger_revision;
    {
        let workflow = &mut next.header_mut().workflow;
        workflow
            .transition(resume)
            .map_err(WorkflowError::InvalidTransition)?;
        workflow.interaction = None;
        workflow.in_flight = None;
        workflow.pause_phase = None;
        workflow.set_checkpoint_at(ledger_revision, "继续工作流");
        workflow.touch();
    }
    sync_coarse(&mut next);
    Ok(next)
}

pub fn stop_workflow(document: &Aascript) -> Result<Aascript, WorkflowError> {
    let mut next = document.clone();
    let workflow = &next.header().workflow;
    if matches!(
        workflow.phase,
        WorkflowPhase::Idle | WorkflowPhase::Completed | WorkflowPhase::Cancelled
    ) {
        return Err(WorkflowError::InvalidPhase(format!(
            "当前阶段 {} 不需要停止",
            workflow.phase.label()
        )));
    }
    let ledger_revision = next.header().ledger_revision;
    {
        let workflow = &mut next.header_mut().workflow;
        workflow
            .transition(WorkflowPhase::Cancelled)
            .map_err(WorkflowError::InvalidTransition)?;
        workflow.in_flight = None;
        workflow.pause_phase = None;
        workflow.interaction = None;
        workflow.target_scene_id = None;
        workflow.last_error = None;
        workflow.set_checkpoint_at(ledger_revision, "用户停止工作流");
        workflow.touch();
    }
    sync_coarse(&mut next);
    Ok(next)
}

pub fn retry_failed(document: &Aascript) -> Result<Aascript, WorkflowError> {
    let mut next = document.clone();
    let workflow = &next.header().workflow;
    if workflow.phase != WorkflowPhase::Failed {
        return Err(WorkflowError::InvalidPhase(format!(
            "当前阶段 {} 不是失败状态",
            workflow.phase.label()
        )));
    }
    let resume = workflow
        .failure_phase
        .ok_or_else(|| WorkflowError::InvalidPhase("失败状态缺少可重试阶段".into()))?;
    let ledger_revision = next.header().ledger_revision;
    {
        let workflow = &mut next.header_mut().workflow;
        workflow
            .transition(resume)
            .map_err(WorkflowError::InvalidTransition)?;
        workflow.interaction = None;
        workflow.in_flight = None;
        workflow.failure_phase = None;
        workflow.last_error = None;
        workflow.set_checkpoint_at(ledger_revision, "重试失败阶段");
        workflow.touch();
    }
    sync_coarse(&mut next);
    Ok(next)
}

pub fn fail_workflow(
    document: &Aascript,
    message: &str,
    usages: &[Option<ServerUsage>],
) -> Result<Aascript, WorkflowError> {
    let mut next = document.clone();
    let phase = next.header().workflow.phase;
    if matches!(
        phase,
        WorkflowPhase::Idle | WorkflowPhase::Completed | WorkflowPhase::Cancelled
    ) {
        return Err(WorkflowError::InvalidPhase(format!(
            "当前阶段 {} 不能标记失败",
            phase.label()
        )));
    }
    let ledger_revision = next.header().ledger_revision;
    let failed_label = next
        .header()
        .workflow
        .in_flight
        .as_ref()
        .map(|action| action.label().to_owned())
        .unwrap_or_else(|| phase.label().to_owned());
    {
        let workflow = &mut next.header_mut().workflow;
        if workflow.phase != WorkflowPhase::Failed {
            workflow.failure_phase = Some(workflow.phase);
            workflow
                .transition(WorkflowPhase::Failed)
                .map_err(WorkflowError::InvalidTransition)?;
        }
        workflow.in_flight = None;
        workflow.interaction = Some(
            InteractionRequest::new(InteractionKind::Failed, "当前阶段失败")
                .with_detail(message)
                .with_options(&["retry", "stop"]),
        );
        workflow.last_error = Some(message.to_owned());
        let mut usage = workflow.usage;
        for item in usages {
            usage.record(item.clone());
        }
        workflow.usage = usage;
        workflow.last_stage_label = failed_label;
        workflow.last_stage_usage = WorkflowUsage::from_records(usages);
        workflow.set_checkpoint_at(ledger_revision, "可恢复的阶段失败");
        workflow.touch();
    }
    sync_coarse(&mut next);
    Ok(next)
}

/// Account for attempts that were cancelled or not applied because the user
/// paused/stopped/edited while a request was in flight. It never changes the
/// phase and never invents token counts.
pub fn record_call_usage(
    document: &Aascript,
    usages: &[Option<ServerUsage>],
    stage_label: &str,
) -> Result<Aascript, WorkflowError> {
    let mut next = document.clone();
    let workflow = &mut next.header_mut().workflow;
    let mut usage = workflow.usage;
    for item in usages {
        usage.record(item.clone());
    }
    workflow.usage = usage;
    if !stage_label.trim().is_empty() {
        workflow.last_stage_label = stage_label.to_owned();
        workflow.last_stage_usage = WorkflowUsage::from_records(usages);
    }
    workflow.touch();
    Ok(next)
}

pub fn regenerate_outline(document: &Aascript) -> Result<Aascript, WorkflowError> {
    let mut next = document.clone();
    if !next.scenes.is_empty() {
        return Err(WorkflowError::Blocked(
            "已有场次时不能重新生成整份提纲，请继续当前分场或手动编辑".into(),
        ));
    }
    if let Some(workflow) = &next.header().workflow.interaction
        && workflow.kind == InteractionKind::Paused
    {
        next = resume_workflow(&next)?;
    }
    let phase = next.header().workflow.phase;
    if phase != WorkflowPhase::AwaitingOutlineApproval {
        return Err(WorkflowError::InvalidPhase(format!(
            "当前阶段 {} 不能重新生成提纲",
            phase.label()
        )));
    }
    let ledger_revision = next.header().ledger_revision;
    {
        let workflow = &mut next.header_mut().workflow;
        workflow.conflicts.clear();
        workflow.outline_fingerprint = None;
        workflow.plan_fingerprint = None;
        workflow.interaction = None;
        workflow.in_flight = None;
        workflow.target_scene_id = None;
        workflow.revision_attempts = 0;
        workflow
            .transition(WorkflowPhase::GeneratingOutline)
            .map_err(WorkflowError::InvalidTransition)?;
        workflow.set_checkpoint_at(ledger_revision, "重新生成提纲");
        workflow.touch();
    }
    sync_coarse(&mut next);
    Ok(next)
}

pub fn regenerate_plan(document: &Aascript) -> Result<Aascript, WorkflowError> {
    let mut next = document.clone();
    if next
        .scenes
        .iter()
        .any(|scene| scene.status.is_accepted() || scene.accepted.is_some())
    {
        return Err(WorkflowError::Blocked(
            "已有已采纳场次，不能重新生成整份分场规划".into(),
        ));
    }
    if let Some(workflow) = &next.header().workflow.interaction
        && workflow.kind == InteractionKind::Paused
    {
        next = resume_workflow(&next)?;
    }
    let phase = next.header().workflow.phase;
    if phase != WorkflowPhase::AwaitingPlanApproval {
        return Err(WorkflowError::InvalidPhase(format!(
            "当前阶段 {} 不能重新生成分场规划",
            phase.label()
        )));
    }
    let outline = outline_fingerprint(&next);
    let ledger_revision = next.header().ledger_revision;
    {
        let workflow = &mut next.header_mut().workflow;
        workflow.outline_fingerprint = Some(outline);
        workflow.plan_fingerprint = None;
        workflow.conflicts.clear();
        workflow.interaction = None;
        workflow.in_flight = None;
        workflow.target_scene_id = None;
        workflow.revision_attempts = 0;
        workflow
            .transition(WorkflowPhase::GeneratingPlan)
            .map_err(WorkflowError::InvalidTransition)?;
        workflow.set_checkpoint_at(ledger_revision, "重新生成分场规划");
        workflow.touch();
    }
    sync_coarse(&mut next);
    Ok(next)
}

pub fn regenerate_scene(document: &Aascript) -> Result<Aascript, WorkflowError> {
    let mut next = document.clone();
    let workflow = &next.header().workflow;
    if workflow.phase != WorkflowPhase::AwaitingSceneAcceptance {
        return Err(WorkflowError::InvalidPhase(format!(
            "当前阶段 {} 不能重新生成当前场",
            workflow.phase.label()
        )));
    }
    let scene_id = workflow
        .target_scene_id
        .clone()
        .ok_or_else(|| WorkflowError::InvalidPhase("当前没有目标场次".into()))?;
    let ledger_revision = next.header().ledger_revision;
    {
        let workflow = &mut next.header_mut().workflow;
        workflow.interaction = None;
        workflow.in_flight = None;
        workflow.target_scene_id = Some(scene_id.clone());
        workflow.revision_attempts = 0;
        workflow
            .transition(WorkflowPhase::WritingScene)
            .map_err(WorkflowError::InvalidTransition)?;
        workflow.set_checkpoint_at(ledger_revision, "重新生成当前场");
        workflow.touch();
    }
    if let Some(scene) = next.scene_mut(&scene_id) {
        scene.audit = AuditState {
            status: AuditStatus::NotAudited,
            note: "已重新生成当前场候选，旧审校失效".into(),
            ..Default::default()
        };
        scene.continuity = None;
    }
    sync_coarse(&mut next);
    Ok(next)
}

pub fn review_again(document: &Aascript) -> Result<Aascript, WorkflowError> {
    let mut next = document.clone();
    let workflow = &next.header().workflow;
    if workflow.phase != WorkflowPhase::AwaitingSceneAcceptance {
        return Err(WorkflowError::InvalidPhase(format!(
            "当前阶段 {} 不能再次审校",
            workflow.phase.label()
        )));
    }
    let ledger_revision = next.header().ledger_revision;
    {
        let workflow = &mut next.header_mut().workflow;
        workflow.interaction = None;
        workflow.in_flight = None;
        workflow
            .transition(WorkflowPhase::ReviewingScene)
            .map_err(WorkflowError::InvalidTransition)?;
        workflow.set_checkpoint_at(ledger_revision, "用户要求再次审校");
        workflow.touch();
    }
    sync_coarse(&mut next);
    Ok(next)
}

pub fn recover_interrupted(document: &Aascript) -> Result<(Aascript, bool), WorkflowError> {
    let mut next = document.clone();
    let phase = next.header().workflow.phase;
    let has_flight = next.header().workflow.in_flight.is_some();
    let active = phase.is_model_phase() || phase == WorkflowPhase::ValidatingScene;
    if !has_flight && !active {
        return Ok((next, false));
    }
    let ledger_revision = next.header().ledger_revision;
    let original_phase = phase;
    {
        let workflow = &mut next.header_mut().workflow;
        workflow.pause_phase = Some(if phase == WorkflowPhase::ValidatingScene {
            WorkflowPhase::ReviewingScene
        } else {
            phase
        });
        if phase != WorkflowPhase::Paused {
            workflow
                .transition(WorkflowPhase::Paused)
                .map_err(WorkflowError::InvalidTransition)?;
        }
        workflow.in_flight = None;
        workflow.interaction = Some(
            InteractionRequest::new(InteractionKind::Recovered, "检测到上次中断的创作任务")
                .with_detail(format!(
                    "已恢复到安全暂停状态（原阶段「{}」）；不会自动重新发起付费请求，也不会重复生成已采纳场次。请确认后继续。",
                    original_phase.label()
                ))
                .with_options(&["resume", "stop"]),
        );
        if has_flight {
            workflow.usage.record(None);
            if let Some(action) = workflow.in_flight.clone() {
                workflow.last_stage_label = action.label().to_owned();
            }
            workflow.last_stage_usage = WorkflowUsage::from_records(&[None]);
        }
        workflow.set_checkpoint_at(ledger_revision, "异常退出后恢复检查点");
        workflow.touch();
    }
    sync_coarse(&mut next);
    Ok((next, true))
}
