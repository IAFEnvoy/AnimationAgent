//! R1-01/02/03 pure-logic coverage for the recursive summary tree. These are
//! deliberately distinct from real-DLL/GUI tests in the `screenplay` crate.

use screenplay_core::source_index::chapter::{self, BuiltIndex};
use screenplay_core::source_index::dependency::{carry_portable, reconcile};
use screenplay_core::source_index::normalize::normalize_bytes;
use screenplay_core::source_index::retrieval::{
    IndexedContext, RetrievalStage, RuntimeChapter, ScopedChunk, select_context,
    selection_json,
};
use screenplay_core::source_index::summary::*;
use screenplay_core::source_index::summary_tree::{
    SummaryChildFingerprint, allowed_frontier_chars, allowed_summary_frontier,
    summary_cache_key, summary_content_hash, summary_node_id, summary_source_fingerprint,
    summary_tree_coverage, valid_summary_ids, validate_summary_node,
};
use screenplay_core::workflow::material::{
    SummaryChild, material_cache_key, parse_material_group, summary_children_payload_chars,
};
use serde_json::json;
use std::sync::Arc;

fn text(chapters: usize, changed: Option<usize>) -> String {
    let mut out = String::new();
    for index in 1..=chapters {
        out.push_str(&format!("第{index}章 雨夜线索{index}\n"));
        let suffix = if changed == Some(index) {
            "这一章被修改，唯一的新事件发生了。"
        } else {
            "林夏与周沉在旧仓库核对玉佩线索。"
        };
        out.push_str(&format!("{suffix}这是第{index}章的独有正文。\n\n"));
    }
    out
}

struct Fixture {
    index: PortableIndex,
    built: BuiltIndex,
}

fn make_fixture(chapters: usize, model: &str) -> Fixture {
    let source = normalize_bytes(text(chapters, None).as_bytes()).unwrap();
    let built = chapter::build(&source, 1_200);
    let portable_built = reconcile(&source, &built, None);
    let mut index =
        carry_portable(None, portable_built, "gen-1", 1, 1_200, model, MATERIAL_PROMPT_VERSION);
    index.range = Some(AdaptationRange {
        start_chapter: index.chapters.first().unwrap().key.clone(),
        end_chapter: index.chapters.last().unwrap().key.clone(),
    });
    let cards = index_chunks(&built, &index)
        .into_iter()
        .map(|(chunk, built_chunk)| {
            let cache_key = material_cache_key(
                &chunk,
                model,
                MATERIAL_PROMPT_VERSION,
                screenplay_core::source_index::chapter::CHUNK_SPEC_VERSION,
            );
            PortableMaterialCard {
                id: format!("card_{}", &cache_key[..24]),
                source_id: "src_001".into(),
                chapter_key: chunk.chapter_key.clone(),
                chunk_key: chunk.stable_key.clone(),
                chunk_id: chunk.id.clone(),
                content_hash: chunk.content_hash.clone(),
                cache_key,
                model: model.into(),
                prompt_version: MATERIAL_PROMPT_VERSION,
                summary: format!("第{}章短卡：玉佩与旧仓库。", built_chunk.ordinal + 1),
                ..Default::default()
            }
        })
        .collect::<Vec<_>>();
    index.cards.extend(cards);
    Fixture { index, built }
}

fn index_chunks<'a>(built: &'a BuiltIndex, index: &'a PortableIndex) -> Vec<(ScopedChunk, &'a chapter::BuiltChunk)> {
    built
        .chunks
        .iter()
        .filter_map(|chunk| {
            let source_ordinal = built
                .chapters
                .iter()
                .find(|item| item.key == chunk.chapter_key)?
                .ordinal;
            let chapter = index
                .chapters
                .iter()
                .find(|chapter| chapter.ordinal == source_ordinal)?;
            Some((
                ScopedChunk {
                    id: chunk.id.clone(),
                    stable_key: chunk.stable_key.clone(),
                    source_id: chapter.source_id.clone(),
                    chapter_key: chapter.key.clone(),
                    chapter_title: chapter.title.clone(),
                    start: chunk.start as u64,
                    end: chunk.end as u64,
                    content_hash: chunk.content_hash.clone(),
                    text: Arc::from(chunk.text.as_str()),
                },
                chunk,
            ))
        })
        .collect()
}

