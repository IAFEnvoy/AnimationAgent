//! Stable chapter identity across index rebuilds, content-hash cache matching
//! and relocation of persisted evidence after source offsets move.

use super::chapter::{BuiltChunk, BuiltIndex};
use super::normalize::{short_hash, NormalizedSource};
use super::retrieval::IndexedContext;
use super::summary::{ChapterChange, PortableChapter, PortableIndex};
use crate::document::Aascript;
use serde_json::Value as V;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Clone, Debug, Default)]
pub struct ReconcileStats {
    pub added: usize,
    pub modified: usize,
    pub unchanged: usize,
    pub ambiguous: usize,
    pub removed_keys: Vec<String>,
    pub changed_keys: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct BuiltPortable {
    pub chapters: Vec<PortableChapter>,
    pub chunks: Vec<BuiltChunk>,
    pub stats: ReconcileStats,
}

/// Reconcile new chapters/chunks with the previous portable directory.
///
/// Stable chapter identity is not an ordinal or the whole-book hash. A unique
/// normalized title keeps identity across body edits; a unique body hash keeps
/// identity across a rename/move. Duplicate titles or duplicate bodies that
/// cannot be paired unambiguously are marked NeedsReview rather than migrated.
pub fn reconcile(
    normalized: &NormalizedSource,
    built: &BuiltIndex,
    old: Option<&PortableIndex>,
) -> BuiltPortable {
    let old_chapters = old.map(|index| index.chapters.as_slice()).unwrap_or(&[]);
    let mut matched: Vec<Option<usize>> = vec![None; built.chapters.len()];
    let mut used_old = vec![false; old_chapters.len()];
    let mut ambiguous = vec![false; built.chapters.len()];

    let mut new_by_title = BTreeMap::<String, Vec<usize>>::new();
    let mut old_by_title = BTreeMap::<String, Vec<usize>>::new();
    for (index, chapter) in built.chapters.iter().enumerate() {
        new_by_title
            .entry(chapter.normalized_title.clone())
            .or_default()
            .push(index);
    }
    for (index, chapter) in old_chapters.iter().enumerate() {
        old_by_title
            .entry(super::chapter::normalize_title(&chapter.title))
            .or_default()
            .push(index);
    }
    // Pass 1: unique title pairs, regardless of body edits.
    for (title, new_indices) in &new_by_title {
        let old_indices = old_by_title.get(title);
        if new_indices.len() == 1
            && let Some(old_indices) = old_indices
            && old_indices.len() == 1
        {
            matched[new_indices[0]] = Some(old_indices[0]);
            used_old[old_indices[0]] = true;
        }
    }
    // Pass 2: unique exact body hash among still-unmatched duplicate-title
    // groups. Only a one-to-one pair is trusted.
    for (title, new_indices) in &new_by_title {
        let Some(old_indices) = old_by_title.get(title) else {
            continue;
        };
        if new_indices.len() == 1 && old_indices.len() == 1 {
            continue;
        }
        let mut counts = HashMap::<&str, (Vec<usize>, Vec<usize>)>::new();
        for &i in new_indices {
            if matched[i].is_none() {
                counts
                    .entry(built.chapters[i].content_hash.as_str())
                    .or_default()
                    .0
                    .push(i);
            }
        }
        for &i in old_indices {
            if !used_old[i] {
                counts
                    .entry(old_chapters[i].content_hash.as_str())
                    .or_default()
                    .1
                    .push(i);
            }
        }
        for (new_list, old_list) in counts.values() {
            if new_list.len() == 1 && old_list.len() == 1 {
                matched[new_list[0]] = Some(old_list[0]);
                used_old[old_list[0]] = true;
            }
        }
        for &i in new_indices {
            if matched[i].is_none() {
                ambiguous[i] = true;
            }
        }
    }
    // Pass 3: unique content hash across all unmatched chapters (title edits
    // and moves). Duplicated body hashes cannot be paired blindly.
    let mut old_by_hash = HashMap::<&str, Vec<usize>>::new();
    let mut new_by_hash = HashMap::<&str, Vec<usize>>::new();
    for (i, chapter) in old_chapters.iter().enumerate() {
        if !used_old[i] {
            old_by_hash.entry(chapter.content_hash.as_str()).or_default().push(i);
        }
    }
    for (i, chapter) in built.chapters.iter().enumerate() {
        if matched[i].is_none() && !ambiguous[i] {
            new_by_hash.entry(chapter.content_hash.as_str()).or_default().push(i);
        }
    }
    for (hash, new_list) in &new_by_hash {
        if let Some(old_list) = old_by_hash.get(hash)
            && new_list.len() == 1
            && old_list.len() == 1
        {
            matched[new_list[0]] = Some(old_list[0]);
            used_old[old_list[0]] = true;
        }
    }
    for (i, chapter) in built.chapters.iter().enumerate() {
        if matched[i].is_none()
            && (new_by_title
                .get(&chapter.normalized_title)
                .is_some_and(|new| new.len() > 1)
                || old_by_title
                    .get(&chapter.normalized_title)
                    .is_some_and(|old| old.len() > 1))
        {
            ambiguous[i] = true;
        }
    }

    let mut stats = ReconcileStats::default();
    let mut chapters = Vec::with_capacity(built.chapters.len());
    let mut old_key_for_new = vec![None::<String>; built.chapters.len()];
    let mut key_map = HashMap::<String, String>::new();
    for (i, chapter) in built.chapters.iter().enumerate() {
        let change;
        let key;
        let needs_review;
        if let Some(old_index) = matched[i] {
            let previous = &old_chapters[old_index];
            key = previous.key.clone();
            needs_review = false;
            let title_changed = previous.title != chapter.title;
            let content_changed = previous.content_hash != chapter.content_hash;
            change = if !title_changed && !content_changed {
                ChapterChange::Unchanged
            } else if content_changed && (title_changed || previous.title != chapter.title) {
                if previous.title == chapter.title {
                    ChapterChange::ContentChanged
                } else {
                    ChapterChange::Modified
                }
            } else if title_changed {
                ChapterChange::RenamedOrMoved
            } else {
                ChapterChange::ContentChanged
            };
            old_key_for_new[i] = Some(key.clone());
        } else if ambiguous[i] {
            key = chapter.key.clone();
            change = ChapterChange::Ambiguous;
            needs_review = true;
        } else {
            key = chapter.key.clone();
            change = ChapterChange::Added;
            needs_review = false;
        }
        match change {
            ChapterChange::Unchanged => stats.unchanged += 1,
            ChapterChange::Added => stats.added += 1,
            ChapterChange::Ambiguous => stats.ambiguous += 1,
            _ => {
                stats.modified += 1;
                stats.changed_keys.push(key.clone());
            }
        }
        key_map.insert(chapter.key.clone(), key.clone());
        let chunk_count = built
            .chunks
            .iter()
            .filter(|chunk| chunk.chapter_key == chapter.key)
            .count();
        chapters.push(PortableChapter {
            key,
            source_id: old.map(|_| String::new()).unwrap_or_default(),
            ordinal: chapter.ordinal,
            title: chapter.title.clone(),
            level: chapter.level,
            volume: chapter.volume.clone(),
            start: chapter.start as u64,
            end: chapter.end as u64,
            raw_start: normalized.raw_offset(chapter.start).unwrap_or(0) as u64,
            raw_end: normalized.raw_offset(chapter.end).unwrap_or(normalized.raw_bytes) as u64,
            content_hash: chapter.content_hash.clone(),
            title_hash: chapter.title_hash.clone(),
            change,
            chunk_count,
            needs_review,
        });
    }
    for (i, chapter) in old_chapters.iter().enumerate() {
        if !used_old[i] {
            stats.removed_keys.push(chapter.key.clone());
        }
    }
    // Re-key chunks against final chapter identities. The stable key includes
    // the final chapter key, content hash and occurrence of identical chunks
    // in that chapter, so duplicate paragraphs cannot share a cache slot.
    let mut chunks = Vec::with_capacity(built.chunks.len());
    let mut occurrence = HashMap::<(String, String), usize>::new();
    for chunk in &built.chunks {
        let chapter_key = key_map
            .get(&chunk.chapter_key)
            .cloned()
            .unwrap_or_else(|| chunk.chapter_key.clone());
        let count = occurrence
            .entry((chapter_key.clone(), chunk.content_hash.clone()))
            .or_insert(0);
        let stable_key = format!(
            "ck_{}",
            short_hash(
                "AnimationAgentSourceChunkV1",
                &[
                    &chapter_key,
                    &chunk.content_hash,
                    &count.to_string(),
                    &super::chapter::CHUNK_SPEC_VERSION.to_string()
                ],
                24
            )
        );
        *count += 1;
        let mut adjusted = chunk.clone();
        adjusted.chapter_key = chapter_key;
        adjusted.stable_key = stable_key;
        chunks.push(adjusted);
    }
    BuiltPortable {
        chapters,
        chunks,
        stats,
    }
}

/// Create the new portable index, carrying only material cards attached to
/// chunks whose stable key and content hash still exist. Full source text is
/// never copied into this structure.
pub fn carry_portable(
    old: Option<&PortableIndex>,
    rebuilt: BuiltPortable,
    generation: &str,
    spec_version: u32,
    chunk_chars: usize,
    model: &str,
    prompt_version: u32,
) -> PortableIndex {
    let mut portable = PortableIndex::new(spec_version, chunk_chars);
    portable.generation = generation.to_owned();
    portable.chapters = rebuilt.chapters;
    if let Some(old) = old {
        portable.model = model.to_owned();
        portable.prompt_version = prompt_version;
        let same_material_basis = old.model == model && old.prompt_version == prompt_version;
        let by_key = rebuilt
            .chunks
            .iter()
            .map(|chunk| ((chunk.stable_key.as_str(), chunk.content_hash.as_str()), chunk))
            .collect::<HashMap<_, _>>();
        portable.cards = if same_material_basis {
            old.cards
                .iter()
                .filter(|card| by_key.contains_key(&(card.chunk_key.as_str(), card.content_hash.as_str())))
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        portable.groups = if same_material_basis {
            old.groups
                .iter()
                .filter(|group| {
                    if group.protocol_version == super::summary::SUMMARY_PROTOCOL_VERSION {
                        group.model == model
                            && group.prompt_version == super::summary::SUMMARY_PROMPT_VERSION
                            && group.member_chapters.iter().all(|key| {
                                portable.chapters.iter().any(|chapter| &chapter.key == key)
                            })
                    } else {
                        // Legacy one-level groups had no child fingerprints.
                        // Preserve the conservative original rule for them.
                        !group.member_chapters.is_empty()
                            && group.member_chapters.iter().all(|key| {
                                portable.chapters.iter().any(|chapter| {
                                    &chapter.key == key
                                        && chapter.change == ChapterChange::Unchanged
                                })
                            })
                    }
                })
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        // Validate new-protocol nodes bottom-up against the carried cards and
        // child nodes. Unchanged branches survive even when unrelated chapters
        // were inserted/modified; a changed card invalidates its ancestors.
        let valid_groups = super::summary_tree::valid_summary_ids(&portable);
        portable.groups.retain(|group| {
            group.protocol_version == 0 || valid_groups.contains(&group.id)
        });
        portable.usage = old.usage.clone();
        let mut tasks = old
            .tasks
            .iter()
            .filter(|task| same_material_basis && {
                rebuilt.chunks.iter().any(|chunk| {
                    chunk.stable_key == task.chunk_key
                }) && (task.status != super::summary::TaskStatus::Done
                    || portable.cards.iter().any(|card| card.chunk_key == task.chunk_key))
            })
            .cloned()
            .collect::<Vec<_>>();
        for chunk in &rebuilt.chunks {
            if !tasks.iter().any(|task| task.chunk_key == chunk.stable_key) {
                tasks.push(super::summary::MaterialTask {
                    chunk_key: chunk.stable_key.clone(),
                    chapter_key: chunk.chapter_key.clone(),
                    ..Default::default()
                });
            }
        }
        portable.tasks = tasks;
        // Keep unresolved bounds until the user explicitly chooses a new range.
        portable.range = old.range.clone();
    } else {
        portable.model = model.to_owned();
        portable.prompt_version = prompt_version;
        portable.tasks = rebuilt
            .chunks
            .iter()
            .map(|chunk| super::summary::MaterialTask {
                chunk_key: chunk.stable_key.clone(),
                chapter_key: chunk.chapter_key.clone(),
                ..Default::default()
            })
            .collect();
    }
    // Source ids are assigned by the caller after the file metadata is stored.
    portable
}

#[derive(Clone, Debug)]
pub struct RelocationReport {
    pub document: Aascript,
    pub remapped_evidence: usize,
    pub failed_evidence: usize,
    pub affected_scenes: Vec<String>,
    pub remapped_scenes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct EvidenceKey {
    source_id: String,
    start: u64,
    end: u64,
    excerpt: String,
}

/// Relocate all persisted EvidenceRef-like objects against a verified new
/// generation. Only a unique exact excerpt in the same stable chapter is
/// accepted. Failed references are retained for review and marked
/// `sourceStale`, never silently treated as current evidence.
pub fn relocate_persisted_evidence(
    document: &Aascript,
    context: &IndexedContext,
) -> Result<RelocationReport, String> {
    let mut value = serde_json::to_value(document)
        .map_err(|error| format!("无法序列化证据引用：{error}"))?;
    let mut cache = HashMap::<EvidenceKey, Option<(u64, u64)>>::new();
    let mut failed = BTreeSet::new();
    let mut remapped = 0usize;
    rewrite_evidence(&mut value, &mut |map| {
        let Some(source_id) = map.get("sourceId").and_then(V::as_str).map(str::to_owned) else {
            return false;
        };
        let Some(start) = map.get("start").and_then(V::as_u64) else {
            return false;
        };
        let Some(end) = map.get("end").and_then(V::as_u64) else {
            return false;
        };
        let Some(excerpt) = map.get("excerpt").and_then(V::as_str).map(str::to_owned) else {
            return false;
        };
        let key = EvidenceKey {
            source_id: source_id.clone(),
            start,
            end,
            excerpt: excerpt.clone(),
        };
        let located = cache.entry(key.clone()).or_insert_with(|| {
            context
                .relocate_excerpt(&key.source_id, key.start, key.end, &key.excerpt)
        });
        let resolved = *located;
        match resolved {
            Some((new_start, new_end)) => {
                if (new_start, new_end) != (start, end) {
                    map.insert("start".into(), V::from(new_start));
                    map.insert("end".into(), V::from(new_end));
                    remapped += 1;
                }
                map.remove("sourceStale");
                true
            }
            None => {
                failed.insert(key);
                // EvidenceRef and SourceEvidence carry a flattened extension
                // map and can record the review flag. Strict model-contract
                // EvidenceDraft copies (e.g. outlineRelations) have
                // deny_unknown_fields, so never inject a new key there.
                if map.contains_key("evidenceId") || map.contains_key("origin") {
                    map.insert("sourceStale".into(), V::Bool(true));
                }
                true
            }
        }
    });
    let next = document_from_value(value)?;
    let by_id = document
        .sources
        .evidence
        .iter()
        .map(|evidence| {
            (
                evidence.id.clone(),
                EvidenceKey {
                    source_id: evidence.source_id.clone(),
                    start: evidence.start,
                    end: evidence.end,
                    excerpt: evidence.excerpt.clone(),
                },
            )
        })
        .collect::<HashMap<_, _>>();
    let mut affected = Vec::new();
    let mut remapped_scenes = Vec::new();
    for scene in &next.scenes {
        let mut referenced_ids = BTreeSet::new();
        let mut direct_evidence = Vec::<EvidenceKey>::new();
        collect_refs(&serde_json::to_value(scene).unwrap_or(V::Null), &mut referenced_ids, &mut direct_evidence);
        for event_id in &scene.plan.event_ids {
            if let Some(event) = next.plot.events.iter().find(|event| &event.id == event_id) {
                collect_refs(&serde_json::to_value(event).unwrap_or(V::Null), &mut referenced_ids, &mut direct_evidence);
            }
        }
        for thread_id in &scene.plan.thread_ids {
            if let Some(thread) = next.plot.threads.iter().find(|thread| &thread.id == thread_id) {
                collect_refs(&serde_json::to_value(thread).unwrap_or(V::Null), &mut referenced_ids, &mut direct_evidence);
            }
        }
        let mut scene_failed = direct_evidence.iter().any(|key| failed.contains(key));
        let mut scene_moved = direct_evidence.iter().any(|key| {
            cache
                .get(key)
                .is_some_and(|value| value.is_some_and(|(a, b)| (a, b) != (key.start, key.end)))
        });
        for id in referenced_ids {
            if let Some(key) = by_id.get(&id) {
                if failed.contains(key) {
                    scene_failed = true;
                } else if cache
                    .get(key)
                    .is_some_and(|value| value.is_some_and(|(a, b)| (a, b) != (key.start, key.end)))
                {
                    scene_moved = true;
                }
            }
        }
        if scene_failed {
            affected.push(scene.id.clone());
        } else if scene_moved {
            remapped_scenes.push(scene.id.clone());
        }
    }
    Ok(RelocationReport {
        document: next,
        remapped_evidence: remapped,
        failed_evidence: failed.len(),
        affected_scenes: affected,
        remapped_scenes,
    })
}

fn document_from_value(value: V) -> Result<Aascript, String> {
    let mut map = value
        .as_object()
        .cloned()
        .ok_or_else(|| "重建来源引用后的文档不是对象".to_owned())?;
    fn take<T: serde::de::DeserializeOwned>(map: &mut serde_json::Map<String, V>, key: &str) -> Result<T, String> {
        let value = map
            .remove(key)
            .ok_or_else(|| format!("重建来源引用后缺少字段 {key}"))?;
        serde_json::from_value(value).map_err(|error| format!("重建来源引用后 {key} 反序列化失败：{error}"))
    }
    Ok(Aascript {
        script: take(&mut map, "script")?,
        bible: take(&mut map, "bible")?,
        entities: take(&mut map, "entities")?,
        relations: take(&mut map, "relations")?,
        plot: take(&mut map, "plot")?,
        ledger: take(&mut map, "ledger")?,
        sources: take(&mut map, "sources")?,
        references: take(&mut map, "references")?,
        scenes: take(&mut map, "scenes")?,
    })
}

fn collect_refs(value: &V, ids: &mut BTreeSet<String>, direct: &mut Vec<EvidenceKey>) {
    match value {
        V::Object(map) => {
            if let Some(id) = map.get("evidenceId").and_then(V::as_str) {
                ids.insert(id.to_owned());
            }
            if let Some(array) = map.get("sourceRefs").and_then(V::as_array) {
                for id in array.iter().filter_map(V::as_str) {
                    ids.insert(id.to_owned());
                }
            }
            if let (Some(source_id), Some(start), Some(end), Some(excerpt)) = (
                map.get("sourceId").and_then(V::as_str),
                map.get("start").and_then(V::as_u64),
                map.get("end").and_then(V::as_u64),
                map.get("excerpt").and_then(V::as_str),
            ) {
                direct.push(EvidenceKey {
                    source_id: source_id.to_owned(),
                    start,
                    end,
                    excerpt: excerpt.to_owned(),
                });
            }
            for child in map.values() {
                collect_refs(child, ids, direct);
            }
        }
        V::Array(items) => {
            for child in items {
                collect_refs(child, ids, direct);
            }
        }
        _ => {}
    }
}

fn rewrite_evidence(value: &mut V, visit: &mut impl FnMut(&mut serde_json::Map<String, V>) -> bool) {
    match value {
        V::Object(map) => {
            let is_evidence = map.contains_key("sourceId")
                && map.contains_key("start")
                && map.contains_key("end")
                && map.contains_key("excerpt");
            if is_evidence {
                visit(map);
                return;
            }
            for child in map.values_mut() {
                rewrite_evidence(child, visit);
            }
        }
        V::Array(items) => {
            for child in items {
                rewrite_evidence(child, visit);
            }
        }
        _ => {}
    }
}

/// Count how many cards are attached to unchanged content hashes. Used for the
/// "reused chapters" progress metric before any model call is attempted.
pub fn reusable_card_count(old: &PortableIndex, new: &PortableIndex) -> usize {
    let new_keys = new
        .chapters
        .iter()
        .filter(|chapter| chapter.change == ChapterChange::Unchanged)
        .map(|chapter| chapter.key.as_str())
        .collect::<HashSet<_>>();
    old.cards
        .iter()
        .filter(|card| new_keys.contains(card.chapter_key.as_str()))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source_index::{chapter::build, normalize::normalize_bytes};

    #[test]
    fn preface_insert_preserves_chapter_keys_and_changed_body_keeps_title_identity() {
        let old_src = "第一章 初见\n林夏看见玉佩。\n第二章 夜雨\n门外有人。\n";
        let old_norm = normalize_bytes(old_src.as_bytes()).unwrap();
        let old_built = build(&old_norm, 1200);
        let old_portable = reconcile(&old_norm, &old_built, None);
        let first_old = old_portable.chapters[0].key.clone();
        let second_old = old_portable.chapters[1].key.clone();
        let new_src = "前言\n这只是新增的一小段。\n第一章 初见\n林夏看见玉佩。\n第二章 夜雨\n门外的人敲了三下。\n";
        let new_norm = normalize_bytes(new_src.as_bytes()).unwrap();
        let new_built = build(&new_norm, 1200);
        let old_index = PortableIndex { chapters: old_portable.chapters.clone(), ..Default::default() };
        let next = reconcile(&new_norm, &new_built, Some(&old_index));
        assert_eq!(next.chapters[1].key, first_old);
        assert_eq!(next.chapters[2].key, second_old);
        assert_eq!(next.chapters[1].change, ChapterChange::Unchanged);
        assert_eq!(next.chapters[2].change, ChapterChange::ContentChanged);
        assert_eq!(next.chapters[0].change, ChapterChange::Added);
        assert_eq!(next.stats.added, 1);
        assert_eq!(next.stats.modified, 1);
        assert_eq!(next.stats.unchanged, 1);
    }

    fn rebuild(old_text: &str, new_text: &str) -> (BuiltPortable, BuiltPortable, PortableIndex, PortableIndex) {
        let old_norm = normalize_bytes(old_text.as_bytes()).unwrap();
        let old_built = build(&old_norm, 1200);
        let old_rebuilt = reconcile(&old_norm, &old_built, None);
        let old_portable = PortableIndex {
            chapters: old_rebuilt.chapters.clone(),
            tasks: old_rebuilt.chunks.iter().map(|chunk| super::super::summary::MaterialTask {
                chunk_key: chunk.stable_key.clone(),
                chapter_key: chunk.chapter_key.clone(),
                ..Default::default()
            }).collect(),
            ..Default::default()
        };
        let new_norm = normalize_bytes(new_text.as_bytes()).unwrap();
        let new_built = build(&new_norm, 1200);
        let new_rebuilt = reconcile(&new_norm, &new_built, Some(&old_portable));
        let new_portable = PortableIndex { chapters: new_rebuilt.chapters.clone(), ..Default::default() };
        (old_rebuilt, new_rebuilt, old_portable, new_portable)
    }

    #[test]
    fn delete_move_and_rename_are_reconciled_without_blind_mutation() {
        let old = "第一章 甲\n甲章正文。\n第二章 乙\n乙章正文。\n第三章 丙\n丙章正文。\n";
        let (old_r, deleted, _, _) = rebuild(old, "第一章 甲\n甲章正文。\n第三章 丙\n丙章正文。\n");
        assert_eq!(deleted.stats.removed_keys, vec![old_r.chapters[1].key.clone()]);
        assert_eq!(deleted.chapters[1].key, old_r.chapters[2].key);
        assert_eq!(deleted.chapters[1].change, ChapterChange::Unchanged);

        let moved = "第三章 丙\n丙章正文。\n第一章 甲\n甲章正文。\n第二章 乙\n乙章正文。\n";
        let (_, reordered, _, _) = rebuild(old, moved);
        for old_chapter in &old_r.chapters {
            let new_chapter = reordered.chapters.iter().find(|chapter| chapter.key == old_chapter.key).unwrap();
            assert_eq!(new_chapter.content_hash, old_chapter.content_hash);
            assert_eq!(new_chapter.change, ChapterChange::Unchanged);
        }

        let renamed = "第一章 甲（新标题）\n甲章正文。\n第二章 乙\n乙章正文。\n第三章 丙\n丙章正文。\n";
        let (old_r2, renamed_r, _, _) = rebuild(old, renamed);
        assert_eq!(renamed_r.chapters[0].key, old_r2.chapters[0].key);
        assert_eq!(renamed_r.chapters[0].change, ChapterChange::RenamedOrMoved);
        assert_eq!(renamed_r.stats.modified, 1);
    }

    #[test]
    fn duplicate_title_or_duplicate_body_is_marked_needs_review_not_reused_blindly() {
        let old = "番外 雨夜\n重复正文。\n番外 雨夜\n重复正文。\n";
        let (old_r, new_r, old_portable, new_portable) = rebuild(old, old);
        assert_eq!(old_r.stats.ambiguous, 2);
        assert!(old_r.chapters.iter().all(|chapter| chapter.needs_review));
        assert_ne!(old_r.chapters[0].key, old_r.chapters[1].key);
        // Rebuilding the same ambiguous source cannot pick one of the duplicate
        // old slots as a unique match.
        assert_eq!(new_r.stats.ambiguous, 2);
        assert!(new_r.chapters.iter().all(|chapter| chapter.needs_review));
        assert_eq!(old_portable.chapters.len(), new_portable.chapters.len());
    }

    #[test]
    fn duplicate_paragraph_chunks_get_distinct_stable_keys() {
        let line = format!("{}\n", "甲".repeat(20));
        let repeated = format!("第一章 重复段落\n{}", line.repeat(4));
        let norm = normalize_bytes(repeated.as_bytes()).unwrap();
        // Tiny chunks make each identical line its own identical text chunk.
        let built_small = build(&norm, 32);
        let rebuilt_small = reconcile(&norm, &built_small, None);
        assert!(rebuilt_small.chunks.len() >= 3);
        assert!(rebuilt_small.chunks.iter().any(|chunk| chunk.content_hash == rebuilt_small.chunks[0].content_hash && chunk.id != rebuilt_small.chunks[0].id));
        let mut keys = rebuilt_small.chunks.iter().map(|chunk| chunk.stable_key.clone()).collect::<Vec<_>>();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), rebuilt_small.chunks.len());
    }
}
