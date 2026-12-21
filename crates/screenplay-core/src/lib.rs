//! Screenplay data model, `.aascript` package, validation and single-writer
//! session management. This crate has no desktop, renderer, audio, model or
//! animation-project dependency and can be reused by the editor import adapter.
pub mod agent;
pub mod artifact;
pub mod document;
pub mod handoff;
pub mod lock;
pub mod package;
pub mod session;
pub mod source_index;
pub mod validation;
pub mod workflow;

pub use agent::{
    BuiltRequest, ContextError, ContextSnapshot, ContextSummary, HistoryTurn, build_request,
    context_snapshot,
};
pub use artifact::*;
pub use document::{Aascript, EXTENSION, FORMAT, VERSION, fingerprint_file, sha256_file};
pub use lock::ScriptLock;
pub use package::ReadLimits;
pub use session::ScriptSession;
pub use workflow::{WorkflowPhase, WorkflowState, WorkflowUsage};
pub mod serial;