fn runtime(index: &PortableIndex, built: &BuiltIndex) -> IndexedContext {
    let chunks = index_chunks(built, index);
    let mut chapters = Vec::new();
    for chapter in &index.chapters {
        let Some(source_chapter) = built.chapters.iter().find(|item| item.ordinal == chapter.ordinal) else {
            continue;
        };
        chapters.push(RuntimeChapter {
            key: chapter.key.clone(),
            source_id: chapter.source_id.clone(),
            ordinal: chapter.ordinal,
            title: chapter.title.clone(),
            level: chapter.level,
            volume: chapter.volume.clone(),
            start: chapter.start,
            end: chapter.end,
            content_hash: chapter.content_hash.clone(),
            chunks: chunks
                .iter()
                .filter(|(chunk, _)| chunk.chapter_key == chapter.key)
                .map(|(chunk, _)| chunk.clone())
                .collect(),
        });
        let _ = source_chapter;
    }
    IndexedContext {
        generation: index.generation.clone(),
        spec_version: index.spec_version,
        prompt_version: index.prompt_version,
        model: index.model.clone(),
        chapters,
        index: index.clone(),
    }
}

fn attach_node(
    index: &mut PortableIndex,
    child_ids: &[String],
    level: u32,
    label: &str,
    model: &str,
    prompt_version: u32,
) -> PortableGroupSummary {
    let mut chapters = Vec::new();
    let mut source_ids = Vec::new();
    let mut child_sources = Vec::new();
    let mut fingerprints = Vec::new();
    for id in child_ids {
        if level == 1 {
            let card = index.cards.iter().find(|card| &card.id == id).unwrap();
            if !chapters.contains(&card.chapter_key) {
                chapters.push(card.chapter_key.clone());
            }
            if !source_ids.contains(&card.source_id) {
                source_ids.push(card.source_id.clone());
            }
            child_sources.push(card.cache_key.clone());
            fingerprints.push(SummaryChildFingerprint::card(card));
        } else {
            let node = index.groups.iter().find(|node| &node.id == id).unwrap();
            for chapter in &node.member_chapters {
                if !chapters.contains(chapter) {
                    chapters.push(chapter.clone());
                }
            }
            for source in &node.source_ids {
                if !source_ids.contains(source) {
                    source_ids.push(source.clone());
                }
            }
            child_sources.push(node.source_fingerprint.clone());
            fingerprints.push(SummaryChildFingerprint::node(node));
        }
    }
    source_ids.sort();
    let id = summary_node_id(level, child_ids);
    let content_hash = summary_content_hash(level, &fingerprints);
    let source_fingerprint = summary_source_fingerprint(&child_sources);
    let children = child_ids
        .iter()
        .map(|id| {
            if level == 1 {
                SummaryChild::Card(index.cards.iter().find(|card| &card.id == id).unwrap())
            } else {
                SummaryChild::Node(index.groups.iter().find(|node| &node.id == id).unwrap())
            }
        })
        .collect::<Vec<_>>();
    let child_chars = summary_children_payload_chars(&children);
    let raw = json!({
        "version": 2,
        "groupId": id,
        "childIds": child_ids,
        "summary": format!("{label} 的压缩摘要，覆盖章节与伏笔。"),
        "keyPoints": [label],
        "characters": ["林夏", "周沉"],
        "characterChanges": ["调查推进"],
        "locations": ["旧仓库"],
        "events": ["核对玉佩"],
        "causalLinks": ["玉佩—旧仓库—调查"],
        "relations": ["合作查案"],
        "threads": ["玉佩来历仍待回收"],
        "timeline": ["调查当日"],
        "unresolved": ["幕后主使"],
        "evidence": []
    })
    .to_string();
    let node = parse_material_group(
        &raw,
        &id,
        level,
        &chapters,
        child_ids,
        &content_hash,
        &source_ids,
        &source_fingerprint,
        child_chars,
        model,
        prompt_version,
    )
    .unwrap();
    index.groups.push(node.clone());
    node
}

