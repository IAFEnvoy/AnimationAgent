//! SP03 deterministic screenplay creation workflow.
//!
//! The model only produces versioned JSON for one role at a time. Phase
//! changes, candidate/formal separation, ledger transactions, checkpoints,
//! invalidation and recovery live in this crate and contain no GUI dependency.
//! Network calls are supplied by the platform client; tests inject a
//! deterministic generator.

pub mod dto;
pub mod engine;
pub mod indexed;
pub mod material;
pub mod prompt;
pub mod source;
pub mod state;

pub use dto::*;
pub use engine::*;
pub use source::{WorkflowSource, WorkflowSources, load_sources};
pub use state::*;

use std::fmt;

pub use aa_agent_api::ServerUsage;

pub const MAX_SOURCE_CHARS: usize = 40_000;
pub const MAX_SOURCE_TOTAL_CHARS: usize = 40_000;
pub const MAX_AUTO_REVISIONS: u32 = 2;
pub const MAX_FORMAT_ATTEMPTS: u32 = 2;
pub const WORKFLOW_MAX_BLOCKS: usize = 300;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkflowError {
    NoDocument,
    NoInput(String),
    NoSource(String),
    Source(String),
    TooLong(String),
    Invalid(String),
    InvalidPhase(String),
    InvalidTransition(String),
    Stale(String),
    Output(String),
    Blocked(String),
    NeedsWarningConfirmation,
    NotSaved,
    Save(String),
}

impl fmt::Display for WorkflowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoDocument => write!(f, "当前没有打开的剧本"),
            Self::NoInput(message) => write!(f, "{message}"),
            Self::NoSource(message) => write!(f, "{message}"),
            Self::Source(message) => write!(f, "{message}"),
            Self::TooLong(message) => write!(f, "{message}"),
            Self::Invalid(message) => write!(f, "{message}"),
            Self::InvalidPhase(message) => write!(f, "{message}"),
            Self::InvalidTransition(message) => write!(f, "{message}"),
            Self::Stale(message) => write!(f, "{message}"),
            Self::Output(message) => write!(f, "模型输出无法采用：{message}"),
            Self::Blocked(message) => write!(f, "{message}"),
            Self::NeedsWarningConfirmation => write!(
                f,
                "当前场次仍有审校警告；请确认后再采纳"
            ),
            Self::NotSaved => write!(
                f,
                "首次开始多阶段创作前请先保存剧本，确保检查点有明确位置"
            ),
            Self::Save(message) => write!(f, "保存创作检查点失败：{message}"),
        }
    }
}

impl std::error::Error for WorkflowError {}

#[derive(Clone, Debug)]
pub struct RepairHint {
    pub error: String,
    pub previous: String,
}

impl RepairHint {
    pub fn bounded(error: impl Into<String>, previous: impl Into<String>) -> Self {
        let previous = previous.into();
        let mut chars = previous.chars();
        let bounded = chars.by_ref().take(6_000).collect::<String>();
        let suffix = if chars.next().is_some() { "…" } else { "" };
        Self {
            error: error.into().chars().take(2_000).collect(),
            previous: format!("{bounded}{suffix}"),
        }
    }
}
