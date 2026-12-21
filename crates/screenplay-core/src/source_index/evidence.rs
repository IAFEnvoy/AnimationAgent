//! Rust-owned quote resolution. Models only name an allowed chunk and return a
//! verbatim excerpt; they never supply trusted character offsets.

use super::normalize::sha256_hex;
use super::retrieval::ScopedChunk;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Debug, Default)]
pub struct EvidenceScope {
    pub generation: String,
    pub chunks: Vec<ScopedChunk>,
}

impl EvidenceScope {
    pub fn chunk(&self, id: &str) -> Option<&ScopedChunk> {
        self.chunks.iter().find(|chunk| chunk.id == id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedExcerpt {
    pub source_id: String,
    pub chunk_id: String,
    pub start: u64,
    pub end: u64,
    pub excerpt: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EvidenceError {
    UnknownChunk(String),
    WrongSource,
    EmptyExcerpt,
    NotFound(String),
    Ambiguous { excerpt: String, matches: usize },
    ContextMismatch,
    InvalidRange,
}

impl std::fmt::Display for EvidenceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownChunk(id) => write!(f, "片段 {id} 不在本次允许发送的上下文内"),
            Self::WrongSource => write!(f, "片段的来源与本次请求不一致"),
            Self::EmptyExcerpt => write!(f, "证据摘录为空"),
            Self::NotFound(text) => write!(f, "在指定片段内找不到逐字摘录：{}", text.chars().take(40).collect::<String>()),
            Self::Ambiguous { excerpt, matches } => write!(
                f,
                "摘录“{}”在片段内出现 {matches} 次，无法唯一消歧；请扩大逐字上下文或提供相邻文本",
                excerpt.chars().take(32).collect::<String>()
            ),
            Self::ContextMismatch => write!(f, "相邻文本无法唯一消歧摘录位置"),
            Self::InvalidRange => write!(f, "解析出的来源范围无效"),
        }
    }
}

impl std::error::Error for EvidenceError {}

/// Resolve an excerpt in exactly one permitted chunk. Multiple occurrences are
/// rejected unless the optional immediate before/after context distinguishes
/// exactly one of them. There is deliberately no "take first match" fallback.
pub fn resolve_excerpt(
    scope: &EvidenceScope,
    chunk_id: &str,
    source_id: Option<&str>,
    excerpt: &str,
    context_before: Option<&str>,
    context_after: Option<&str>,
) -> Result<ResolvedExcerpt, EvidenceError> {
    let chunk = scope
        .chunk(chunk_id)
        .ok_or_else(|| EvidenceError::UnknownChunk(chunk_id.to_owned()))?;
    if let Some(source_id) = source_id
        && !source_id.is_empty()
        && source_id != chunk.source_id
    {
        return Err(EvidenceError::WrongSource);
    }
    if excerpt.is_empty() {
        return Err(EvidenceError::EmptyExcerpt);
    }
    let chars = chunk.text.chars().collect::<Vec<_>>();
    let needle = excerpt.chars().collect::<Vec<_>>();
    if needle.is_empty() || needle.len() > chars.len() {
        return Err(EvidenceError::NotFound(excerpt.to_owned()));
    }
    let mut matches = Vec::new();
    for index in 0..=chars.len() - needle.len() {
        if chars[index..index + needle.len()] == needle[..] {
            matches.push(index);
        }
    }
    if matches.is_empty() {
        return Err(EvidenceError::NotFound(excerpt.to_owned()));
    }
    let selected = if matches.len() == 1 {
        matches[0]
    } else if context_before.is_some() || context_after.is_some() {
        let before = context_before.unwrap_or("").chars().collect::<Vec<_>>();
        let after = context_after.unwrap_or("").chars().collect::<Vec<_>>();
        let filtered = matches
            .iter()
            .copied()
            .filter(|index| {
                let before_ok = before.is_empty()
                    || (*index >= before.len()
                        && chars[*index - before.len()..*index] == before[..]);
                let after_ok = after.is_empty()
                    || (*index + needle.len() + after.len() <= chars.len()
                        && chars[*index + needle.len()..*index + needle.len() + after.len()]
                            == after[..]);
                before_ok && after_ok
            })
            .collect::<Vec<_>>();
        if filtered.len() != 1 {
            return Err(if filtered.is_empty() {
                EvidenceError::ContextMismatch
            } else {
                EvidenceError::Ambiguous {
                    excerpt: excerpt.to_owned(),
                    matches: filtered.len(),
                }
            });
        }
        filtered[0]
    } else {
        return Err(EvidenceError::Ambiguous {
            excerpt: excerpt.to_owned(),
            matches: matches.len(),
        });
    };
    let start = chunk.start + selected as u64;
    let end = start + needle.len() as u64;
    if start >= end || end > chunk.end {
        return Err(EvidenceError::InvalidRange);
    }
    Ok(ResolvedExcerpt {
        source_id: chunk.source_id.clone(),
        chunk_id: chunk.id.clone(),
        start,
        end,
        excerpt: excerpt.to_owned(),
    })
}

/// Re-verifies a normalized quote using only the allowed chunks sent with the
/// current call. Used again during apply so a tampered DTO cannot pass.
pub fn verify_normalized(
    scope: &EvidenceScope,
    source_id: &str,
    start: u64,
    end: u64,
    excerpt: &str,
) -> Result<(), EvidenceError> {
    let chunk = scope
        .chunks
        .iter()
        .find(|chunk| chunk.source_id == source_id && chunk.start <= start && end <= chunk.end)
        .ok_or_else(|| EvidenceError::WrongSource)?;
    let local_start = (start - chunk.start) as usize;
    let local_end = (end - chunk.start) as usize;
    let slice = chunk
        .text
        .chars()
        .skip(local_start)
        .take(local_end.saturating_sub(local_start))
        .collect::<String>();
    if slice != excerpt || excerpt.is_empty() {
        return Err(EvidenceError::NotFound(excerpt.to_owned()));
    }
    Ok(())
}

pub fn verify_span_in_chunks(chunks: &[ScopedChunk], source_id: &str, start: u64, end: u64, excerpt: &str) -> bool {
    chunks
        .iter()
        .any(|chunk| chunk.source_id == source_id && chunk.start <= start && end <= chunk.end
            && {
                let local_start = (start - chunk.start) as usize;
                let len = (end - start) as usize;
                chunk.text.chars().skip(local_start).take(len).collect::<String>() == excerpt
                    && sha256_hex(excerpt.as_bytes()).len() == 64
            })
}

#[derive(Clone, Debug)]
pub struct ScopedText {
    pub text: Arc<str>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope() -> EvidenceScope {
        let text = "林夏取出玉佩。她说：“这不是我的。”玉佩又回到了匣中。";
        EvidenceScope {
            generation: "g1".into(),
            chunks: vec![ScopedChunk {
                id: "chapter_001_chunk_001".into(),
                stable_key: "ck1".into(),
                source_id: "src_0001".into(),
                chapter_key: "ch1".into(),
                chapter_title: "第一章".into(),
                start: 100,
                end: 100 + text.chars().count() as u64,
                content_hash: "h".into(),
                text: Arc::from(text),
            }],
        }
    }

