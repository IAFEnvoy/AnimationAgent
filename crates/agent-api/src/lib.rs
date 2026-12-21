//! Versioned, byte-only client protocol for the shared `aa_agent.dll`.
//!
//! This crate contains no desktop UI and no AnimationAgent project types. It
//! is safe to use from `screenplay-core`, the screenplay desktop application
//! and the main editor while the actual model/HTTP implementation stays in the
//! existing shared module.

pub mod client;
pub mod protocol;

pub use protocol::*;
