//! Deterministic identity, validation and frontier selection for the recursive
//! SP05 summary tree. Model text can never choose a node ID, parent, coverage
//! or fingerprint: those are derived here from already accepted children.

use super::normalize::short_hash;
use super::summary::{
    PortableGroupSummary, PortableIndex, PortableMaterialCard, TaskStatus,
    SUMMARY_PROMPT_VERSION, SUMMARY_PROTOCOL_VERSION,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub const SUMMARY_NODE_ID_DOMAIN: &str = "AnimationAgentSummaryNodeIdV2";
pub const SUMMARY_CHILD_HASH_DOMAIN: &str = "AnimationAgentSummaryChildrenV2";
pub const SUMMARY_CACHE_DOMAIN: &str = "AnimationAgentSummaryCacheV2";
pub const SUMMARY_SOURCE_DOMAIN: &str = "AnimationAgentSummarySourcesV2";

/// A summary node's identity is a deterministic function of its level and its
/// ordered direct children. A changed child keeps the membership identity but
/// changes the fingerprint/cache key; a boundary change gets a different ID.
pub fn summary_node_id(level: u32, child_ids: &[String]) -> String {
    let joined = child_ids.join("\u{1f}");
    format!(
        "sum_{}",
        short_hash(
            SUMMARY_NODE_ID_DOMAIN,
            &[&level.to_string(), &joined],
            16
        )
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SummaryChildFingerprint {
    pub id: String,
    pub fingerprint: String,
}

impl SummaryChildFingerprint {
    pub fn card(card: &PortableMaterialCard) -> Self {
        Self {
            id: card.id.clone(),
            // The material cache key includes chunk identity/content, model,
            // prompt and DTO/spec versions. Using it here makes model or
            // prompt changes invalidate every dependent ancestor.
            fingerprint: card.cache_key.clone(),
        }
    }

    pub fn node(node: &PortableGroupSummary) -> Self {
        Self {
            id: node.id.clone(),
            fingerprint: node.content_hash.clone(),
        }
    }
}

pub fn summary_content_hash(level: u32, children: &[SummaryChildFingerprint]) -> String {
    let mut joined = format!("{level}\u{1e}");
    for child in children {
        joined.push_str(&child.id);
        joined.push(':');
        joined.push_str(&child.fingerprint);
        joined.push('\u{1f}');
    }
    short_hash(SUMMARY_CHILD_HASH_DOMAIN, &[&joined], 40)
}

pub fn summary_source_fingerprint(child_sources: &[String]) -> String {
    let mut unique = child_sources
        .iter()
        .filter(|value| !value.is_empty())
        .cloned()
        .collect::<Vec<_>>();
    unique.sort();
    unique.dedup();
    short_hash(SUMMARY_SOURCE_DOMAIN, &[&unique.join("\u{1f}")], 40)
}

#[allow(clippy::too_many_arguments)]
pub fn summary_cache_key(
    id: &str,
    level: u32,
    content_hash: &str,
    member_chapters: &[String],
    source_fingerprint: &str,
    model: &str,
    prompt_version: u32,
    protocol_version: u32,
) -> String {
    short_hash(
        SUMMARY_CACHE_DOMAIN,
        &[
            id,
            &level.to_string(),
            content_hash,
            &member_chapters.join("\u{1f}"),
            source_fingerprint,
            model,
            &prompt_version.to_string(),
            &protocol_version.to_string(),
        ],
        40,
    )
}

fn child_fingerprints(
    index: &PortableIndex,
    level: u32,
    child_ids: &[String],
) -> Result<Vec<SummaryChildFingerprint>, String> {
    if level == 1 {
        child_ids
            .iter()
            .map(|id| {
                index
                    .cards
                    .iter()
                    .find(|card| &card.id == id)
                    .map(SummaryChildFingerprint::card)
                    .ok_or_else(|| format!("摘要节点引用了不存在的资料卡 {id}"))
            })
            .collect()
    } else {
        child_ids
            .iter()
            .map(|id| {
                index
                    .groups
                    .iter()
                    .find(|node| &node.id == id)
                    .map(SummaryChildFingerprint::node)
                    .ok_or_else(|| format!("摘要节点引用了不存在的下层摘要 {id}"))
            })
            .collect()
    }
}

fn validate_node_inner(
    index: &PortableIndex,
    node: &PortableGroupSummary,
    visiting: &mut BTreeSet<String>,
    memo: &mut HashMap<String, bool>,
) -> Result<(), String> {
    if let Some(valid) = memo.get(&node.id) {
        return if *valid {
            Ok(())
        } else {
            Err(format!("下层摘要 {} 无效", node.id))
        };
    }
    if !visiting.insert(node.id.clone()) {
        return Err(format!("摘要树在 {} 处出现循环引用", node.id));
    }
    let result = (|| {
        if !node.is_done() {
            return Err(format!("摘要节点 {} 尚未成功", node.id));
        }
        if node.summary.trim().is_empty() {
            return Err(format!("摘要节点 {} 缺少正文", node.id));
        }
        if node.level == 0 || node.level > super::summary::SUMMARY_MAX_LEVEL {
            return Err(format!("摘要节点 {} 层级 {} 越界", node.id, node.level));
        }
        if node.member_chapters.is_empty() {
            return Err(format!("摘要节点 {} 没有章节覆盖", node.id));
        }
        if node.member_chapters.iter().collect::<BTreeSet<_>>().len()
            != node.member_chapters.len()
        {
            return Err(format!("摘要节点 {} 的章节覆盖有重复", node.id));
        }
        if node.is_legacy() {
            return Ok(());
        }
        if node.protocol_version != SUMMARY_PROTOCOL_VERSION {
            return Err(format!(
                "摘要节点 {} 协议版本 {} 不受支持",
                node.id, node.protocol_version
            ));
        }
        if node.child_ids.is_empty() {
            return Err(format!("摘要节点 {} 缺少直接子节点", node.id));
        }
        if node.child_ids.iter().collect::<BTreeSet<_>>().len() != node.child_ids.len() {
            return Err(format!("摘要节点 {} 的直接子节点有重复", node.id));
        }
        if node.id != summary_node_id(node.level, &node.child_ids) {
            return Err(format!("摘要节点 {} 的 ID 与子节点不一致", node.id));
        }
        let children = child_fingerprints(index, node.level, &node.child_ids)?;
        let content_hash = summary_content_hash(node.level, &children);
        if node.content_hash != content_hash {
            return Err(format!("摘要节点 {} 的子节点内容指纹不匹配", node.id));
        }
        let cache_key = summary_cache_key(
            &node.id,
            node.level,
            &node.content_hash,
            &node.member_chapters,
            &node.source_fingerprint,
            &node.model,
            node.prompt_version,
            node.protocol_version,
        );
        if node.cache_key != cache_key {
            return Err(format!("摘要节点 {} 的缓存键不匹配", node.id));
        }
        let mut chapters = BTreeSet::new();
        let mut sources = BTreeSet::new();
        let mut child_sources = Vec::new();
        if node.level == 1 {
            for id in &node.child_ids {
                let card = index
                    .cards
                    .iter()
                    .find(|card| &card.id == id)
                    .ok_or_else(|| format!("摘要节点引用了不存在的资料卡 {id}"))?;
                if card.model != node.model {
                    return Err(format!(
                        "摘要节点 {} 的模型指纹与资料卡 {id} 不一致",
                        node.id
                    ));
                }
                if !node.member_chapters.contains(&card.chapter_key) {
                    return Err(format!(
                        "摘要节点 {} 引用了不在覆盖范围内的资料卡 {id}",
                        node.id
                    ));
                }
                chapters.insert(card.chapter_key.clone());
                sources.insert(card.source_id.clone());
                child_sources.push(card.cache_key.clone());
            }
        } else {
            for id in &node.child_ids {
                let child = index
                    .groups
                    .iter()
                    .find(|child| &child.id == id)
                    .ok_or_else(|| format!("摘要节点引用了不存在的下层摘要 {id}"))?;
                validate_node_inner(index, child, visiting, memo)?;
                if child.is_legacy()
                    || child.model != node.model
                    || child.prompt_version != node.prompt_version
                    || child.protocol_version != node.protocol_version
                {
                    return Err(format!(
                        "摘要节点 {} 与下层 {} 的模型/提示词/协议指纹不一致",
                        node.id, child.id
                    ));
                }
                if child.level + 1 != node.level {
                    return Err(format!(
                        "摘要节点 {} 的层级与下层 {} 不衔接",
                        node.id, child.id
                    ));
                }
                for chapter in &child.member_chapters {
                    if !node.member_chapters.contains(chapter) {
                        return Err(format!(
                            "摘要节点 {} 的覆盖范围遗漏了下层章节 {chapter}",
                            node.id
                        ));
                    }
                    chapters.insert(chapter.clone());
                }
                sources.extend(child.source_ids.iter().cloned());
                child_sources.push(child.source_fingerprint.clone());
            }
        }
        if chapters != node.member_chapters.iter().cloned().collect::<BTreeSet<_>>() {
            return Err(format!(
                "摘要节点 {} 的章节集合无法由直接子节点完整还原",
                node.id
            ));
        }
        if sources != node.source_ids.iter().cloned().collect::<BTreeSet<_>>() {
            return Err(format!("摘要节点 {} 的来源集合与子节点不一致", node.id));
        }
        if node.source_fingerprint != summary_source_fingerprint(&child_sources) {
            return Err(format!("摘要节点 {} 的来源指纹不匹配", node.id));
        }
        Ok(())
    })();
    visiting.remove(&node.id);
    memo.insert(node.id.clone(), result.is_ok());
    result
}

pub fn validate_summary_node(
    index: &PortableIndex,
    node: &PortableGroupSummary,
) -> Result<(), String> {
    validate_node_inner(index, node, &mut BTreeSet::new(), &mut HashMap::new())
}

/// Validate every new-protocol node and return the structurally valid, done
/// node IDs. Invalid nodes are omitted from retrieval (their failure is visible
/// in the progress/error state); lower valid branches remain usable.
pub fn valid_summary_ids(index: &PortableIndex) -> BTreeSet<String> {
    let mut memo = HashMap::<String, bool>::new();
    let mut valid = BTreeSet::new();
    for node in &index.groups {
        let current_identity = node.is_legacy()
            || (node.model == index.model
                && node.prompt_version == SUMMARY_PROMPT_VERSION
                && node.protocol_version == SUMMARY_PROTOCOL_VERSION);
        if !current_identity {
            continue;
        }
        let ok = validate_node_inner(
            index,
            node,
            &mut BTreeSet::new(),
            &mut memo,
        )
        .is_ok();
        if ok {
            valid.insert(node.id.clone());
        }
    }
    valid
}

/// Total serialized character cost of the current highest allowed summary
/// frontier. This includes all clue fields and metadata, not just `summary`.
pub fn allowed_frontier_chars(index: &PortableIndex, allowed: &BTreeSet<&str>) -> usize {
    allowed_summary_frontier(index, allowed)
        .into_iter()
        .map(|node| {
            serde_json::to_string(&super::retrieval::summary_to_json(node))
                .map(|text| text.chars().count())
                .unwrap_or(usize::MAX)
        })
        .sum()
}

/// Highest usable nodes whose complete descendant coverage lies inside the
/// allowed chapter set. A cross-boundary root is never selected; its wholly
/// inside descendants become the frontier instead.
pub fn allowed_summary_frontier<'a>(
    index: &'a PortableIndex,
    allowed: &BTreeSet<&str>,
) -> Vec<&'a PortableGroupSummary> {
    let valid = valid_summary_ids(index);
    let allowed_nodes = index
        .groups
        .iter()
        .filter(|node| {
            valid.contains(&node.id)
                && !node.member_chapters.is_empty()
                && node.member_chapters.iter().all(|key| allowed.contains(key.as_str()))
        })
        .collect::<Vec<_>>();
    let allowed_ids = allowed_nodes
        .iter()
        .map(|node| node.id.as_str())
        .collect::<BTreeSet<_>>();
    let mut has_parent = BTreeSet::new();
    for node in &allowed_nodes {
        for child in &node.child_ids {
            if allowed_ids.contains(child.as_str()) {
                has_parent.insert(child.clone());
            }
        }
    }
    let mut frontier = allowed_nodes
        .into_iter()
        .filter(|node| !has_parent.contains(&node.id))
        .collect::<Vec<_>>();
    frontier.sort_by(|a, b| {
        a.member_chapters
            .first()
            .cmp(&b.member_chapters.first())
            .then(a.level.cmp(&b.level))
            .then(a.id.cmp(&b.id))
    });
    frontier
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SummaryTreeCoverage {
    pub covered_chapters: BTreeSet<String>,
    pub missing_chapters: BTreeSet<String>,
    pub frontier_ids: Vec<String>,
    pub nodes_by_level: BTreeMap<u32, usize>,
    pub root_count: usize,
    pub complete: bool,
}

/// Coverage is computed from the actual descendant chapter sets of the valid
/// frontier, not from node counts. Callers can therefore assert that chapter 1,
/// a middle chapter and the last chapter are present.
pub fn summary_tree_coverage(
    index: &PortableIndex,
    allowed: &BTreeSet<&str>,
) -> SummaryTreeCoverage {
    let frontier = allowed_summary_frontier(index, allowed);
    let mut covered = BTreeSet::new();
    for node in &frontier {
        covered.extend(node.member_chapters.iter().cloned());
    }
    let required = allowed.iter().map(|key| (*key).to_owned()).collect::<BTreeSet<_>>();
    let missing = required.difference(&covered).cloned().collect::<BTreeSet<_>>();
    let mut nodes_by_level = BTreeMap::new();
    for node in &index.groups {
        if node.is_done() {
            *nodes_by_level.entry(node.level.max(1)).or_insert(0usize) += 1;
        }
    }
    let valid = valid_summary_ids(index);
    let referenced = index
        .groups
        .iter()
        .filter(|node| valid.contains(&node.id))
        .flat_map(|node| node.child_ids.iter().cloned())
        .collect::<BTreeSet<_>>();
    let root_count = valid
        .iter()
        .filter(|id| !referenced.contains(*id))
        .count();
    SummaryTreeCoverage {
        complete: missing.is_empty() && !required.is_empty(),
        covered_chapters: covered,
        missing_chapters: missing,
        frontier_ids: frontier.iter().map(|node| node.id.clone()).collect(),
        nodes_by_level,
        root_count,
    }
}

/// Reject a generated parent whose output is not shorter than the compact
/// child payload it was asked to compress. This is how "summary inflation"
/// stops safely instead of creating an endless chain of single-child nodes.
pub fn summary_payload_chars(node: &PortableGroupSummary) -> usize {
    node.summary.chars().count()
        + node.key_points.iter().map(|v| v.chars().count()).sum::<usize>()
        + node.characters.iter().map(|v| v.chars().count()).sum::<usize>()
        + node
            .character_changes
            .iter()
            .map(|v| v.chars().count())
            .sum::<usize>()
        + node.locations.iter().map(|v| v.chars().count()).sum::<usize>()
        + node.events.iter().map(|v| v.chars().count()).sum::<usize>()
        + node
            .causal_links
            .iter()
            .map(|v| v.chars().count())
            .sum::<usize>()
        + node
            .relations
            .iter()
            .map(|v| v.chars().count())
            .sum::<usize>()
        + node.threads.iter().map(|v| v.chars().count()).sum::<usize>()
        + node.timeline.iter().map(|v| v.chars().count()).sum::<usize>()
        + node
            .unresolved
            .iter()
            .map(|v| v.chars().count())
            .sum::<usize>()
}

pub fn mark_failed_summary(
    id: String,
    level: u32,
    source_id: &str,
    child_ids: Vec<String>,
    member_chapters: Vec<String>,
    source_ids: Vec<String>,
    source_fingerprint: String,
    content_hash: String,
    model: &str,
    prompt_version: u32,
    error: String,
) -> PortableGroupSummary {
    let cache_key = summary_cache_key(
        &id,
        level,
        &content_hash,
        &member_chapters,
        &source_fingerprint,
        model,
        prompt_version,
        SUMMARY_PROTOCOL_VERSION,
    );
    PortableGroupSummary {
        id,
        source_id: source_id.to_owned(),
        child_ids,
        member_chapters,
        level,
        cache_key,
        content_hash,
        source_ids,
        source_fingerprint,
        model: model.to_owned(),
        prompt_version,
        protocol_version: SUMMARY_PROTOCOL_VERSION,
        status: TaskStatus::Failed,
        error,
        ..Default::default()
    }
}
