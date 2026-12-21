use super::{MAX_SOURCE_CHARS, MAX_SOURCE_TOTAL_CHARS, WorkflowError};
use crate::document::{Aascript, sha256_file};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const DEFAULT_EVIDENCE_BUDGET_CHARS: usize = 12_000;

#[derive(Clone, Debug)]
pub struct WorkflowSources {
    pub items: Vec<WorkflowSource>,
    /// SP05 indexed source runtime. It is populated only after a verified
    /// local index exists; direct short sources leave it empty.
    pub index: Option<Arc<crate::source_index::IndexedContext>>,
    /// Call-local allowed chunks, set only when parsing/applying one call.
    pub scope: Option<Arc<crate::source_index::EvidenceScope>>,
    /// Per-call evidence chunk budget. Zero means the default. Tests may set a
    /// deliberately tiny positive value to assert "pause, never truncate".
    pub evidence_budget_chars: usize,
}

impl Default for WorkflowSources {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            index: None,
            scope: None,
            evidence_budget_chars: 0,
        }
    }
}

impl WorkflowSources {
    pub fn total_chars(&self) -> usize {
        self.items.iter().map(|source| source.chars).sum()
    }

    pub fn descriptors(&self) -> Vec<super::SourceDescriptor> {
        self.items
            .iter()
            .map(|source| super::SourceDescriptor {
                id: source.id.clone(),
                title: source.title.clone(),
                chars: source.chars,
                sha256: source.sha256.clone(),
            })
            .collect()
    }

    pub fn get(&self, id: &str) -> Option<&WorkflowSource> {
        self.items.iter().find(|source| source.id == id)
    }

    pub fn primary(&self) -> Option<&WorkflowSource> {
        self.items.first()
    }

    pub fn with_scope(
        &self,
        scope: Option<Arc<crate::source_index::EvidenceScope>>,
    ) -> Self {
        let mut next = self.clone();
        next.scope = scope;
        next
    }

    pub fn evidence_budget(&self) -> usize {
        if self.evidence_budget_chars == 0 {
            DEFAULT_EVIDENCE_BUDGET_CHARS
        } else {
            self.evidence_budget_chars
        }
    }

    /// Build the bounded runtime handle for an already verified local index.
    /// Source text is not copied into `.aascript`; `items[].text` is empty in
    /// indexed mode and evidence validation uses only the per-call scope.
    pub fn indexed(
        document: &crate::document::Aascript,
        index: Arc<crate::source_index::IndexedContext>,
    ) -> Result<Self, WorkflowError> {
        if let Some(b) = crate::serial::binding(document).map_err(|e| WorkflowError::Source(e.to_string()))? {
            if index.all_chunks().any(|c| c.start < b.start as u64 || c.end > b.end as u64)
                || index.all_chunks().next().is_none_or(|c| c.start != b.start as u64)
                || index.all_chunks().last().is_none_or(|c| c.end != b.end as u64) {
                return Err(WorkflowError::Source("分集索引越界或不完整，请核对来源".into()));
            }
        }
        if index.generation.is_empty()
            || index.generation != document.sources.index.generation
        {
            return Err(WorkflowError::Source(
                "本地索引与当前设计稿的索引版本不一致，请先核对来源并刷新索引".into(),
            ));
        }
        let mut items = Vec::new();
        for material in &document.sources.materials {
            let indexed_source = index
                .index
                .chapters
                .iter()
                .any(|chapter| chapter.source_id == material.id);
            let explicitly_bound = document.header().input.source_refs.contains(&material.id);
            let description_brief = document.header().input.kind == crate::artifact::InputKind::Description
                && material.id == "src_brief";
            if !(indexed_source && (explicitly_bound || description_brief)) {
                continue;
            }
            let chars = material
                .char_count
                .map(|count| count as usize)
                .or_else(|| {
                    index
                        .chapters
                        .iter()
                        .filter(|chapter| chapter.source_id == material.id)
                        .map(|chapter| chapter.end as usize)
                        .max()
                })
                .unwrap_or(0);
            items.push(WorkflowSource {
                id: material.id.clone(),
                title: material.title.clone(),
                text: String::new(),
                chars,
                sha256: None,
            });
        }
        Ok(Self {
            items,
            index: Some(index),
            scope: None,
            evidence_budget_chars: 0,
        })
    }
}