fn build_levels(index: &mut PortableIndex, model: &str) -> Vec<usize> {
    let mut current = index.cards.iter().map(|card| card.id.clone()).collect::<Vec<_>>();
    let mut level = 1u32;
    let mut counts = Vec::new();
    while !current.is_empty() {
        let mut parents = Vec::new();
        for (group_index, group) in current.chunks(SUMMARY_MAX_CHILDREN).enumerate() {
            let node = attach_node(
                index,
                group,
                level,
                &format!("L{level}-{group_index}"),
                model,
                SUMMARY_PROMPT_VERSION,
            );
            parents.push(node.id);
        }
        counts.push(parents.len());
        if parents.len() <= 1 {
            break;
        }
        current = parents;
        level += 1;
    }
    counts
}

#[test]
fn hierarchical_summary_covers_entire_selected_range() {
    let mut fixture = make_fixture(70, "mock");
    let counts = build_levels(&mut fixture.index, "mock");
    assert_eq!(counts, vec![9, 2, 1]);
    assert!(valid_summary_ids(&fixture.index).len() == 12);
    let allowed = fixture
        .index
        .chapters
        .iter()
        .map(|chapter| chapter.key.as_str())
        .collect();
    let coverage = summary_tree_coverage(&fixture.index, &allowed);
    assert!(coverage.complete);
    assert_eq!(coverage.covered_chapters.len(), 70);
    assert!(coverage.covered_chapters.contains(&fixture.index.chapters[0].key));
    assert!(coverage.covered_chapters.contains(&fixture.index.chapters[34].key));
    assert!(coverage.covered_chapters.contains(&fixture.index.chapters[69].key));
    assert_eq!(coverage.frontier_ids.len(), 1);
    assert_eq!(fixture.index.groups.last().unwrap().level, 3);
}

#[test]
fn hierarchical_summary_stops_when_budget_fits() {
    let mut fixture = make_fixture(8, "mock");
    let counts = build_levels(&mut fixture.index, "mock");
    assert_eq!(counts, vec![1]);
    let allowed = fixture.index.chapters.iter().map(|c| c.key.as_str()).collect();
    let chars = allowed_frontier_chars(&fixture.index, &allowed);
    assert!(chars <= SUMMARY_TREE_TARGET_CHARS, "{chars}");
    assert_eq!(allowed_summary_frontier(&fixture.index, &allowed).len(), 1);
    assert_eq!(fixture.index.groups.len(), 1);
    // A larger case cannot fit one level, so the planner continues upward.
    let mut large = make_fixture(70, "mock");
    let counts = build_levels(&mut large.index, "mock");
    assert!(counts.len() > 1);
}

#[test]
fn hierarchical_summary_never_recurses_forever() {
    let fixture = make_fixture(2, "mock");
    let mut cyclic = PortableGroupSummary {
        protocol_version: SUMMARY_PROTOCOL_VERSION,
        status: TaskStatus::Done,
        summary: "循环".into(),
        level: 2,
        ..Default::default()
    };
    cyclic.child_ids = vec![cyclic.id.clone()];
    cyclic.id = summary_node_id(2, &cyclic.child_ids);
    assert!(validate_summary_node(&fixture.index, &cyclic).is_err());
    let mut too_deep = cyclic.clone();
    too_deep.level = SUMMARY_MAX_LEVEL + 1;
    too_deep.child_ids.clear();
    assert!(validate_summary_node(&fixture.index, &too_deep).is_err());
    assert_eq!(SUMMARY_MAX_LEVEL, 8);

    // A summary which grows the payload is rejected instead of spawning a
    // never-shrinking chain of single-child nodes.
    let mut large = make_fixture(2, "mock");
    let cards = large.index.cards.clone();
    let ids = cards.iter().map(|card| card.id.clone()).collect::<Vec<_>>();
    let id = summary_node_id(1, &ids);
    let fingerprints = cards.iter().map(SummaryChildFingerprint::card).collect::<Vec<_>>();
    let content = summary_content_hash(1, &fingerprints);
    let raw = json!({
        "version": 2, "groupId": id, "childIds": ids,
        "summary": "无限膨胀".repeat(200), "evidence": []
    })
    .to_string();
    let error = parse_material_group(
        &raw,
        &id,
        1,
        &large.index.chapters.iter().map(|c| c.key.clone()).collect::<Vec<_>>(),
        &cards.iter().map(|c| c.id.clone()).collect::<Vec<_>>(),
        &content,
        &["src_001".to_string()],
        "source-fp",
        32,
        "mock",
        SUMMARY_PROMPT_VERSION,
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("没有有效压缩"), "{error}");
    large.index.groups.clear();
}

