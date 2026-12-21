//! Typed screenplay artifacts and the extension-field preservation policy.
//!
//! Every persisted object carries a flattened extension map. New fields added by
//! a later writer therefore survive an older workbench opening and saving the
//! document. A future *format version* is still rejected in `package`.
use serde::{Deserialize, Serialize};
use serde_json::Value as V;
use std::collections::BTreeMap;

pub type Extras = BTreeMap<String, V>;

fn default_language() -> String {
    "zh-CN".into()
}

fn default_revision() -> u64 {
    1
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum InputKind {
    #[default]
    Idea,
    Description,
    Novel,
}

impl InputKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idea => "剧本 idea",
            Self::Description => "故事描述",
            Self::Novel => "小说",
        }
    }

    pub fn contract(self) -> &'static str {
        match self {
            Self::Idea => "用户明确写出的限制是硬约束，其余世界、人物、事件可以原创并标为 invented。",
            Self::Description => "用户写出的人物、关系、事件、顺序和结局是既定事实，补写内容标为 inferred。",
            Self::Novel => "来源文本是事实权威，核心事实必须能追溯到来源证据，缺口不补造。",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum IngestPath {
    #[default]
    Direct,
    Indexed,
    Hierarchical,
}

impl IngestPath {
    pub fn label(self) -> &'static str {
        match self {
            Self::Direct => "直接使用",
            Self::Indexed => "章节索引",
            Self::Hierarchical => "分层索引",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum FactOrigin {
    #[default]
    User,
    Source,
    Inferred,
    Invented,
}

impl FactOrigin {
    pub fn label(self) -> &'static str {
        match self {
            Self::User => "用户",
            Self::Source => "来源",
            Self::Inferred => "推断",
            Self::Invented => "原创",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum SceneStatus {
    #[default]
    Planned,
    Drafted,
    Audited,
    Accepted,
    Applied,
    Stale,
}

impl SceneStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Planned => "已规划",
            Self::Drafted => "已有草稿",
            Self::Audited => "已审校",
            Self::Accepted => "已采纳",
            Self::Applied => "已应用",
            Self::Stale => "已过期",
        }
    }

    pub fn is_accepted(self) -> bool {
        matches!(self, Self::Accepted | Self::Applied)
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum BlockKind {
    #[default]
    Dialogue,
    Narration,
    VisualNote,
}

impl BlockKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Dialogue => "对白",
            Self::Narration => "旁白",
            Self::VisualNote => "画面提示",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum EventStatus {
    #[default]
    Kept,
    Cut,
    Merged,
}

impl EventStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Kept => "保留",
            Self::Cut => "删除",
            Self::Merged => "合并",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThreadStatus {
    #[default]
    Open,
    Planted,
    PaidOff,
    Abandoned,
}

impl ThreadStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "推进中",
            Self::Planted => "已埋设",
            Self::PaidOff => "已回收",
            Self::Abandoned => "已放弃",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum AuditStatus {
    #[default]
    NotAudited,
    Passed,
    NeedsRevision,
    Failed,
}

impl AuditStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::NotAudited => "未审校",
            Self::Passed => "审校通过",
            Self::NeedsRevision => "需要修订",
            Self::Failed => "审校未通过",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    #[default]
    Info,
    Warning,
    Blocking,
}

impl Severity {
    pub fn label(self) -> &'static str {
        match self {
            Self::Info => "提示",
            Self::Warning => "警告",
            Self::Blocking => "阻断",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum StateChangeKind {
    #[default]
    Knows,
    Forgets,
    Location,
    Injury,
    Heal,
    Acquires,
    Loses,
    Other,
}

impl StateChangeKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Knows => "获知",
            Self::Forgets => "遗忘",
            Self::Location => "位置",
            Self::Injury => "受伤",
            Self::Heal => "恢复",
            Self::Acquires => "获得",
            Self::Loses => "失去",
            Self::Other => "其他",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowStage {
    #[default]
    Intake,
    Index,
    Outline,
    OutlineReview,
    Plan,
    Draft,
    Audit,
    Accept,
    Ledger,
    Checkpoint,
    Apply,
}

impl WorkflowStage {
    pub fn label(self) -> &'static str {
        match self {
            Self::Intake => "输入整理",
            Self::Index => "来源索引",
            Self::Outline => "总编剧提纲",
            Self::OutlineReview => "提纲审阅",
            Self::Plan => "分场规划",
            Self::Draft => "剧本写作",
            Self::Audit => "审校",
            Self::Accept => "待采纳",
            Self::Ledger => "连续性账本",
            Self::Checkpoint => "检查点",
            Self::Apply => "工程映射",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScriptFile {
    pub format: String,
    pub version: u32,
    pub script: ScriptHeader,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScriptHeader {
    pub id: String,
    pub title: String,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default)]
    pub input: InputSpec,
    #[serde(default)]
    pub episodes: Vec<Episode>,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub ledger_revision: u64,
    #[serde(default)]
    pub workflow_stage: WorkflowStage,
    #[serde(default)]
    pub workflow: crate::workflow::WorkflowState,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InputSpec {
    #[serde(default)]
    pub kind: InputKind,
    #[serde(default)]
    pub ingest: IngestPath,
    #[serde(default)]
    pub brief: String,
    #[serde(default)]
    pub source_refs: Vec<String>,
    #[serde(default)]
    pub constraints: Vec<Constraint>,
    #[serde(default)]
    pub target: TargetSpec,
    #[serde(default, flatten)]
    pub extra: Extras,
}

impl Default for InputSpec {
    fn default() -> Self {
        Self {
            kind: InputKind::Idea,
            ingest: IngestPath::Direct,
            brief: String::new(),
            source_refs: Vec::new(),
            constraints: Vec::new(),
            target: TargetSpec::default(),
            extra: Extras::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Constraint {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub origin: FactOrigin,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct TargetSpec {
    #[serde(default)]
    pub episodes: Option<u32>,
    #[serde(default)]
    pub scenes: Option<u32>,
    #[serde(default)]
    pub audience: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub episode_minutes: Option<u32>,
    #[serde(default)]
    pub narrative_pov: String,
    #[serde(default)]
    pub narration: String,
    #[serde(default)]
    pub forbidden: Vec<String>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Episode {
    pub id: String,
    #[serde(default)]
    pub number: u32,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub purpose: String,
    #[serde(default)]
    pub scenes: Vec<SceneSummary>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SceneSummary {
    pub id: String,
    #[serde(default)]
    pub order: u32,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub status: SceneStatus,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Bible {
    #[serde(default)]
    pub logline: String,
    #[serde(default)]
    pub premise: String,
    #[serde(default)]
    pub theme: String,
    #[serde(default)]
    pub main_conflict: String,
    #[serde(default)]
    pub outline: String,
    #[serde(default)]
    pub ending: String,
    #[serde(default)]
    pub world_rules: Vec<WorldRule>,
    #[serde(default)]
    pub style: StyleContract,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct WorldRule {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub origin: FactOrigin,
    #[serde(default)]
    pub evidence: Vec<EvidenceRef>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct StyleContract {
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub rules: Vec<StyleRule>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct StyleRule {
    pub id: String,
    pub text: String,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Entities {
    #[serde(default)]
    pub characters: Vec<Character>,
    #[serde(default)]
    pub locations: Vec<Location>,
    #[serde(default)]
    pub organizations: Vec<Organization>,
    #[serde(default)]
    pub props: Vec<Prop>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Character {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub identity: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub arc_start: String,
    #[serde(default)]
    pub arc_end: String,
    #[serde(default)]
    pub facts: Vec<Fact>,
    #[serde(default)]
    pub project_actor_id: Option<String>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Location {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub constraints: Vec<String>,
    #[serde(default)]
    pub facts: Vec<Fact>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Organization {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub facts: Vec<Fact>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Prop {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub facts: Vec<Fact>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Fact {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub origin: FactOrigin,
    #[serde(default)]
    pub evidence: Vec<EvidenceRef>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceRef {
    #[serde(default)]
    pub source_id: String,
    #[serde(default)]
    pub start: u64,
    #[serde(default)]
    pub end: u64,
    #[serde(default)]
    pub excerpt: String,
    #[serde(default)]
    pub evidence_id: Option<String>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct RelationGraph {
    #[serde(default)]
    pub relations: Vec<Relation>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Relation {
    pub id: String,
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub valid_from: String,
    #[serde(default)]
    pub valid_until: Option<String>,
    #[serde(default)]
    pub evidence: Vec<EvidenceRef>,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub origin: FactOrigin,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct PlotGraph {
    #[serde(default)]
    pub events: Vec<Event>,
    #[serde(default)]
    pub threads: Vec<PlotThread>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub id: String,
    #[serde(default)]
    pub scene_id: Option<String>,
    #[serde(default)]
    pub participants: Vec<String>,
    #[serde(default)]
    pub causes: Vec<String>,
    #[serde(default)]
    pub effects: Vec<String>,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub consequence: String,
    #[serde(default)]
    pub importance: u8,
    #[serde(default)]
    pub status: EventStatus,
    #[serde(default)]
    pub merge_target: Option<String>,
    #[serde(default)]
    pub origin: FactOrigin,
    #[serde(default)]
    pub evidence: Vec<EvidenceRef>,
    #[serde(default)]
    pub source_refs: Vec<String>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct PlotThread {
    pub id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub setup_scene: Option<String>,
    #[serde(default)]
    pub due_scene: Option<String>,
    #[serde(default)]
    pub payoff_scene: Option<String>,
    #[serde(default)]
    pub related_events: Vec<String>,
    #[serde(default)]
    pub status: ThreadStatus,
    #[serde(default)]
    pub origin: FactOrigin,
    #[serde(default)]
    pub evidence: Vec<EvidenceRef>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Scene {
    pub id: String,
    #[serde(default)]
    pub episode_id: String,
    #[serde(default)]
    pub order: u32,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub status: SceneStatus,
    #[serde(default)]
    pub plan: ScenePlan,
    #[serde(default)]
    pub draft: Option<ScriptDraft>,
    #[serde(default)]
    pub accepted: Option<ScriptDraft>,
    #[serde(default)]
    pub audit: AuditState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_scene_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_revision: Option<String>,
    #[serde(default)]
    pub block_map: BTreeMap<String, String>,
    /// True when an upstream fact or plan changed after this scene was planned
    /// or accepted. The text is preserved for comparison; stale accepted text
    /// is not used as continuity context until the scene is reviewed again.
    #[serde(default)]
    pub stale: bool,
    /// Previous candidate kept for the version comparison view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_draft: Option<ScriptDraft>,
    /// Continuity changes proposed with the current candidate. They only
    /// become official when the scene is accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuity: Option<SceneContinuity>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScenePlan {
    #[serde(default = "default_revision")]
    pub revision: u64,
    #[serde(default)]
    pub purpose: String,
    #[serde(default)]
    pub source_refs: Vec<String>,
    #[serde(default)]
    pub cast: Vec<String>,
    #[serde(default)]
    pub location_id: Option<String>,
    #[serde(default)]
    pub time: String,
    #[serde(default)]
    pub entry_state: BTreeMap<String, CharacterState>,
    #[serde(default)]
    pub exit_state: BTreeMap<String, CharacterState>,
    #[serde(default)]
    pub beats: Vec<Beat>,
    #[serde(default)]
    pub lookahead: String,
    /// Stable event and plot-thread references selected for this scene.
    #[serde(default)]
    pub event_ids: Vec<String>,
    #[serde(default)]
    pub thread_ids: Vec<String>,
    /// Fingerprint of the upstream facts and plan this version was based on.
    #[serde(default)]
    pub context_version: String,
    #[serde(default, flatten)]
    pub extra: Extras,
}

impl Default for ScenePlan {
    fn default() -> Self {
        Self {
            revision: 1,
            purpose: String::new(),
            source_refs: Vec::new(),
            cast: Vec::new(),
            location_id: None,
            time: String::new(),
            entry_state: BTreeMap::new(),
            exit_state: BTreeMap::new(),
            beats: Vec::new(),
            lookahead: String::new(),
            event_ids: Vec::new(),
            thread_ids: Vec::new(),
            context_version: String::new(),
            extra: Extras::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct CharacterState {
    #[serde(default)]
    pub location: String,
    #[serde(default)]
    pub condition: String,
    #[serde(default)]
    pub injuries: Vec<String>,
    #[serde(default)]
    pub items: Vec<String>,
    #[serde(default)]
    pub knows: Vec<String>,
    #[serde(default)]
    pub does_not_know: Vec<String>,
    #[serde(default)]
    pub suspects: Vec<String>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Beat {
    pub id: String,
    #[serde(default)]
    pub who: Vec<String>,
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub intent: String,
    #[serde(default)]
    pub turn: String,
    #[serde(default)]
    pub change: String,
    #[serde(default)]
    pub source_refs: Vec<String>,
    #[serde(default)]
    pub origin: FactOrigin,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScriptDraft {
    #[serde(default = "default_revision")]
    pub revision: u64,
    #[serde(default)]
    pub basis: Basis,
    #[serde(default)]
    pub blocks: Vec<ScriptBlock>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

impl Default for ScriptDraft {
    fn default() -> Self {
        Self {
            revision: 1,
            basis: Basis::default(),
            blocks: Vec::new(),
            extra: Extras::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Basis {
    #[serde(default)]
    pub plan_revision: Option<u64>,
    #[serde(default)]
    pub ledger_revision: Option<u64>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ScriptBlock {
    pub key: String,
    #[serde(default)]
    pub kind: BlockKind,
    #[serde(default)]
    pub speaker: Option<String>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub beat: Option<String>,
    #[serde(default)]
    pub origin: FactOrigin,
    #[serde(default)]
    pub source_refs: Vec<String>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct AuditState {
    #[serde(default)]
    pub status: AuditStatus,
    #[serde(default)]
    pub issues: Vec<AuditIssue>,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub audited_revision: Option<u64>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct AuditIssue {
    pub id: String,
    #[serde(default)]
    pub severity: Severity,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub block_key: Option<String>,
    #[serde(default)]
    pub beat_id: Option<String>,
    #[serde(default)]
    pub rule: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub suggestion: String,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Ledger {
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub entries: Vec<LedgerEntry>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct LedgerEntry {
    pub id: String,
    pub scene_id: String,
    #[serde(default)]
    pub character_id: String,
    #[serde(default)]
    pub scene_revision: Option<u64>,
    #[serde(default)]
    pub changes: Vec<StateChange>,
    #[serde(default)]
    pub origin: FactOrigin,
    #[serde(default)]
    pub evidence: Vec<EvidenceRef>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct StateChange {
    #[serde(default)]
    pub kind: StateChangeKind,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Sources {
    #[serde(default)]
    pub materials: Vec<SourceMaterial>,
    #[serde(default)]
    pub cards: Vec<SourceCard>,
    #[serde(default)]
    pub evidence: Vec<SourceEvidence>,
    /// SP05 portable long-source directory/cards. It never embeds the full
    /// novel, the SQLite cache, source paths or agent chat history.
    #[serde(default)]
    pub index: crate::source_index::PortableIndex,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SourceMaterial {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub origin: FactOrigin,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub external_reference: Option<String>,
    #[serde(default)]
    pub char_count: Option<u64>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SourceCard {
    pub id: String,
    pub source_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub chapter: u32,
    #[serde(default)]
    pub start: u64,
    #[serde(default)]
    pub end: u64,
    #[serde(default)]
    pub characters: Vec<String>,
    #[serde(default)]
    pub events: Vec<String>,
    #[serde(default)]
    pub threads: Vec<String>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SourceEvidence {
    pub id: String,
    pub source_id: String,
    #[serde(default)]
    pub start: u64,
    #[serde(default)]
    pub end: u64,
    #[serde(default)]
    pub excerpt: String,
    #[serde(default)]
    pub origin: FactOrigin,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct References {
    #[serde(default)]
    pub files: Vec<ExternalReference>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ExternalReference {
    pub id: String,
    #[serde(default)]
    pub title: String,
    pub path: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub sha256: String,
    #[serde(default, flatten)]
    pub extra: Extras,
}

/// Continuity changes extracted by the showrunner's script-supervisor stage.
/// `entries` are proposed ledger rows; the transaction wrapper moves them into
/// `Ledger` only when the user accepts the scene.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SceneContinuity {
    #[serde(default)]
    pub draft_revision: Option<u64>,
    #[serde(default)]
    pub ledger_revision: Option<u64>,
    #[serde(default)]
    pub entries: Vec<LedgerEntry>,
    #[serde(default)]
    pub relations: Vec<RelationChange>,
    #[serde(default)]
    pub occurred_events: Vec<String>,
    #[serde(default)]
    pub planted_threads: Vec<String>,
    #[serde(default)]
    pub paid_off_threads: Vec<String>,
    #[serde(default)]
    pub note: String,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct RelationChange {
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub to: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub origin: FactOrigin,
    #[serde(default)]
    pub close_previous: bool,
    #[serde(default)]
    pub evidence: Vec<EvidenceRef>,
    #[serde(default, flatten)]
    pub extra: Extras,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileFingerprint {
    pub size: u64,
    pub sha256: String,
}
