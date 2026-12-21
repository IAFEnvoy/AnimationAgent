//! SP05 local long-form source indexing primitives.
//!
//! This module has no desktop or network dependency. Offsets are zero-based
//! Unicode scalar half-open ranges in LF-normalized text; file byte offsets and
//! prompt-local chunk offsets are separate types/fields.

pub mod chapter;
pub mod dependency;
pub mod evidence;
pub mod normalize;
pub mod retrieval;
pub mod summary;
pub mod summary_tree;

pub use chapter::{BuiltChunk, BuiltChapter, BuiltIndex, ChapterLevel, DEFAULT_CHUNK_CHARS};
pub use evidence::{EvidenceScope, ResolvedExcerpt};
pub use normalize::{NormalizedSource, normalize_bytes, sha256_hex};
pub use retrieval::{
    IndexedContext, RetrievalStage, RuntimeChapter, ScopedChunk, Selection, select_context,
};
pub use summary::*;
pub use summary_tree::*;