#[test]
fn hierarchical_summary_rejects_invalid_child_references() {
    let mut fixture = make_fixture(2, "mock");
    let ids = fixture.index.cards.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
    let id = summary_node_id(1, &ids);
    let raw = json!({
        "version": 2, "groupId": id,
        "childIds": [ids[0], "child_does_not_exist"],
        "summary": "伪造子节点", "evidence": []
    })
    .to_string();
    let err = parse_material_group(
        &raw,
        &id,
        1,
        &fixture.index.chapters.iter().map(|c| c.key.clone()).collect::<Vec<_>>(),
        &ids,
        "content-hash",
        &["src_001".to_string()],
        "source-fp",
        100_000,
        "mock",
        SUMMARY_PROMPT_VERSION,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("childIds"), "{err}");
    let node = attach_node(&mut fixture.index, &ids, 1, "valid-before-tamper", "mock", SUMMARY_PROMPT_VERSION);
    let mut bad = node;
    bad.child_ids = vec![ids[0].clone(), "missing".into()];
    assert!(validate_summary_node(&fixture.index, &bad).is_err());
}

#[test]
fn hierarchical_summary_is_not_original_evidence() {
    let mut fixture = make_fixture(2, "mock");
    let ids = fixture.index.cards.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
    let node = attach_node(&mut fixture.index, &ids, 1, "clue-only", "mock", SUMMARY_PROMPT_VERSION);
    let ctx = runtime(&fixture.index, &fixture.built);
    let json = selection_json(&ctx, &[node.id.clone()]);
    assert_eq!(json[0]["kind"], "summary");
    assert!(json[0].get("excerpt").is_none());
    assert!(json[0].get("evidence").is_none());
    assert!(json[0]["note"].as_str().unwrap().contains("not source evidence"));
    let selection = select_context(
        &ctx,
        RetrievalStage::Analysis,
        "",
        &Default::default(),
        20_000,
    )
    .unwrap();
    assert!(selection.used_summaries.contains(&node.id));
    assert!(selection.scope.chunks.iter().all(|chunk| !chunk.id.starts_with("sum_")));
    // Even a group DTO which claims evidence is rejected.
    let raw = json!({
        "version": 2, "groupId": node.id, "childIds": node.child_ids,
        "summary": "试图伪装原文证据", "evidence": [{"chunkId":"x","excerpt":"x"}]
    })
    .to_string();
    let error = parse_material_group(
        &raw,
        &node.id,
        node.level,
        &node.member_chapters,
        &node.child_ids,
        &node.content_hash,
        &node.source_ids,
        &node.source_fingerprint,
        100_000,
        "mock",
        node.prompt_version,
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("不允许附带原文证据"), "{error}");
}

#[test]
fn hierarchical_summary_reuses_unchanged_branches() {
    let mut old = make_fixture(16, "mock");
    let ids = old.index.cards.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
    let first_ids = &ids[..8];
    let second_ids = &ids[8..];
    let first = attach_node(&mut old.index, first_ids, 1, "first", "mock", SUMMARY_PROMPT_VERSION);
    let second = attach_node(&mut old.index, second_ids, 1, "second", "mock", SUMMARY_PROMPT_VERSION);
    attach_node(
        &mut old.index,
        &[first.id.clone(), second.id.clone()],
        2,
        "root",
        "mock",
        SUMMARY_PROMPT_VERSION,
    );
    let normalized = normalize_bytes(text(16, Some(10)).as_bytes()).unwrap();
    let built = chapter::build(&normalized, 1_200);
    let rebuilt = reconcile(&normalized, &built, Some(&old.index));
    let next = carry_portable(
        Some(&old.index),
        rebuilt,
        "gen-2",
        1,
        1_200,
        "mock",
        MATERIAL_PROMPT_VERSION,
    );
    assert!(next.groups.iter().any(|node| node.id == first.id));
    assert!(!next.groups.iter().any(|node| node.id == second.id));
    assert!(!next.groups.iter().any(|node| node.level == 2));
    assert!(next.groups.iter().all(|node| node.member_chapters.iter().all(|key| key != &old.index.chapters[9].key)));
}

