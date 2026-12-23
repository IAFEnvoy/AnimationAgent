//! Versioned JSON contracts for the Agent screenplay workflow.
//!
//! Stable IDs are never accepted from the model: it refers to existing
//! character/beat/scene IDs only where a later stage needs to bind to an
//! already-created object, and the Rust engine creates every new ID. Unknown
//! fields, unsupported versions and wrong enum names are rejected instead of
//! being silently discarded.

use crate::artifact::{
    BlockKind, EventStatus, FactOrigin, Severity, StateChangeKind, ThreadStatus,
};
use serde::{Deserialize, Serialize};

pub const DTO_VERSION: u32 = 1;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EvidenceDraft {
    #[serde(default)]
    pub source_id: String,
    #[serde(default)]
    pub start: u64,
    #[serde(default)]
    pub end: u64,
    pub excerpt: String,
    /// SP05 indexed evidence: the model names one allowed chunk and Rust finds
    /// the exact Unicode range. `start`/`end` remain zero in raw output and are
    /// filled only by the resolver before validation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chunk_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_after: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceExcerptDraft {
    pub chunk_id: String,
    pub excerpt: String,
    #[serde(default)]
    pub context_before: Option<String>,
    #[serde(default)]
    pub context_after: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MaterialCharacterDraft {
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub identity: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MaterialRelationDraft {
    pub from: String,
    pub to: String,
    pub kind: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub evidence: Vec<SourceExcerptDraft>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MaterialEventDraft {
    pub key: String,
    pub summary: String,
    #[serde(default)]
    pub participants: Vec<String>,
    #[serde(default)]
    pub prerequisites: Vec<String>,
    #[serde(default)]
    pub result: String,
    #[serde(default)]
    pub time: String,
    #[serde(default)]
    pub location: String,
    #[serde(default)]
    pub props_before: Vec<String>,
    #[serde(default)]
    pub props_after: Vec<String>,
    #[serde(default)]
    pub evidence: Vec<SourceExcerptDraft>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MaterialThreadDraft {
    pub key: String,
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub related_event_keys: Vec<String>,
    #[serde(default)]
    pub evidence: Vec<SourceExcerptDraft>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MaterialCardDraft {
    pub version: u32,
    pub chunk_id: String,
    pub summary: String,
    #[serde(default)]
    pub characters: Vec<MaterialCharacterDraft>,
    #[serde(default)]
    pub relations: Vec<MaterialRelationDraft>,
    #[serde(default)]
    pub events: Vec<MaterialEventDraft>,
    #[serde(default)]
    pub threads: Vec<MaterialThreadDraft>,
    #[serde(default)]
    pub unresolved: Vec<String>,
    #[serde(default)]
    pub evidence: Vec<SourceExcerptDraft>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MaterialGroupDraft {
    pub version: u32,
    pub group_id: String,
    /// Must equal the deterministic child IDs supplied in the request. A model
    /// cannot invent hierarchy links or widen the node's coverage.
    pub child_ids: Vec<String>,
    pub summary: String,
    #[serde(default)]
    pub key_points: Vec<String>,
    #[serde(default)]
    pub characters: Vec<String>,
    #[serde(default)]
    pub events: Vec<String>,
    #[serde(default)]
    pub threads: Vec<String>,
    #[serde(default)]
    pub character_changes: Vec<String>,
    #[serde(default)]
    pub locations: Vec<String>,
    #[serde(default)]
    pub causal_links: Vec<String>,
    #[serde(default)]
    pub relations: Vec<String>,
    #[serde(default)]
    pub timeline: Vec<String>,
    #[serde(default)]
    pub unresolved: Vec<String>,
    #[serde(default)]
    pub evidence: Vec<SourceExcerptDraft>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FactDraft {
    pub text: String,
    pub origin: FactOrigin,
    #[serde(default)]
    pub evidence: Vec<EvidenceDraft>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterDraft {
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub identity: String,
    pub description: String,
    pub arc_start: String,
    pub arc_end: String,
    #[serde(default)]
    pub facts: Vec<FactDraft>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EntityDraft {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub facts: Vec<FactDraft>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RelationDraft {
    pub from: String,
    pub to: String,
    pub kind: String,
    pub state: String,
    #[serde(default)]
    pub note: String,
    pub origin: FactOrigin,
    #[serde(default)]
    pub evidence: Vec<EvidenceDraft>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EventDraft {
    pub key: String,
    #[serde(default)]
    pub participants: Vec<String>,
    #[serde(default)]
    pub causes: Vec<String>,
    #[serde(default)]
    pub effects: Vec<String>,
    pub reason: String,
    pub consequence: String,
    pub importance: u8,
    #[serde(default)]
    pub status: EventStatus,
    #[serde(default)]
    pub merge_target: Option<String>,
    pub origin: FactOrigin,
    #[serde(default)]
    pub evidence: Vec<EvidenceDraft>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThreadDraft {
    pub key: String,
    pub kind: String,
    pub title: String,
    pub description: String,
    #[serde(default)]
    pub status: ThreadStatus,
    #[serde(default)]
    pub related_events: Vec<String>,
    pub origin: FactOrigin,
    #[serde(default)]
    pub evidence: Vec<EvidenceDraft>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EpisodeDraft {
    pub title: String,
    pub purpose: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConflictDraft {
    pub title: String,
    pub detail: String,
    #[serde(default)]
    pub constraints: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnalysisConstraintDraft {
    pub text: String,
    pub origin: FactOrigin,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnalysisDraft {
    pub version: u32,
    pub input_kind: crate::artifact::InputKind,
    pub summary: String,
    pub core_conflict: String,
    pub theme: String,
    #[serde(default)]
    pub target_episodes: Option<u32>,
    #[serde(default)]
    pub target_scenes: Option<u32>,
    #[serde(default)]
    pub constraints: Vec<AnalysisConstraintDraft>,
    #[serde(default)]
    pub conflicts: Vec<ConflictDraft>,
    pub notes: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StyleDraft {
    pub summary: String,
    #[serde(default)]
    pub rules: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OutlineDraft {
    pub version: u32,
    pub title: String,
    pub logline: String,
    pub premise: String,
    pub theme: String,
    pub main_conflict: String,
    pub ending: String,
    pub outline: String,
    pub style: StyleDraft,
    #[serde(default)]
    pub world_rules: Vec<FactDraft>,
    #[serde(default)]
    pub characters: Vec<CharacterDraft>,
    #[serde(default)]
    pub locations: Vec<EntityDraft>,
    #[serde(default)]
    pub organizations: Vec<EntityDraft>,
    #[serde(default)]
    pub props: Vec<EntityDraft>,
    #[serde(default)]
    pub relations: Vec<RelationDraft>,
    #[serde(default)]
    pub events: Vec<EventDraft>,
    #[serde(default)]
    pub threads: Vec<ThreadDraft>,
    #[serde(default)]
    pub episodes: Vec<EpisodeDraft>,
    #[serde(default)]
    pub conflicts: Vec<ConflictDraft>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BeatDraft {
    #[serde(default)]
    pub who: Vec<String>,
    pub action: String,
    pub intent: String,
    pub turn: String,
    pub change: String,
    pub origin: FactOrigin,
    #[serde(default)]
    pub evidence: Vec<EvidenceDraft>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanSceneDraft {
    pub key: String,
    pub title: String,
    pub purpose: String,
    #[serde(default)]
    pub cast: Vec<String>,
    #[serde(default)]
    pub location_id: Option<String>,
    pub time: String,
    pub beats: Vec<BeatDraft>,
    #[serde(default)]
    pub lookahead: String,
    #[serde(default)]
    pub event_ids: Vec<String>,
    #[serde(default)]
    pub thread_ids: Vec<String>,
    #[serde(default)]
    pub evidence: Vec<EvidenceDraft>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanEpisodeDraft {
    pub episode_id: String,
    pub title: String,
    pub purpose: String,
    pub scenes: Vec<PlanSceneDraft>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanDraft {
    pub version: u32,
    pub episodes: Vec<PlanEpisodeDraft>,
    #[serde(default)]
    pub conflicts: Vec<ConflictDraft>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BlockDraft {
    #[serde(default)]
    pub key: Option<String>,
    pub kind: BlockKind,
    #[serde(default)]
    pub speaker: Option<String>,
    pub text: String,
    #[serde(default)]
    pub beat: Option<String>,
    pub origin: FactOrigin,
    #[serde(default)]
    pub evidence: Vec<EvidenceDraft>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SceneDraft {
    pub version: u32,
    pub blocks: Vec<BlockDraft>,
    #[serde(default)]
    pub note: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AuditIssueDraft {
    pub severity: Severity,
    pub kind: String,
    pub target: String,
    #[serde(default)]
    pub block_key: Option<String>,
    #[serde(default)]
    pub beat_id: Option<String>,
    pub message: String,
    pub reason: String,
    pub suggestion: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AuditDraft {
    pub version: u32,
    pub summary: String,
    #[serde(default)]
    pub issues: Vec<AuditIssueDraft>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StateChangeDraft {
    pub kind: StateChangeKind,
    pub value: String,
    #[serde(default)]
    pub detail: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CharacterDeltaDraft {
    pub character_id: String,
    pub origin: FactOrigin,
    #[serde(default)]
    pub changes: Vec<StateChangeDraft>,
    #[serde(default)]
    pub evidence: Vec<EvidenceDraft>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RelationChangeDraft {
    pub from: String,
    pub to: String,
    pub kind: String,
    pub state: String,
    #[serde(default)]
    pub note: String,
    pub origin: FactOrigin,
    #[serde(default)]
    pub close_previous: bool,
    #[serde(default)]
    pub evidence: Vec<EvidenceDraft>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LedgerDraft {
    pub version: u32,
    #[serde(default)]
    pub characters: Vec<CharacterDeltaDraft>,
    #[serde(default)]
    pub relations: Vec<RelationChangeDraft>,
    #[serde(default)]
    pub occurred_events: Vec<String>,
    #[serde(default)]
    pub planted_threads: Vec<String>,
    #[serde(default)]
    pub paid_off_threads: Vec<String>,
    #[serde(default)]
    pub note: String,
}

/// Which contract a model answer must satisfy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Contract {
    Analysis,
    Outline,
    Plan,
    Scene,
    Audit,
    Revision,
    Ledger,
    Material,
    MaterialGroup,
}

impl Contract {
    pub fn name(self) -> &'static str {
        match self {
            Self::Analysis => "workflow.analysis",
            Self::Outline => "workflow.outline",
            Self::Plan => "workflow.plan",
            Self::Scene => "workflow.scene",
            Self::Audit => "workflow.audit",
            Self::Revision => "workflow.revision",
            Self::Ledger => "workflow.ledger",
            Self::Material => "source.material",
            Self::MaterialGroup => "source.group",
        }
    }

    pub fn version(self) -> u32 {
        match self {
            Self::Material => 1,
            Self::MaterialGroup => crate::source_index::MATERIAL_GROUP_DTO_VERSION,
            _ => DTO_VERSION,
        }
    }
}
