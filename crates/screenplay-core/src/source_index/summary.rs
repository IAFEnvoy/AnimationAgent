//! Portable SP05 metadata and the bounded material-card contract. The full
//! source and rebuildable cache stay outside `.aascript`; only this compact
//! directory/cards/quotes are persisted.

use super::chapter::ChapterLevel;
use super::chapter::DEFAULT_CHUNK_CHARS;
use serde::{Deserialize, Serialize};
use serde_json::Value as V;
use std::collections::BTreeMap;

pub const INDEX_VERSION: u32 = 1;
pub const MATERIAL_PROMPT_VERSION: u32 = 1;
pub const MATERIAL_DTO_VERSION: u32 = 1;
pub const MATERIAL_CONTRACT: &str = "source.material";
/// A group node is a real recursive summary node, not only a one-level chapter
/// group. Version 1 includes deterministic child identity, richer continuity
/// fields and explicit generation status. Older SP05 nodes (protocol 0, no
/// childIds) remain readable and are treated as legacy chapter-group leaves.
pub const SUMMARY_PROMPT_VERSION: u32 = 1;
pub const SUMMARY_PROTOCOL_VERSION: u32 = 1;
pub const MATERIAL_GROUP_DTO_VERSION: u32 = 1;
pub const SUMMARY_MAX_CHILDREN: usize = 8;
pub const SUMMARY_MAX_LEVEL: u32 = 8;
pub const SUMMARY_MAX_NODES: usize = 4096;
pub const SUMMARY_MAX_REQUESTS: usize = 2048;
/// Character budget for the selected frontier of summaries in a workflow call.
/// It is a character budget, never a token estimate or server usage.
pub const SUMMARY_CONTEXT_BUDGET_CHARS: usize = 32_000;
/// Stop growing the tree once all current-top invalid summaries plus metadata
/// fit within this target. Short indexed material therefore keeps one L1 call
/// instead of creating unnecessary upper levels.
pub const SUMMARY_TREE_TARGET_CHARS: usize = 30_000;