#[test]
fn hierarchical_summary_invalidates_changed_ancestors() {
    let mut old = make_fixture(16, "mock");
    let ids = old.index.cards.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
    let first = attach_node(&mut old.index, &ids[..8], 1, "first", "mock", SUMMARY_PROMPT_VERSION);
    let second = attach_node(&mut old.index, &ids[8..], 1, "second", "mock", SUMMARY_PROMPT_VERSION);
    let root = attach_node(
        &mut old.index,
        &[first.id.clone(), second.id.clone()],
        2,
        "root",
        "mock",
        SUMMARY_PROMPT_VERSION,
    );
    let normalized = normalize_bytes(text(16, Some(2)).as_bytes()).unwrap();
    let built = chapter::build(&normalized, 1_200);
    let rebuilt = reconcile(&normalized, &built, Some(&old.index));
    let next = carry_portable(
        Some(&old.index),
        rebuilt,
        "gen-3",
        1,
        1_200,
        "mock",
        MATERIAL_PROMPT_VERSION,
    );
    assert!(!next.groups.iter().any(|node| node.id == first.id));
    assert!(!next.groups.iter().any(|node| node.id == root.id));
    assert!(next.groups.iter().any(|node| node.id == second.id));
}

#[test]
fn hierarchical_summary_respects_model_fingerprint() {
    let mut fixture = make_fixture(2, "model-a");
    let ids = fixture.index.cards.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
    let node = attach_node(&mut fixture.index, &ids, 1, "model-bound", "model-a", SUMMARY_PROMPT_VERSION);
    let allowed = fixture.index.chapters.iter().map(|c| c.key.as_str()).collect();
    assert!(valid_summary_ids(&fixture.index).contains(&node.id));
    let a = summary_cache_key(
        &node.id,
        node.level,
        &node.content_hash,
        &node.member_chapters,
        &node.source_fingerprint,
        "model-a",
        SUMMARY_PROMPT_VERSION,
        SUMMARY_PROTOCOL_VERSION,
    );
    let b = summary_cache_key(
        &node.id,
        node.level,
        &node.content_hash,
        &node.member_chapters,
        &node.source_fingerprint,
        "model-b",
        SUMMARY_PROMPT_VERSION,
        SUMMARY_PROTOCOL_VERSION,
    );
    assert_ne!(a, b);
    fixture.index.model = "model-b".into();
    assert!(!valid_summary_ids(&fixture.index).contains(&node.id));
    assert!(allowed_summary_frontier(&fixture.index, &allowed).is_empty());
}

#[test]
fn hierarchical_summary_respects_prompt_version() {
    let mut fixture = make_fixture(2, "mock");
    let ids = fixture.index.cards.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
    let old_prompt = attach_node(&mut fixture.index, &ids, 1, "old-prompt", "mock", SUMMARY_PROMPT_VERSION - 1);
    assert!(validate_summary_node(&fixture.index, &old_prompt).is_ok());
    assert!(!valid_summary_ids(&fixture.index).contains(&old_prompt.id));
    let current = attach_node(&mut fixture.index, &ids, 1, "new-prompt", "mock", SUMMARY_PROMPT_VERSION);
    assert!(valid_summary_ids(&fixture.index).contains(&current.id));
    let old = summary_cache_key(
        &current.id,
        current.level,
        &current.content_hash,
        &current.member_chapters,
        &current.source_fingerprint,
        "mock",
        SUMMARY_PROMPT_VERSION - 1,
        SUMMARY_PROTOCOL_VERSION,
    );
    assert_ne!(old, current.cache_key);
}