    #[test]
    fn resolves_exact_unicode_span_and_uses_context_for_duplicate() {
        let scope = scope();
        let first = resolve_excerpt(&scope, "chapter_001_chunk_001", None, "玉佩", None, None);
        assert!(matches!(first, Err(EvidenceError::Ambiguous { matches: 2, .. })));
        let one = resolve_excerpt(
            &scope,
            "chapter_001_chunk_001",
            None,
            "玉佩",
            Some("取出"),
            None,
        )
        .unwrap();
        assert_eq!(one.excerpt, "玉佩");
        let chars = scope.chunks[0].text.chars().collect::<Vec<_>>();
        let start = (one.start - 100) as usize;
        assert_eq!(chars[start..start + 2].iter().collect::<String>(), "玉佩");
        let both = resolve_excerpt(&scope, "chapter_001_chunk_001", None, "玉佩", Some("取出"), Some("又"));
        assert!(matches!(both, Err(EvidenceError::ContextMismatch)));
        assert!(matches!(
            resolve_excerpt(&scope, "other_chunk", None, "玉佩", None, None),
            Err(EvidenceError::UnknownChunk(_))
        ));
        assert!(matches!(
            resolve_excerpt(&scope, "chapter_001_chunk_001", None, "玉 佩", None, None),
            Err(EvidenceError::NotFound(_))
        ));
    }
}
