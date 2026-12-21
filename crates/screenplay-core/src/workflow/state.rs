//! Persistent workflow state and the explicit phase transition table.
//!
//! The model never chooses the next phase. All transitions go through
//! [`WorkflowState::transition`], which rejects every edge not listed here and
//! checks the saved resume/failure phase when leaving `Paused` or `Failed`.

use super::dto::{AnalysisDraft, ConflictDraft, RelationDraft};
use crate::artifact::*;
use aa_agent_api::ServerUsage;
use serde::{Deserialize, Serialize};

pub const WORKFLOW_VERSION: u32 = 1;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowPhase {
    Idle,
    Preparing,
    GeneratingOutline,
    AwaitingOutlineApproval,
    GeneratingPlan,
    AwaitingPlanApproval,
    WritingScene,
    ValidatingScene,
    ReviewingScene,
    RevisingScene,
    ExtractingLedger,
    AwaitingSceneAcceptance,
    Paused,
    Failed,
    Completed,
    Cancelled,
}

impl Default for WorkflowPhase {
    fn default() -> Self {
        Self::Idle
    }
}

impl WorkflowPhase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "未开始",
            Self::Preparing => "分析创作需求",
            Self::GeneratingOutline => "生成故事提纲",
            Self::AwaitingOutlineApproval => "等待确认提纲",
            Self::GeneratingPlan => "规划分集与场次",
            Self::AwaitingPlanApproval => "等待确认分场规划",
            Self::WritingScene => "编写单场剧本",
            Self::ValidatingScene => "本地结构校验",
            Self::ReviewingScene => "连续性审校",
            Self::RevisingScene => "定向修订",
            Self::ExtractingLedger => "整理连续性变化",
            Self::AwaitingSceneAcceptance => "等待采纳场次",
            Self::Paused => "已暂停",
            Self::Failed => "已失败",
            Self::Completed => "已完成",
            Self::Cancelled => "已停止",
        }
    }

    pub fn is_waiting(self) -> bool {
        matches!(
            self,
            Self::AwaitingOutlineApproval | Self::AwaitingPlanApproval | Self::AwaitingSceneAcceptance
        )
    }

    /// A phase in which a model request may be scheduled.
    pub fn is_model_phase(self) -> bool {
        matches!(
            self,
            Self::Preparing
                | Self::GeneratingOutline
                | Self::GeneratingPlan
                | Self::WritingScene
                | Self::ReviewingScene
                | Self::RevisingScene
                | Self::ExtractingLedger
        )
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Cancelled)
    }

    /// Coarse value kept in `.aascript`'s existing `workflowStage` field for
    /// older SP01/SP02 editors and the status bar.
    pub fn coarse(self) -> WorkflowStage {
        match self {
            Self::Idle => WorkflowStage::Intake,
            Self::Preparing => WorkflowStage::Intake,
            Self::GeneratingOutline | Self::AwaitingOutlineApproval => WorkflowStage::Outline,
            Self::GeneratingPlan | Self::AwaitingPlanApproval => WorkflowStage::Plan,
            Self::WritingScene => WorkflowStage::Draft,
            Self::ValidatingScene | Self::ReviewingScene | Self::RevisingScene => {
                WorkflowStage::Audit
            }
            Self::ExtractingLedger => WorkflowStage::Ledger,
            Self::AwaitingSceneAcceptance => WorkflowStage::Accept,
            Self::Paused => WorkflowStage::Checkpoint,
            Self::Failed | Self::Cancelled => WorkflowStage::Intake,
            Self::Completed => WorkflowStage::Checkpoint,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowAction {
    GenerateAnalysis,
    GenerateOutline,
    GeneratePlan,
    WriteScene { scene_id: String },
    ReviewScene { scene_id: String },
    ReviseScene { scene_id: String },
    ExtractLedger { scene_id: String },
}

impl WorkflowAction {
    pub fn phase(&self) -> WorkflowPhase {
        match self {
            Self::GenerateAnalysis => WorkflowPhase::Preparing,
            Self::GenerateOutline => WorkflowPhase::GeneratingOutline,
            Self::GeneratePlan => WorkflowPhase::GeneratingPlan,
            Self::WriteScene { .. } => WorkflowPhase::WritingScene,
            Self::ReviewScene { .. } => WorkflowPhase::ReviewingScene,
            Self::ReviseScene { .. } => WorkflowPhase::RevisingScene,
            Self::ExtractLedger { .. } => WorkflowPhase::ExtractingLedger,
        }
    }

    pub fn stage(&self) -> aa_agent_api::GenerationStage {
        use aa_agent_api::GenerationStage as G;
        match self {
            Self::GenerateAnalysis => G::WorkflowAnalysis,
            Self::GenerateOutline => G::WorkflowOutline,
            Self::GeneratePlan => G::WorkflowPlan,
            Self::WriteScene { .. } => G::WorkflowScene,
            Self::ReviewScene { .. } => G::WorkflowAudit,
            Self::ReviseScene { .. } => G::WorkflowRevision,
            Self::ExtractLedger { .. } => G::WorkflowLedger,
        }
    }

    pub fn contract(&self) -> super::dto::Contract {
        super::dto::Contract::from_action(self.clone())
    }

    pub fn scene_id(&self) -> Option<&str> {
        match self {
            Self::WriteScene { scene_id }
            | Self::ReviewScene { scene_id }
            | Self::ReviseScene { scene_id }
            | Self::ExtractLedger { scene_id } => Some(scene_id),
            _ => None,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::GenerateAnalysis => "分析创作需求",
            Self::GenerateOutline => "生成故事提纲",
            Self::GeneratePlan => "规划分集与场次",
            Self::WriteScene { .. } => "编写单场剧本",
            Self::ReviewScene { .. } => "连续性审校",
            Self::ReviseScene { .. } => "定向修订",
            Self::ExtractLedger { .. } => "整理连续性变化",
        }
    }
}

impl super::dto::Contract {
    pub fn from_action(action: WorkflowAction) -> Self {
        match action {
            WorkflowAction::GenerateAnalysis => Self::Analysis,
            WorkflowAction::GenerateOutline => Self::Outline,
            WorkflowAction::GeneratePlan => Self::Plan,
            WorkflowAction::WriteScene { .. } => Self::Scene,
            WorkflowAction::ReviewScene { .. } => Self::Audit,
            WorkflowAction::ReviseScene { .. } => Self::Revision,
            WorkflowAction::ExtractLedger { .. } => Self::Ledger,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InteractionKind {
    OutlineApproval,
    PlanApproval,
    SceneAcceptance,
    RevisionLimit,
    InputConflict,
    UpstreamChanged,
    RevalidationRequired,
    Recovered,
    ContextUnavailable,
    Failed,
    Paused,
}

impl InteractionKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::OutlineApproval => "确认故事提纲",
            Self::PlanApproval => "确认分集与分场规划",
            Self::SceneAcceptance => "确认采纳场次",
            Self::RevisionLimit => "修订达到上限",
            Self::InputConflict => "创作约束冲突",
            Self::UpstreamChanged => "上游事实已变化",
            Self::RevalidationRequired => "需要重新审校",
            Self::Recovered => "已从中断恢复",
            Self::ContextUnavailable => "上下文不足",
            Self::Failed => "阶段失败",
            Self::Paused => "已暂停",
        }
    }
}

/// A uniform waiting request. Future `ask_user` interactions can grow from
/// this structure without moving confirmation logic into UI callbacks.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct InteractionRequest {
    pub kind: InteractionKind,
    pub title: String,
    pub detail: String,
    pub scene_id: Option<String>,
    pub blocking: usize,
    pub warnings: usize,
    pub options: Vec<String>,
    pub allow_free_text: bool,
    #[serde(flatten)]
    pub extra: Extras,
}

impl Default for InteractionRequest {
    fn default() -> Self {
        Self {
            kind: InteractionKind::Paused,
            title: String::new(),
            detail: String::new(),
            scene_id: None,
            blocking: 0,
            warnings: 0,
            options: Vec::new(),
            allow_free_text: false,
            extra: Extras::new(),
        }
    }
}

impl InteractionRequest {
    pub fn new(kind: InteractionKind, title: impl Into<String>) -> Self {
        Self {
            kind,
            title: title.into(),
            ..Default::default()
        }
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    pub fn with_scene(mut self, scene_id: Option<String>) -> Self {
        self.scene_id = scene_id;
        self
    }

    pub fn with_counts(mut self, blocking: usize, warnings: usize) -> Self {
        self.blocking = blocking;
        self.warnings = warnings;
        self
    }

    pub fn with_options(mut self, options: &[&str]) -> Self {
        self.options = options.iter().map(|value| (*value).to_owned()).collect();
        self
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowParameters {
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub style_summary: String,
    #[serde(default)]
    pub style_rules: Vec<String>,
    #[serde(default)]
    pub audience: String,
    #[serde(default)]
    pub target_episodes: Option<u32>,
    #[serde(default)]
    pub target_scenes: Option<u32>,
    #[serde(default)]
    pub episode_minutes: Option<u32>,
    #[serde(default)]
    pub narrative_pov: String,
    #[serde(default)]
    pub narration: String,
    #[serde(default)]
    pub constraints: Vec<String>,
    #[serde(default)]
    pub forbidden: Vec<String>,
    #[serde(default)]
    pub notes: String,
}

impl WorkflowParameters {
    pub fn from_document(document: &crate::document::Aascript) -> Self {
        let header = document.header();
        let target = &header.input.target;
        Self {
            language: header.language.clone(),
            style_summary: document.bible.style.summary.clone(),
            style_rules: document
                .bible
                .style
                .rules
                .iter()
                .map(|rule| rule.text.clone())
                .collect(),
            audience: target.audience.clone(),
            target_episodes: target.episodes,
            target_scenes: target.scenes,
            episode_minutes: target.episode_minutes,
            narrative_pov: target.narrative_pov.clone(),
            narration: target.narration.clone(),
            constraints: header
                .input
                .constraints
                .iter()
                .map(|constraint| constraint.text.clone())
                .collect(),
            forbidden: target.forbidden.clone(),
            notes: target.notes.clone(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowCheckpoint {
    pub revision: u64,
    pub phase: WorkflowPhase,
    #[serde(default)]
    pub scene_id: Option<String>,
    pub ledger_revision: u64,
    pub reason: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ContextManifest {
    #[serde(default)]
    pub stage: String,
    #[serde(default)]
    pub input_chars: usize,
    #[serde(default)]
    pub source_chars: usize,
    #[serde(default)]
    pub total_chars: usize,
    #[serde(default)]
    pub included: Vec<String>,
    #[serde(default)]
    pub omitted: Vec<String>,
    #[serde(default)]
    pub estimated_tokens: usize,
}

impl ContextManifest {
    pub fn label(&self) -> String {
        let mut text = format!(
            "{}：输入 {} 字，来源 {} 字，上下文约 {} 字",
            self.stage, self.input_chars, self.source_chars, self.total_chars
        );
        if !self.omitted.is_empty() {
            text.push_str(&format!("，省略 {}", self.omitted.join("、")));
        }
        text
    }
}

/// Only server-reported values enter this total. A request with no reported
/// usage increments `unknown`; mixed results are always labelled partial.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowUsage {
    #[serde(default)]
    pub input: u64,
    #[serde(default)]
    pub output: u64,
    #[serde(default)]
    pub total: u64,
    #[serde(default)]
    pub cached: u64,
    #[serde(default)]
    pub cached_reports: u32,
    #[serde(default)]
    pub reported: u32,
    #[serde(default)]
    pub unknown: u32,
}

impl WorkflowUsage {
    pub fn from_records(records: &[Option<ServerUsage>]) -> Self {
        let mut usage = Self::default();
        for record in records {
            usage.record(record.clone());
        }
        usage
    }

    pub fn record(&mut self, usage: Option<ServerUsage>) {
        match usage {
            Some(usage) => {
                self.input = self.input.saturating_add(usage.input);
                self.output = self.output.saturating_add(usage.output);
                self.total = self.total.saturating_add(usage.total);
                if let Some(cached) = usage.cached {
                    self.cached = self.cached.saturating_add(cached);
                    self.cached_reports = self.cached_reports.saturating_add(1);
                }
                self.reported = self.reported.saturating_add(1);
            }
            None => self.unknown = self.unknown.saturating_add(1),
        }
    }

    pub fn requests(&self) -> u32 {
        self.reported.saturating_add(self.unknown)
    }

    pub fn label(&self) -> String {
        if self.requests() == 0 {
            return "本次工作流尚无实际用量".into();
        }
        if self.reported == 0 {
            return format!("用量未知（已请求 {} 次，服务端均未上报）", self.unknown);
        }
        let mut text = format!("{} tokens", self.total);
        if self.unknown > 0 {
            text.push_str(&format!("（部分，{} 次未上报）", self.unknown));
        }
        if self.cached_reports > 0 {
            text.push_str(&format!(" · 缓存命中 {}", self.cached));
        }
        text
    }

    pub fn detail_label(&self) -> String {
        format!(
            "输入 {} · 输出 {} · 合计 {} · 已上报 {} 次 · 未上报 {} 次",
            self.input, self.output, self.total, self.reported, self.unknown
        )
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowState {
    #[serde(default = "workflow_version")]
    pub version: u32,
    #[serde(default)]
    pub run_id: String,
    #[serde(default)]
    pub phase: WorkflowPhase,
    #[serde(default)]
    pub input_kind: InputKind,
    #[serde(default)]
    pub parameters: WorkflowParameters,
    #[serde(default)]
    pub analysis: Option<AnalysisDraft>,
    #[serde(default)]
    pub conflicts: Vec<ConflictDraft>,
    /// Relationship drafts from the confirmed outline. They have no valid
    /// scene yet, so they are converted to formal relation edges only when the
    /// scene plan fixes the first valid scene.
    #[serde(default)]
    pub outline_relations: Vec<RelationDraft>,
    #[serde(default)]
    pub request_sequence: u64,
    #[serde(default)]
    pub interaction: Option<InteractionRequest>,
    #[serde(default)]
    pub pause_phase: Option<WorkflowPhase>,
    #[serde(default)]
    pub failure_phase: Option<WorkflowPhase>,
    #[serde(default)]
    pub in_flight: Option<WorkflowAction>,
    #[serde(default)]
    pub target_scene_id: Option<String>,
    #[serde(default)]
    pub input_fingerprint: String,
    #[serde(default)]
    pub outline_fingerprint: Option<String>,
    #[serde(default)]
    pub plan_fingerprint: Option<String>,
    #[serde(default)]
    pub revision_attempts: u32,
    #[serde(default)]
    pub format_attempts: u32,
    #[serde(default)]
    pub workflow_revision: u64,
    #[serde(default)]
    pub last_checkpoint: Option<WorkflowCheckpoint>,
    #[serde(default)]
    pub last_context: Option<ContextManifest>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub usage: WorkflowUsage,
    /// Usage accounting for the most recent stage (all of its requests,
    /// including bounded format-repair retries).
    #[serde(default)]
    pub last_stage_label: String,
    #[serde(default)]
    pub last_stage_usage: WorkflowUsage,
    #[serde(default)]
    pub extra: Extras,
}

fn workflow_version() -> u32 {
    WORKFLOW_VERSION
}

impl Default for WorkflowState {
    fn default() -> Self {
        Self {
            version: WORKFLOW_VERSION,
            run_id: String::new(),
            phase: WorkflowPhase::Idle,
            input_kind: InputKind::default(),
            parameters: WorkflowParameters::default(),
            analysis: None,
            conflicts: Vec::new(),
            outline_relations: Vec::new(),
            request_sequence: 0,
            interaction: None,
            pause_phase: None,
            failure_phase: None,
            in_flight: None,
            target_scene_id: None,
            input_fingerprint: String::new(),
            outline_fingerprint: None,
            plan_fingerprint: None,
            revision_attempts: 0,
            format_attempts: 0,
            workflow_revision: 0,
            last_checkpoint: None,
            last_context: None,
            last_error: None,
            usage: WorkflowUsage::default(),
            last_stage_label: String::new(),
            last_stage_usage: WorkflowUsage::default(),
            extra: Extras::new(),
        }
    }
}

impl WorkflowState {
    pub fn has_active_run(&self) -> bool {
        !matches!(
            self.phase,
            WorkflowPhase::Idle | WorkflowPhase::Completed | WorkflowPhase::Cancelled
        )
    }

    pub fn is_blocking_wait(&self) -> bool {
        self.interaction
            .as_ref()
            .is_some_and(|interaction| interaction.blocking > 0)
    }

    pub fn touch(&mut self) {
        self.workflow_revision = self.workflow_revision.saturating_add(1);
    }

    pub fn clear_in_flight(&mut self) {
        self.in_flight = None;
    }

    pub fn set_checkpoint(&mut self, document: &crate::document::Aascript, reason: &str) {
        self.set_checkpoint_at(document.header().ledger_revision, reason);
    }

    pub fn set_checkpoint_at(&mut self, ledger_revision: u64, reason: &str) {
        self.last_checkpoint = Some(WorkflowCheckpoint {
            revision: self.workflow_revision,
            phase: self.phase,
            scene_id: self.target_scene_id.clone(),
            ledger_revision,
            reason: reason.to_owned(),
        });
    }

    /// Reject illegal transitions, including mismatched pause/retry phases.
    pub fn transition(&mut self, to: WorkflowPhase) -> Result<(), String> {
        let from = self.phase;
        if from == to {
            return Err(format!("阶段已在 {}", to.label()));
        }
        let allowed = match from {
            WorkflowPhase::Idle => matches!(to, WorkflowPhase::Preparing),
            WorkflowPhase::Preparing => matches!(
                to,
                WorkflowPhase::GeneratingOutline
                    | WorkflowPhase::Paused
                    | WorkflowPhase::Failed
                    | WorkflowPhase::Cancelled
            ),
            WorkflowPhase::GeneratingOutline => matches!(
                to,
                WorkflowPhase::AwaitingOutlineApproval
                    | WorkflowPhase::GeneratingOutline
                    | WorkflowPhase::Paused
                    | WorkflowPhase::Failed
                    | WorkflowPhase::Cancelled
            ),
            WorkflowPhase::AwaitingOutlineApproval => matches!(
                to,
                WorkflowPhase::GeneratingOutline
                    | WorkflowPhase::GeneratingPlan
                    | WorkflowPhase::Paused
                    | WorkflowPhase::Failed
                    | WorkflowPhase::Cancelled
            ),
            WorkflowPhase::GeneratingPlan => matches!(
                to,
                WorkflowPhase::AwaitingPlanApproval
                    | WorkflowPhase::Paused
                    | WorkflowPhase::Failed
                    | WorkflowPhase::Cancelled
            ),
            WorkflowPhase::AwaitingPlanApproval => matches!(
                to,
                WorkflowPhase::GeneratingPlan
                    | WorkflowPhase::WritingScene
                    | WorkflowPhase::AwaitingOutlineApproval
                    | WorkflowPhase::Paused
                    | WorkflowPhase::Failed
                    | WorkflowPhase::Cancelled
            ),
            WorkflowPhase::WritingScene => matches!(
                to,
                WorkflowPhase::ValidatingScene
                    | WorkflowPhase::Paused
                    | WorkflowPhase::Failed
                    | WorkflowPhase::Cancelled
                    | WorkflowPhase::AwaitingOutlineApproval
                    | WorkflowPhase::AwaitingPlanApproval
                    | WorkflowPhase::Completed
            ),
            WorkflowPhase::ValidatingScene => matches!(
                to,
                WorkflowPhase::ReviewingScene
                    | WorkflowPhase::WritingScene
                    | WorkflowPhase::Paused
                    | WorkflowPhase::Failed
                    | WorkflowPhase::Cancelled
            ),
            WorkflowPhase::ReviewingScene => matches!(
                to,
                WorkflowPhase::RevisingScene
                    | WorkflowPhase::ExtractingLedger
                    | WorkflowPhase::WritingScene
                    | WorkflowPhase::AwaitingSceneAcceptance
                    | WorkflowPhase::Paused
                    | WorkflowPhase::Failed
                    | WorkflowPhase::Cancelled
            ),
            WorkflowPhase::RevisingScene => matches!(
                to,
                WorkflowPhase::ValidatingScene
                    | WorkflowPhase::ReviewingScene
                    | WorkflowPhase::Paused
                    | WorkflowPhase::Failed
                    | WorkflowPhase::Cancelled
            ),
            WorkflowPhase::ExtractingLedger => matches!(
                to,
                WorkflowPhase::AwaitingSceneAcceptance
                    | WorkflowPhase::ReviewingScene
                    | WorkflowPhase::WritingScene
                    | WorkflowPhase::Paused
                    | WorkflowPhase::Failed
                    | WorkflowPhase::Cancelled
            ),
            WorkflowPhase::AwaitingSceneAcceptance => matches!(
                to,
                WorkflowPhase::WritingScene
                    | WorkflowPhase::ReviewingScene
                    | WorkflowPhase::AwaitingPlanApproval
                    | WorkflowPhase::Paused
                    | WorkflowPhase::Failed
                    | WorkflowPhase::Completed
                    | WorkflowPhase::Cancelled
            ),
            WorkflowPhase::Paused => {
                to == WorkflowPhase::Cancelled
                    || self.pause_phase == Some(to)
                    || matches!(to, WorkflowPhase::Idle)
            }
            WorkflowPhase::Failed => {
                to == WorkflowPhase::Paused
                    || to == WorkflowPhase::Cancelled
                    || self.failure_phase == Some(to)
                    || to == WorkflowPhase::Idle
            }
            WorkflowPhase::Cancelled => matches!(to, WorkflowPhase::Idle),
            WorkflowPhase::Completed => {
                matches!(to, WorkflowPhase::Idle | WorkflowPhase::Paused)
            }
        };
        if !allowed {
            return Err(format!(
                "非法工作流状态转换：{} → {}",
                from.label(),
                to.label()
            ));
        }
        self.phase = to;
        if to != WorkflowPhase::Paused {
            self.pause_phase = None;
        }
        if to != WorkflowPhase::Failed {
            self.failure_phase = None;
        }
        self.touch();
        Ok(())
    }

    /// A start for a brand-new run, used only after the terminal/idle phases.
    pub fn begin_new_run(
        &mut self,
        run_id: &str,
        input_kind: InputKind,
        parameters: WorkflowParameters,
        input_fingerprint: &str,
    ) -> Result<(), String> {
        if self.has_active_run() {
            return Err("当前文档已有尚未结束的创作工作流".into());
        }
        if self.phase != WorkflowPhase::Idle {
            // A completed or explicitly stopped run may be restarted only
            // through the explicit Idle edge, then Preparing.
            self.transition(WorkflowPhase::Idle)?;
        }
        self.transition(WorkflowPhase::Preparing)?;
        self.run_id = run_id.to_owned();
        self.input_kind = input_kind;
        self.parameters = parameters;
        self.analysis = None;
        self.conflicts.clear();
        self.outline_relations.clear();
        self.request_sequence = 0;
        self.interaction = None;
        self.pause_phase = None;
        self.failure_phase = None;
        self.in_flight = None;
        self.target_scene_id = None;
        self.input_fingerprint = input_fingerprint.to_owned();
        self.outline_fingerprint = None;
        self.plan_fingerprint = None;
        self.revision_attempts = 0;
        self.format_attempts = 0;
        self.last_error = None;
        self.last_context = None;
        self.usage = WorkflowUsage::default();
        self.last_stage_label.clear();
        self.last_stage_usage = WorkflowUsage::default();
        self.workflow_revision = 0;
        self.last_checkpoint = None;
        self.touch();
        Ok(())
    }
}

/// The call-side version token. Any edit invalidates a generated response;
/// the engine never applies a result built from an older document snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowBasis {
    pub run_id: String,
    pub document_version: String,
    pub action: WorkflowAction,
}

#[derive(Clone, Debug)]
pub struct WorkflowCall {
    pub request: aa_agent_api::SingleStageRequest,
    pub action: WorkflowAction,
    pub contract: super::dto::Contract,
    pub basis: WorkflowBasis,
    pub manifest: ContextManifest,
    pub sources: Vec<SourceDescriptor>,
    /// Allowed raw chunks for indexed evidence resolution. Short SP03 sources
    /// have `None` and keep their existing start/end validation path.
    pub evidence_scope: Option<std::sync::Arc<crate::source_index::EvidenceScope>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceDescriptor {
    pub id: String,
    pub title: String,
    pub chars: usize,
    pub sha256: Option<String>,
}