#[derive(Clone, Debug)]
pub struct WorkflowSource {
    pub id: String,
    pub title: String,
    pub text: String,
    pub chars: usize,
    pub sha256: Option<String>,
}

/// Load the explicitly bound sources. Short stories are read directly; there is
/// no chapter index or silent truncation in SP03. The file path never enters a
/// model prompt, only the source ID/title/text.
pub fn load_sources(
    document: &Aascript,
    document_path: Option<&Path>,
) -> Result<WorkflowSources, WorkflowError> {
    if document.header().extra.contains_key(crate::serial::CHILD) {
        return Err(WorkflowError::Source("连载分集禁止直读全书，请先建立本集索引".into()));
    }
    let mut items = Vec::new();
    let mut total = 0usize;
    for source_id in &document.header().input.source_refs {
        let material = document
            .sources
            .materials
            .iter()
            .find(|material| &material.id == source_id)
            .ok_or_else(|| WorkflowError::Source(format!("找不到来源材料：{source_id}")))?;
        let (raw, sha256) = if let Some(content) = &material.content {
            let digest = Sha256::digest(content.as_bytes())
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            (content.clone(), Some(digest))
        } else if let Some(reference_id) = &material.external_reference {
            let reference = document
                .references
                .files
                .iter()
                .find(|reference| &reference.id == reference_id)
                .ok_or_else(|| {
                    WorkflowError::Source(format!("来源材料 {source_id} 缺少外部文件引用"))
                })?;
            let path = resolve_reference_path(&reference.path, document_path);
            let metadata = std::fs::metadata(&path).map_err(|error| {
                WorkflowError::Source(format!(
                    "来源文件无法读取（{}）：{error}；请重新绑定来源",
                    path.display()
                ))
            })?;
            if metadata.len() != reference.size {
                return Err(WorkflowError::Source(format!(
                    "来源文件大小已变化：{}；旧引用已失效，请重新绑定",
                    path.display()
                )));
            }
            let current = sha256_file(&path).map_err(|error| {
                WorkflowError::Source(format!("无法校验来源指纹（{}）：{error}", path.display()))
            })?;
            if !current.eq_ignore_ascii_case(&reference.sha256) {
                return Err(WorkflowError::Source(format!(
                    "来源文件指纹已变化：{}；旧引用已失效，请重新绑定",
                    path.display()
                )));
            }
            let raw = std::fs::read_to_string(&path).map_err(|error| {
                WorkflowError::Source(format!("来源文件不是可读取的 UTF-8 文本：{error}"))
            })?;
            (raw, Some(current))
        } else {
            return Err(WorkflowError::Source(format!(
                "来源材料 {source_id} 没有可读取的内容"
            )));
        };
        let text = normalize_source(&raw);
        let chars = text.chars().count();
        if chars > MAX_SOURCE_CHARS {
            return Err(WorkflowError::TooLong(format!(
                "本次输入约 {chars} 字，超过 SP03 短篇/片段上限 {MAX_SOURCE_CHARS} 字；请选取原文片段或减少输入，不会静默截断"
            )));
        }
        total = total.saturating_add(chars);
        if total > MAX_SOURCE_TOTAL_CHARS {
            return Err(WorkflowError::TooLong(format!(
                "绑定来源合计约 {total} 字，超过上限 {MAX_SOURCE_TOTAL_CHARS} 字；请缩小范围"
            )));
        }
        items.push(WorkflowSource {
            id: source_id.clone(),
            title: material.title.clone(),
            text,
            chars,
            sha256,
        });
    }
    Ok(WorkflowSources {
        items,
        ..Default::default()
    })
}

fn resolve_reference_path(reference: &str, document_path: Option<&Path>) -> PathBuf {
    let path = Path::new(reference);
    if path.is_absolute() {
        return path.to_path_buf();
    }
    let base = document_path
        .and_then(Path::parent)
        .unwrap_or_else(|| Path::new("."));
    base.join(path)
}

pub fn normalize_source(text: &str) -> String {
    // Offsets are defined over LF-normalized UTF-8 text; this avoids CRLF
    // shifting evidence positions by one character per line.
    text.replace("\r\n", "\n").replace('\r', "\n")
}