fn index_version() -> u32 {
    INDEX_VERSION
}
fn chunk_chars() -> usize {
    DEFAULT_CHUNK_CHARS
}
fn material_prompt_version() -> u32 {
    MATERIAL_PROMPT_VERSION
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum IndexStatus {
    #[default]
    Empty,
    Building,
    LocalReady,
    Materializing,
    Ready,
    Partial,
    SourceChanged,
    NeedsReview,
    MissingCache,
}

impl IndexStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Empty => "尚未建立索引",
            Self::Building => "正在建立本地索引",
            Self::LocalReady => "本地索引就绪 · 尚未整理资料",
            Self::Materializing => "正在整理资料",
            Self::Ready => "资料索引就绪",
            Self::Partial => "部分整理完成",
            Self::SourceChanged => "来源变化 · 待核对",
            Self::NeedsReview => "存在待人工核验的章节",
            Self::MissingCache => "本地缓存缺失 · 可从来源重建",
        }
    }
    pub fn is_usable(self) -> bool {
        matches!(self, Self::LocalReady | Self::Materializing | Self::Ready | Self::Partial)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AdaptationRange {
    pub start_chapter: String,
    pub end_chapter: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ChapterChange {
    #[default]
    Unchanged,
    Added,
    Modified,
    RenamedOrMoved,
    ContentChanged,
    Ambiguous,
}

impl ChapterChange {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unchanged => "未变",
            Self::Added => "新增",
            Self::Modified => "修改",
            Self::RenamedOrMoved => "改名或移动",
            Self::ContentChanged => "正文变化",
            Self::Ambiguous => "待核验",
        }
    }
    pub fn is_unchanged(self) -> bool {
        self == Self::Unchanged
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct PortableChapter {
    pub key: String,
    pub source_id: String,
    pub ordinal: usize,
    pub title: String,
    pub level: ChapterLevel,
    pub volume: String,
    pub start: u64,
    pub end: u64,
    pub raw_start: u64,
    pub raw_end: u64,
    pub content_hash: String,
    pub title_hash: String,
    pub change: ChapterChange,
    pub chunk_count: usize,
    pub needs_review: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct StoredQuote {
    pub evidence_id: String,
    pub source_id: String,
    pub chunk_id: String,
    pub start: u64,
    pub end: u64,
    pub excerpt: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct CardCharacter {
    pub name: String,
    pub aliases: Vec<String>,
    pub identity: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct CardRelation {
    pub from: String,
    pub to: String,
    pub kind: String,
    pub state: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct CardEvent {
    pub key: String,
    pub summary: String,
    pub participants: Vec<String>,
    pub prerequisites: Vec<String>,
    pub result: String,
    pub time: String,
    pub location: String,
    pub props_before: Vec<String>,
    pub props_after: Vec<String>,
    pub evidence: Vec<StoredQuote>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct CardThread {
    pub key: String,
    pub kind: String,
    pub title: String,
    pub state: String,
    pub related_event_keys: Vec<String>,
    pub evidence: Vec<StoredQuote>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct PortableMaterialCard {
    pub id: String,
    pub source_id: String,
    pub chapter_key: String,
    pub chunk_key: String,
    pub chunk_id: String,
    pub content_hash: String,
    pub cache_key: String,
    pub model: String,
    pub prompt_version: u32,
    pub summary: String,
    pub characters: Vec<CardCharacter>,
    pub relations: Vec<CardRelation>,
    pub events: Vec<CardEvent>,
    pub threads: Vec<CardThread>,
    pub unresolved: Vec<String>,
    pub evidence: Vec<StoredQuote>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct PortableGroupSummary {
    pub id: String,
    pub source_id: String,
    /// Direct children in order. Level 1 children are material card IDs; higher
    /// levels reference earlier summary node IDs. Rust generates and validates
    /// these identities; the model only returns the summary content.
    #[serde(default)]
    pub child_ids: Vec<String>,
    pub member_chapters: Vec<String>,
    pub level: u32,
    pub summary: String,
    pub key_points: Vec<String>,
    pub characters: Vec<String>,
    pub events: Vec<String>,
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
    pub evidence: Vec<StoredQuote>,
    pub cache_key: String,
    /// Fingerprint of ordered child identities and their content fingerprints.
    pub content_hash: String,
    #[serde(default)]
    pub source_ids: Vec<String>,
    #[serde(default)]
    pub source_fingerprint: String,
    pub model: String,
    pub prompt_version: u32,
    #[serde(default)]
    pub protocol_version: u32,
    #[serde(default)]
    pub status: TaskStatus,
    #[serde(default)]
    pub error: String,
}

impl PortableGroupSummary {
    /// Legacy SP05 summaries had no status/protocol fields. A non-empty legacy
    /// group was successful; new nodes must explicitly say `Done`.
    pub fn is_done(&self) -> bool {
        self.status == TaskStatus::Done
            || (self.protocol_version == 0 && !self.summary.trim().is_empty())
    }

    pub fn is_legacy(&self) -> bool {
        self.protocol_version == 0
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    #[default]
    Pending,
    Running,
    Done,
    Failed,
    Skipped,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct MaterialTask {
    pub chunk_key: String,
    pub chapter_key: String,
    pub status: TaskStatus,
    pub cache_key: String,
    pub attempts: u32,
    pub error: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct MaterialUsage {
    pub input: u64,
    pub output: u64,
    pub total: u64,
    pub cached: u64,
    pub cached_reports: u32,
    pub reported: u32,
    pub unknown: u32,
}

impl MaterialUsage {
    pub fn record(&mut self, usage: Option<aa_agent_api::ServerUsage>) {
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
            return "暂无实际资料整理调用".into();
        }
        if self.reported == 0 {
            return format!("用量未知（{} 次请求均未上报）", self.unknown);
        }
        let mut out = format!("{} tokens", self.total);
        if self.unknown > 0 {
            out.push_str(&format!("（部分，{} 次未上报）", self.unknown));
        }
        if self.cached_reports > 0 {
            out.push_str(&format!(" · 缓存命中 {}", self.cached));
        }
        out
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct IndexChangeReport {
    pub previous_generation: String,
    pub new_generation: String,
    pub added_chapters: usize,
    pub modified_chapters: usize,
    pub removed_chapters: usize,
    pub unchanged_chapters: usize,
    pub ambiguous_chapters: usize,
    pub remapped_evidence: usize,
    pub stale_scenes: Vec<String>,
    pub message: String,
    pub changed_chapter_keys: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct PortableIndex {
    #[serde(default = "index_version")]
    pub version: u32,
    pub status: IndexStatus,
    pub generation: String,
    pub spec_version: u32,
    pub prompt_version: u32,
    pub model: String,
    pub chunk_chars: usize,
    pub chapters: Vec<PortableChapter>,
    pub cards: Vec<PortableMaterialCard>,
    pub groups: Vec<PortableGroupSummary>,
    pub range: Option<AdaptationRange>,
    pub tasks: Vec<MaterialTask>,
    pub usage: MaterialUsage,
    pub last_change: Option<IndexChangeReport>,
    pub last_error: Option<String>,
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, V>,
}

impl PortableIndex {
    pub fn new(spec_version: u32, chunk_chars_value: usize) -> Self {
        Self {
            version: INDEX_VERSION,
            prompt_version: material_prompt_version(),
            spec_version,
            chunk_chars: if chunk_chars_value == 0 {
                chunk_chars()
            } else {
                chunk_chars_value
            },
            ..Default::default()
        }
    }

    pub fn range_chapters<'a>(&'a self) -> Vec<&'a PortableChapter> {
        let Some(range) = &self.range else {
            return self.chapters.iter().collect();
        };
        // A missing endpoint is not consent to send the whole book.
        let position = |key: &str| self.chapters.iter().position(|c| c.key == key);
        match (position(&range.start_chapter), position(&range.end_chapter)) {
            (Some(a), Some(b)) if a <= b => self.chapters[a..=b].iter().collect(),
            _ => Vec::new(),
        }
    }
}