#[test]
fn narrowed_range_rejects_cross_boundary_ancestors() {
    let mut fixture = make_fixture(4, "mock");
    let ids = fixture.index.cards.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
    let a = attach_node(&mut fixture.index, &ids[..2], 1, "first-two", "mock", SUMMARY_PROMPT_VERSION);
    let b = attach_node(&mut fixture.index, &ids[2..], 1, "last-two", "mock", SUMMARY_PROMPT_VERSION);
    let root = attach_node(
        &mut fixture.index,
        &[a.id.clone(), b.id.clone()],
        2,
        "cross-root",
        "mock",
        SUMMARY_PROMPT_VERSION,
    );
    fixture.index.range = Some(AdaptationRange {
        start_chapter: fixture.index.chapters[2].key.clone(),
        end_chapter: fixture.index.chapters[3].key.clone(),
    });
    let allowed = fixture.index.range_chapters().into_iter().map(|c| c.key.as_str()).collect();
    let frontier = allowed_summary_frontier(&fixture.index, &allowed);
    assert_eq!(frontier.len(), 1);
    assert_eq!(frontier[0].id, b.id);
    let ctx = IndexedContext {
        generation: fixture.index.generation.clone(),
        spec_version: fixture.index.spec_version,
        prompt_version: fixture.index.prompt_version,
        model: fixture.index.model.clone(),
        chapters: Vec::new(),
        index: fixture.index.clone(),
    };
    assert!(selection_json(&ctx, &[root.id.clone(), a.id.clone(), b.id.clone()])
        .iter()
        .all(|value| value["id"] != root.id && value["id"] != a.id));
    assert_eq!(selection_json(&ctx, &[b.id.clone()])[0]["id"], b.id);
}

#[test]
fn missing_range_endpoint_never_sends_requests() {
    let mut fixture = make_fixture(4, "mock");
    let ids = fixture.index.cards.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
    build_levels(&mut fixture.index, "mock");
    assert!(!ids.is_empty());
    fixture.index.range.as_mut().unwrap().end_chapter = "chapter-deleted".into();
    assert!(fixture.index.range_chapters().is_empty());
    let ctx = runtime(&fixture.index, &fixture.built);
    assert!(ctx.scoped_chunks().is_empty());
    let error = select_context(&ctx, RetrievalStage::Analysis, "", &Default::default(), 20_000)
        .unwrap_err();
    assert!(error.contains("无法容纳") || error.contains("无法"), "{error}");
}

#[test]
fn required_evidence_over_budget_pauses() {
    let fixture = make_fixture(1, "mock");
    let ctx = runtime(&fixture.index, &fixture.built);
    let required = [ctx.scoped_chunks()[0].id.clone()].into();
    let error = select_context(&ctx, RetrievalStage::SceneWrite, "", &required, 1).unwrap_err();
    assert!(error.contains("必需证据") && error.contains("预算"), "{error}");
    assert!(ctx.scoped_chunks()[0].text.chars().count() > 1);
}

#[test]
fn missing_usage_is_not_estimated() {
    let mut usage = MaterialUsage::default();
    usage.record(None);
    assert_eq!(usage.unknown, 1);
    assert_eq!(usage.reported, 0);
    assert_eq!((usage.input, usage.output, usage.total), (0, 0, 0));
    assert!(usage.label().contains("未知"));
    assert!(!usage.label().starts_with("0 tokens"));
    usage.record(Some(aa_agent_api::ServerUsage {
        input: 11,
        output: 7,
        total: 18,
        cached: None,
    }));
    assert_eq!(usage.total, 18);
    assert_eq!(usage.reported, 1);
    assert_eq!(usage.unknown, 1);
    assert!(usage.label().contains("18 tokens"));
    assert!(usage.label().contains("1 次未上报"));
}

#[test]
fn legacy_sp05_document_still_opens() {
    // This is the compact shape emitted by original SP05: no childIds,
    // protocolVersion, status, error or richer continuity fields.
    let old = json!({
        "version": 1,
        "status": "ready",
        "generation": "old-sp05-generation",
        "model": "old-model",
        "promptVersion": 1,
        "groups": [{
            "id": "grp_old_sp05",
            "source_id": "all",
            "memberChapters": ["ch_old_1", "ch_old_2"],
            "level": 2,
            "summary": "旧版 SP05 阶段摘要仍可显示",
            "model": "old-model",
            "promptVersion": 1
        }]
    });
    let mut index: PortableIndex = serde_json::from_value(old).unwrap();
    assert_eq!(index.groups.len(), 1);
    let old_group = &index.groups[0];
    assert_eq!(old_group.protocol_version, 0);
    assert_eq!(old_group.status, TaskStatus::Pending);
    assert!(old_group.is_done(), "旧版非空摘要按成功节点读取");
    assert_eq!(old_group.child_ids.len(), 0);
    assert_eq!(index.extra.len(), 0);
    index.model = "old-model".into();
    assert!(valid_summary_ids(&index).contains(&old_group.id));
}
