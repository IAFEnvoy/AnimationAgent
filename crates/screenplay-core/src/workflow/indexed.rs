//! Conversion of untrusted chunk/excerpt references into global source
//! coordinates before the existing SP03 validators run.

use super::dto::*;
use super::{ValidatedOutput, WorkflowError};
use crate::source_index::evidence::resolve_excerpt;
use crate::source_index::EvidenceScope;

pub fn normalize_output_evidence(
    output: &mut ValidatedOutput,
    scope: Option<&EvidenceScope>,
) -> Result<(), WorkflowError> {
    let Some(scope) = scope else {
        // Direct SP03 path: preserve the old {sourceId,start,end,excerpt}
        // contract and do not inspect any new optional fields.
        return Ok(());
    };
    match output {
        ValidatedOutput::Analysis(_) | ValidatedOutput::Audit(_) => {}
        ValidatedOutput::Outline(draft) => {
            for rule in &mut draft.world_rules {
                normalize_list(&mut rule.evidence, scope, "世界规则")?;
            }
            for character in &mut draft.characters {
                for fact in &mut character.facts {
                    normalize_list(&mut fact.evidence, scope, "人物事实")?;
                }
            }
            for entity in draft
                .locations
                .iter_mut()
                .chain(draft.organizations.iter_mut())
                .chain(draft.props.iter_mut())
            {
                for fact in &mut entity.facts {
                    normalize_list(&mut fact.evidence, scope, "实体事实")?;
                }
            }
            for relation in &mut draft.relations {
                normalize_list(&mut relation.evidence, scope, "关系")?;
            }
            for event in &mut draft.events {
                normalize_list(&mut event.evidence, scope, "事件")?;
            }
            for thread in &mut draft.threads {
                normalize_list(&mut thread.evidence, scope, "线程")?;
            }
        }
        ValidatedOutput::Plan(draft) => {
            for episode in &mut draft.episodes {
                for scene in &mut episode.scenes {
                    normalize_list(&mut scene.evidence, scope, "场次计划")?;
                    for beat in &mut scene.beats {
                        normalize_list(&mut beat.evidence, scope, "节拍")?;
                    }
                }
            }
        }
        ValidatedOutput::Scene(draft) | ValidatedOutput::Revision(draft) => {
            for block in &mut draft.blocks {
                normalize_list(&mut block.evidence, scope, "剧本块")?;
            }
        }
        ValidatedOutput::Ledger(draft) => {
            for character in &mut draft.characters {
                normalize_list(&mut character.evidence, scope, "连续性变化")?;
            }
            for relation in &mut draft.relations {
                normalize_list(&mut relation.evidence, scope, "关系变化")?;
            }
        }
    }
    Ok(())
}

fn normalize_list(
    spans: &mut [EvidenceDraft],
    scope: &EvidenceScope,
    owner: &str,
) -> Result<(), WorkflowError> {
    for span in spans {
        let Some(chunk_id) = span.chunk_id.clone() else {
            return Err(WorkflowError::Output(format!(
                "{owner} 在长篇索引模式必须返回 chunkId 与逐字 excerpt，不能直接给 start/end 或依赖摘要"
            )));
        };
        let source = (!span.source_id.trim().is_empty()).then_some(span.source_id.as_str());
        let resolved = resolve_excerpt(
            scope,
            &chunk_id,
            source,
            &span.excerpt,
            span.context_before.as_deref(),
            span.context_after.as_deref(),
        )
        .map_err(|error| WorkflowError::Output(format!("{owner} 证据无法定位：{error}")))?;
        span.source_id = resolved.source_id;
        span.start = resolved.start;
        span.end = resolved.end;
    }
    Ok(())
}
