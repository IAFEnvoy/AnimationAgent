//! Structural and referential validation for a screenplay package.
//!
//! This module deliberately does not open external source files. Missing or
//! changed source files degrade evidence lookup in a later workflow stage; they
//! do not make an otherwise valid design document unreadable.
use crate::document::{Aascript, FORMAT, VERSION};
use crate::artifact::*;
use anyhow::{Result, bail, ensure};
use std::collections::{HashMap, HashSet};

pub fn validate(document: &Aascript) -> Result<()> {
    ensure!(
        document.script.format == FORMAT,
        "不是 AnimationAgentScript 剧本文件"
    );
    ensure!(
        document.script.version == VERSION,
        "不支持的剧本格式版本 {}，当前支持 {}",
        document.script.version,
        VERSION
    );
    ensure!(
        !document.script.script.id.trim().is_empty(),
        "文档缺少稳定 ID"
    );
    let mut global_ids = HashSet::new();
    let mut insert_id = |kind: &str, id: &str| -> Result<()> {
        ensure!(!id.trim().is_empty(), "{kind}缺少 ID");
        ensure!(global_ids.insert(id.to_owned()), "{kind} ID 重复：{id}");
        Ok(())
    };

    insert_id("文档", &document.script.script.id)?;
    let mut episode_ids = HashSet::new();
    let mut episode_numbers = HashSet::new();
    for episode in &document.script.script.episodes {
        insert_id("分集", &episode.id)?;
        ensure!(episode.number > 0, "分集 {} 的集数无效", episode.id);
        ensure!(
            episode_numbers.insert(episode.number),
            "分集集数重复：{}",
            episode.number
        );
        ensure!(
            episode_ids.insert(episode.id.clone()),
            "分集 ID 重复：{}",
            episode.id
        );
    }

    let mut entity_ids = HashSet::new();
    let mut character_ids = HashSet::new();
    let mut location_ids = HashSet::new();
    let mut fact_ids = HashSet::new();
    for character in &document.entities.characters {
        insert_id("人物", &character.id)?;
        ensure!(
            entity_ids.insert(character.id.clone()),
            "实体 ID 重复：{}",
            character.id
        );
        ensure!(
            character_ids.insert(character.id.clone()),
            "人物 ID 重复：{}",
            character.id
        );
        for fact in &character.facts {
            validate_fact(fact, &mut fact_ids)?;
        }
    }
    for location in &document.entities.locations {
        insert_id("地点", &location.id)?;
        ensure!(
            entity_ids.insert(location.id.clone()),
            "实体 ID 重复：{}",
            location.id
        );
        ensure!(
            location_ids.insert(location.id.clone()),
            "地点 ID 重复：{}",
            location.id
        );
        for fact in &location.facts {
            validate_fact(fact, &mut fact_ids)?;
        }
    }
    for organization in &document.entities.organizations {
        insert_id("组织", &organization.id)?;
        ensure!(
            entity_ids.insert(organization.id.clone()),
            "实体 ID 重复：{}",
            organization.id
        );
        for fact in &organization.facts {
            validate_fact(fact, &mut fact_ids)?;
        }
    }
    for prop in &document.entities.props {
        insert_id("道具", &prop.id)?;
        ensure!(
            entity_ids.insert(prop.id.clone()),
            "实体 ID 重复：{}",
            prop.id
        );
        for fact in &prop.facts {
            validate_fact(fact, &mut fact_ids)?;
        }
    }

    let mut source_ids = HashSet::new();
    let mut evidence_ids = HashSet::new();
    for material in &document.sources.materials {
        insert_id("来源材料", &material.id)?;
        ensure!(
            source_ids.insert(material.id.clone()),
            "来源材料 ID 重复：{}",
            material.id
        );
        if let Some(text) = &material.content
            && let Some(count) = material.char_count
            && count != text.chars().count() as u64
        {
            bail!("来源材料 {} 的字符数与内容不一致", material.id);
        }
        let synthetic_description = document.header().input.kind == InputKind::Description
            && material.id == "src_brief"
            && material.external_reference.is_none()
            && !document.header().input.brief.trim().is_empty()
            && material.char_count == Some(document.header().input.brief.chars().count() as u64);
        ensure!(
            material.content.is_some() || material.external_reference.is_some() || synthetic_description,
            "来源材料 {} 缺少内容或外部文件引用",
            material.id
        );
        if let Some(reference) = &material.external_reference {
            ensure!(
                document.references.files.iter().any(|f| &f.id == reference),
                "来源材料 {} 引用了不存在的外部文件",
                material.id
            );
        }
    }
    for evidence in &document.sources.evidence {
        insert_id("来源证据", &evidence.id)?;
        ensure!(
            evidence_ids.insert(evidence.id.clone()),
            "来源证据 ID 重复：{}",
            evidence.id
        );
        ensure!(
            source_ids.contains(&evidence.source_id),
            "来源证据 {} 引用了不存在的来源材料",
            evidence.id
        );
    }
    for card in &document.sources.cards {
        insert_id("来源卡", &card.id)?;
        ensure!(
            source_ids.contains(&card.source_id),
            "来源卡 {} 引用了不存在的来源材料",
            card.id
        );
    }

    let mut reference_ids = HashSet::new();
    for reference in &document.references.files {
        insert_id("外部文件引用", &reference.id)?;
        ensure!(
            reference_ids.insert(reference.id.clone()),
            "外部文件引用 ID 重复：{}",
            reference.id
        );
        ensure!(
            !reference.path.trim().is_empty() && !reference.path.contains('\0'),
            "外部文件引用 {} 的路径无效",
            reference.id
        );
        validate_sha256(&reference.sha256, &reference.id)?;
    }

    let mut event_ids = HashSet::new();
    for event in &document.plot.events {
        insert_id("事件", &event.id)?;
        ensure!(
            event_ids.insert(event.id.clone()),
            "事件 ID 重复：{}",
            event.id
        );
        for participant in &event.participants {
            ensure!(
                entity_ids.contains(participant),
                "事件 {} 引用了不存在的人物或实体：{participant}",
                event.id
            );
        }
    }
    let mut thread_ids = HashSet::new();
    for thread in &document.plot.threads {
        insert_id("剧情线程", &thread.id)?;
        ensure!(
            thread_ids.insert(thread.id.clone()),
            "剧情线程 ID 重复：{}",
            thread.id
        );
        for event in &thread.related_events {
            ensure!(
                event_ids.contains(event),
                "剧情线程 {} 引用了不存在的事件：{event}",
                thread.id
            );
        }
    }

    let mut relation_ids = HashSet::new();
    for relation in &document.relations.relations {
        insert_id("关系", &relation.id)?;
        ensure!(
            relation_ids.insert(relation.id.clone()),
            "关系 ID 重复：{}",
            relation.id
        );
    }

    let mut scene_ids = HashSet::new();
    for scene in &document.scenes {
        insert_id("场次", &scene.id)?;
        ensure!(
            scene_ids.insert(scene.id.clone()),
            "场次 ID 重复：{}",
            scene.id
        );
        ensure!(
            episode_ids.contains(&scene.episode_id),
            "场次 {} 引用了不存在的分集：{}",
            scene.id,
            scene.episode_id
        );
        ensure!(scene.order > 0, "场次 {} 的顺序无效", scene.id);
        if scene.status.is_accepted() {
            ensure!(
                scene.accepted.is_some(),
                "场次 {} 标记为已采纳，但没有已采纳正文",
                scene.id
            );
        }
    }

    // The ordered episode index must describe the scene records exactly.
    let scene_by_id = document
        .scenes
        .iter()
        .map(|scene| (scene.id.as_str(), scene))
        .collect::<HashMap<_, _>>();
    let mut index_ids = HashSet::new();
    // The episode summaries are the ordered view of the authoritative scene
    // records. Every summary must match its scene and every scene must appear.
    for episode in &document.script.script.episodes {
        let mut orders = Vec::with_capacity(episode.scenes.len());
        for summary in &episode.scenes {
            ensure!(
                index_ids.insert(summary.id.clone()),
                "场景索引重复：{}",
                summary.id
            );
            let Some(scene) = scene_by_id.get(summary.id.as_str()) else {
                bail!("场景索引引用了不存在的场次：{}", summary.id);
            };
            ensure!(
                scene.episode_id == episode.id,
                "场次 {} 的分集与场景索引不一致",
                scene.id
            );
            ensure!(
                scene.order == summary.order
                    && scene.title == summary.title
                    && scene.status == summary.status,
                "场景索引与场次 {} 的内容不一致",
                scene.id
            );
            orders.push(summary.order);
        }
        let mut sorted = orders.clone();
        sorted.sort_unstable();
        ensure!(
            sorted.iter().enumerate().all(|(i, order)| *order as usize == i + 1),
            "分集 {} 的场次顺序不连续",
            episode.id
        );
        ensure!(
            orders.windows(2).all(|pair| pair[0] < pair[1]),
            "分集 {} 的场次索引顺序未排序",
            episode.id
        );
    }
    ensure!(
        index_ids.len() == document.scenes.len(),
        "场景索引与场次文件数量不一致"
    );
    for scene in &document.scenes {
        ensure!(
            index_ids.contains(&scene.id),
            "场次 {} 未出现在分集索引中",
            scene.id
        );
    }

    for episode in &document.script.script.episodes {
        let mut orders = document
            .scenes
            .iter()
            .filter(|scene| scene.episode_id == episode.id)
            .map(|scene| scene.order)
            .collect::<Vec<_>>();
        orders.sort_unstable();
        ensure!(
            orders.iter().enumerate().all(|(i, order)| *order as usize == i + 1),
            "分集 {} 的实际场次顺序不连续",
            episode.id
        );
    }

    // Input additions and refs.
    for reference in &document.script.script.input.source_refs {
        ensure!(
            source_ids.contains(reference),
            "输入引用了不存在的来源材料：{reference}"
        );
    }
    ensure!(
        document.script.script.input.kind != InputKind::Novel
            || !document.script.script.input.source_refs.is_empty(),
        "小说输入必须绑定至少一个来源材料"
    );

    let mut constraints = HashSet::new();
    for constraint in &document.script.script.input.constraints {
        insert_id("创作约束", &constraint.id)?;
        ensure!(
            constraints.insert(constraint.id.clone()),
            "创作约束 ID 重复：{}",
            constraint.id
        );
    }
    let mut world_rules = HashSet::new();
    for rule in &document.bible.world_rules {
        insert_id("世界规则", &rule.id)?;
        ensure!(
            world_rules.insert(rule.id.clone()),
            "世界规则 ID 重复：{}",
            rule.id
        );
    }
    let mut style_rules = HashSet::new();
    for rule in &document.bible.style.rules {
        insert_id("风格规则", &rule.id)?;
        ensure!(
            style_rules.insert(rule.id.clone()),
            "风格规则 ID 重复：{}",
            rule.id
        );
    }

    for fact in entity_facts(document) {
        for evidence in &fact.evidence {
            validate_evidence(evidence, &source_ids, &evidence_ids, &fact.id)?;
        }
    }

    for scene in &document.scenes {
        validate_scene_plan(
            scene,
            &character_ids,
            &location_ids,
            &source_ids,
            &evidence_ids,
            &event_ids,
        )?;
        if let Some(draft) = &scene.draft {
            validate_script_draft(
                scene,
                draft,
                "草稿",
                &character_ids,
                &source_ids,
                &evidence_ids,
                &event_ids,
            )?;
        }
        if let Some(accepted) = &scene.accepted {
            validate_script_draft(
                scene,
                accepted,
                "已采纳正文",
                &character_ids,
                &source_ids,
                &evidence_ids,
                &event_ids,
            )?;
        }
        for issue in &scene.audit.issues {
            ensure!(
                !issue.id.trim().is_empty(),
                "场次 {} 的审校问题缺少 ID",
                scene.id
            );
            if let Some(block) = &issue.block_key {
                ensure!(
                    scene
                        .draft
                        .as_ref()
                        .is_some_and(|d| d.blocks.iter().any(|b| &b.key == block))
                        || scene
                            .accepted
                            .as_ref()
                            .is_some_and(|d| d.blocks.iter().any(|b| &b.key == block)),
                    "场次 {} 的审校问题引用了不存在的剧本块：{block}",
                    scene.id
                );
            }
            if let Some(beat) = &issue.beat_id {
                ensure!(
                    scene.plan.beats.iter().any(|b| &b.id == beat),
                    "场次 {} 的审校问题引用了不存在的节拍：{beat}",
                    scene.id
                );
            }
        }
    }

    validate_relations(document, &entity_ids, &scene_ids, &source_ids, &evidence_ids)?;
    validate_plot(
        document,
        &entity_ids,
        &scene_ids,
        &source_ids,
        &evidence_ids,
        &event_ids,
    )?;
    validate_sources(document, &source_ids, &character_ids, &event_ids, &thread_ids)?;
    validate_ledger(
        document,
        &character_ids,
        &scene_ids,
        &source_ids,
        &evidence_ids,
    )?;
    validate_all_evidence_ranges(document)?;
    Ok(())
}

fn validate_all_evidence_ranges(document: &Aascript) -> Result<()> {
    let materials = document
        .sources
        .materials
        .iter()
        .map(|material| (material.id.as_str(), material))
        .collect::<HashMap<_, _>>();
    let evidence_sources = document
        .sources
        .evidence
        .iter()
        .map(|evidence| (evidence.id.as_str(), evidence.source_id.as_str()))
        .collect::<HashMap<_, _>>();
    let check = |evidence: &EvidenceRef, owner: &str| -> Result<()> {
        let stale = evidence
            .extra
            .get("sourceStale")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        if !stale {
            validate_material_range(
                evidence.source_id.as_str(),
                &materials,
                evidence.start,
                evidence.end,
                owner,
            )?;
        }
        if let Some(id) = &evidence.evidence_id {
            ensure!(
                evidence_sources.get(id.as_str()) == Some(&evidence.source_id.as_str()),
                "{owner} 的来源证据 {id} 与来源材料不一致"
            );
        }
        Ok(())
    };
    for fact in entity_facts(document) {
        for evidence in &fact.evidence {
            check(evidence, &fact.id)?;
        }
    }
    for relation in &document.relations.relations {
        for evidence in &relation.evidence {
            check(evidence, &relation.id)?;
        }
    }
    for event in &document.plot.events {
        for evidence in &event.evidence {
            check(evidence, &event.id)?;
        }
    }
    for thread in &document.plot.threads {
        for evidence in &thread.evidence {
            check(evidence, &thread.id)?;
        }
    }
    for entry in &document.ledger.entries {
        for evidence in &entry.evidence {
            check(evidence, &entry.id)?;
        }
    }
    Ok(())
}

fn entity_facts(document: &Aascript) -> impl Iterator<Item = &Fact> {
    document
        .entities
        .characters
        .iter()
        .flat_map(|entity| entity.facts.iter())
        .chain(
            document
                .entities
                .locations
                .iter()
                .flat_map(|entity| entity.facts.iter()),
        )
        .chain(
            document
                .entities
                .organizations
                .iter()
                .flat_map(|entity| entity.facts.iter()),
        )
        .chain(
            document
                .entities
                .props
                .iter()
                .flat_map(|entity| entity.facts.iter()),
        )
}

fn validate_fact(fact: &Fact, ids: &mut HashSet<String>) -> Result<()> {
    ensure!(!fact.id.trim().is_empty(), "事实缺少 ID");
    ensure!(ids.insert(fact.id.clone()), "事实 ID 重复：{}", fact.id);
    if fact.origin == FactOrigin::Source {
        ensure!(
            !fact.evidence.is_empty(),
            "来源事实 {} 缺少来源证据",
            fact.id
        );
    }
    Ok(())
}

fn validate_sha256(value: &str, owner: &str) -> Result<()> {
    ensure!(
        value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()),
        "外部文件引用 {owner} 的 SHA-256 无效"
    );
    Ok(())
}

fn validate_evidence(
    evidence: &EvidenceRef,
    source_ids: &HashSet<String>,
    evidence_ids: &HashSet<String>,
    context: &str,
) -> Result<()> {
    ensure!(
        source_ids.contains(&evidence.source_id),
        "{context} 引用了不存在的来源材料：{}",
        evidence.source_id
    );
    ensure!(
        evidence.start <= evidence.end,
        "{context} 的来源偏移范围无效"
    );
    if let Some(id) = &evidence.evidence_id {
        ensure!(
            evidence_ids.contains(id),
            "{context} 引用了不存在的来源证据：{id}"
        );
    }
    Ok(())
}

fn validate_scene_plan(
    scene: &Scene,
    characters: &HashSet<String>,
    locations: &HashSet<String>,
    sources: &HashSet<String>,
    evidence_ids: &HashSet<String>,
    event_ids: &HashSet<String>,
) -> Result<()> {
    ensure!(
        scene.plan.revision > 0,
        "场次 {} 的规划版本无效",
        scene.id
    );
    for cast in &scene.plan.cast {
        ensure!(
            characters.contains(cast),
            "场次 {} 的出场人物不存在：{cast}",
            scene.id
        );
    }
    if let Some(location) = &scene.plan.location_id {
        ensure!(
            locations.contains(location),
            "场次 {} 的地点不存在：{location}",
            scene.id
        );
    }
    for state in [&scene.plan.entry_state, &scene.plan.exit_state] {
        for character in state.keys() {
            ensure!(
                characters.contains(character),
                "场次 {} 的状态引用了不存在的人物：{character}",
                scene.id
            );
        }
    }
    for source in &scene.plan.source_refs {
        ensure!(
            sources.contains(source) || evidence_ids.contains(source),
            "场次 {} 引用了不存在的来源材料：{source}",
            scene.id
        );
    }
    let mut beat_ids = HashSet::new();
    for beat in &scene.plan.beats {
        ensure!(!beat.id.trim().is_empty(), "场次 {} 的节拍缺少 ID", scene.id);
        ensure!(
            beat_ids.insert(beat.id.clone()),
            "场次 {} 的节拍 ID 重复：{}",
            scene.id,
            beat.id
        );
        for person in &beat.who {
            ensure!(
                characters.contains(person),
                "场次 {} 的节拍引用了不存在的人物：{person}",
                scene.id
            );
        }
        for reference in &beat.source_refs {
            ensure!(
                sources.contains(reference)
                    || evidence_ids.contains(reference)
                    || event_ids.contains(reference),
                "场次 {} 的节拍引用了不存在的来源或事件：{reference}",
                scene.id
            );
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn validate_script_draft(
    scene: &Scene,
    draft: &ScriptDraft,
    label: &str,
    characters: &HashSet<String>,
    source_ids: &HashSet<String>,
    evidence_ids: &HashSet<String>,
    event_ids: &HashSet<String>,
) -> Result<()> {
    ensure!(
        draft.revision > 0,
        "场次 {} 的{label}版本无效",
        scene.id
    );
    let mut keys = HashSet::new();
    for block in &draft.blocks {
        ensure!(
            !block.key.trim().is_empty(),
            "场次 {} 的{label}剧本块缺少键",
            scene.id
        );
        ensure!(
            keys.insert(block.key.clone()),
            "场次 {} 的{label}剧本块键重复：{}",
            scene.id,
            block.key
        );
        if block.kind != BlockKind::Dialogue {
            ensure!(
                block.speaker.is_none(),
                "场次 {} 的{}剧本块 {} 不是对白，却指定了说话人",
                scene.id,
                label,
                block.key
            );
        }
        if let Some(speaker) = &block.speaker {
            ensure!(
                characters.contains(speaker),
                "场次 {} 的{label}对白引用了不存在的人物：{speaker}",
                scene.id
            );
        }
        if let Some(beat) = &block.beat {
            ensure!(
                scene.plan.beats.iter().any(|b| &b.id == beat),
                "场次 {} 的{label}剧本块引用了不存在的节拍：{beat}",
                scene.id
            );
        }
        for reference in &block.source_refs {
            ensure!(
                source_ids.contains(reference)
                    || evidence_ids.contains(reference)
                    || event_ids.contains(reference),
                "场次 {} 的{label}剧本块引用了不存在的来源或事件：{reference}",
                scene.id
            );
        }
    }
    Ok(())
}

fn validate_relations(
    document: &Aascript,
    entities: &HashSet<String>,
    scenes: &HashSet<String>,
    source_ids: &HashSet<String>,
    evidence_ids: &HashSet<String>,
) -> Result<()> {
    for relation in &document.relations.relations {
        ensure!(
            entities.contains(&relation.from),
            "关系 {} 的起点不存在：{}",
            relation.id,
            relation.from
        );
        ensure!(
            entities.contains(&relation.to),
            "关系 {} 的终点不存在：{}",
            relation.id,
            relation.to
        );
        ensure!(
            !relation.valid_from.trim().is_empty(),
            "关系 {} 缺少起始场次",
            relation.id
        );
        ensure!(
            scenes.contains(&relation.valid_from),
            "关系 {} 的起始场次不存在：{}",
            relation.id,
            relation.valid_from
        );
        if let Some(until) = &relation.valid_until {
            ensure!(
                scenes.contains(until),
                "关系 {} 的结束场次不存在：{until}",
                relation.id
            );
            ensure!(
                until != &relation.valid_from,
                "关系 {} 的有效区间为空",
                relation.id
            );
        }
        for evidence in &relation.evidence {
            validate_evidence(evidence, source_ids, evidence_ids, &relation.id)?;
        }
    }
    Ok(())
}

fn validate_plot(
    document: &Aascript,
    entities: &HashSet<String>,
    scenes: &HashSet<String>,
    source_ids: &HashSet<String>,
    evidence_ids: &HashSet<String>,
    event_ids: &HashSet<String>,
) -> Result<()> {
    for event in &document.plot.events {
        if let Some(scene) = &event.scene_id {
            ensure!(
                scenes.contains(scene),
                "事件 {} 引用了不存在的场次：{scene}",
                event.id
            );
        }
        for cause in &event.causes {
            ensure!(
                event_ids.contains(cause),
                "事件 {} 引用了不存在的前因事件：{cause}",
                event.id
            );
        }
        for effect in &event.effects {
            ensure!(
                event_ids.contains(effect),
                "事件 {} 引用了不存在的后果事件：{effect}",
                event.id
            );
        }
        if let Some(target) = &event.merge_target {
            ensure!(
                event_ids.contains(target) && target != &event.id,
                "事件 {} 的合并目标无效：{target}",
                event.id
            );
        }
        if event.status == EventStatus::Merged {
            ensure!(
                event.merge_target.is_some(),
                "事件 {} 标记为合并，却缺少合并目标",
                event.id
            );
        }
        for reference in &event.source_refs {
            ensure!(
                source_ids.contains(reference)
                    || evidence_ids.contains(reference)
                    || event_ids.contains(reference),
                "事件 {} 引用了不存在的来源或事件：{reference}",
                event.id
            );
        }
        for evidence in &event.evidence {
            validate_evidence(evidence, source_ids, evidence_ids, &event.id)?;
        }
        ensure!(
            event.origin != FactOrigin::Source
                || !event.evidence.is_empty()
                || !event.source_refs.is_empty(),
            "来源事件 {} 缺少来源证据",
            event.id
        );
    }
    for thread in &document.plot.threads {
        for scene in [
            thread.setup_scene.as_ref(),
            thread.due_scene.as_ref(),
            thread.payoff_scene.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            ensure!(
                scenes.contains(scene),
                "剧情线程 {} 引用了不存在的场次：{scene}",
                thread.id
            );
        }
        for evidence in &thread.evidence {
            validate_evidence(evidence, source_ids, evidence_ids, &thread.id)?;
        }
    }
    for card in &document.sources.cards {
        for character in &card.characters {
            ensure!(
                entities.contains(character),
                "来源卡 {} 引用了不存在的人物：{character}",
                card.id
            );
        }
        for event in &card.events {
            ensure!(
                event_ids.contains(event),
                "来源卡 {} 引用了不存在的事件：{event}",
                card.id
            );
        }
    }
    Ok(())
}

fn validate_sources(
    document: &Aascript,
    sources: &HashSet<String>,
    characters: &HashSet<String>,
    event_ids: &HashSet<String>,
    thread_ids: &HashSet<String>,
) -> Result<()> {
    let materials = document
        .sources
        .materials
        .iter()
        .map(|material| (material.id.as_str(), material))
        .collect::<HashMap<_, _>>();
    for card in &document.sources.cards {
        ensure!(
            sources.contains(&card.source_id),
            "来源卡 {} 引用了不存在的来源材料",
            card.id
        );
        ensure!(card.start <= card.end, "来源卡 {} 的偏移范围无效", card.id);
        validate_material_range(card.source_id.as_str(), &materials, card.start, card.end, &card.id)?;
        for character in &card.characters {
            ensure!(
                characters.contains(character),
                "来源卡 {} 引用了不存在的人物：{character}",
                card.id
            );
        }
        for event in &card.events {
            ensure!(
                event_ids.contains(event),
                "来源卡 {} 引用了不存在的事件：{event}",
                card.id
            );
        }
        for thread in &card.threads {
            ensure!(
                thread_ids.contains(thread),
                "来源卡 {} 引用了不存在的剧情线程：{thread}",
                card.id
            );
        }
    }
    for evidence in &document.sources.evidence {
        ensure!(
            evidence.start <= evidence.end,
            "来源证据 {} 的偏移范围无效",
            evidence.id
        );
        let stale = evidence
            .extra
            .get("sourceStale")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        if !stale {
            validate_material_range(
                evidence.source_id.as_str(),
                &materials,
                evidence.start,
                evidence.end,
                &evidence.id,
            )?;
        }
    }
    for material in &document.sources.materials {
        if let Some(reference) = &material.external_reference {
            ensure!(
                document.references.files.iter().any(|f| &f.id == reference),
                "来源材料 {} 引用了不存在的外部文件引用",
                material.id
            );
        }
    }
    Ok(())
}

fn validate_material_range(
    source_id: &str,
    materials: &HashMap<&str, &SourceMaterial>,
    start: u64,
    end: u64,
    owner: &str,
) -> Result<()> {
    let Some(material) = materials.get(source_id) else {
        bail!("{owner} 引用了不存在的来源材料：{source_id}");
    };
    ensure!(start <= end, "{owner} 的偏移范围无效");
    if let Some(text) = &material.content {
        ensure!(
            end <= text.chars().count() as u64,
            "{owner} 的偏移超出来源材料范围"
        );
    }
    if let Some(count) = material.char_count {
        ensure!(
            end <= count,
            "{owner} 的偏移超出来源材料范围"
        );
    }
    Ok(())
}

fn validate_ledger(
    document: &Aascript,
    characters: &HashSet<String>,
    scenes: &HashSet<String>,
    source_ids: &HashSet<String>,
    evidence_ids: &HashSet<String>,
) -> Result<()> {
    ensure!(
        document.ledger.revision == document.script.script.ledger_revision,
        "账本版本与文档记录的版本不一致"
    );
    let mut entry_ids = HashSet::new();
    for entry in &document.ledger.entries {
        ensure!(!entry.id.trim().is_empty(), "账本条目缺少 ID");
        ensure!(
            entry_ids.insert(entry.id.clone()),
            "账本条目 ID 重复：{}",
            entry.id
        );
        ensure!(
            scenes.contains(&entry.scene_id),
            "账本条目引用了不存在的场次：{}",
            entry.scene_id
        );
        let Some(scene) = document.scene(&entry.scene_id) else {
            bail!("账本条目引用了不存在的场次：{}", entry.scene_id);
        };
        ensure!(
            scene.status.is_accepted() && scene.accepted.is_some(),
            "未采纳场次进入连续性账本：{}",
            entry.scene_id
        );
        let accepted_revision = scene
            .accepted
            .as_ref()
            .map(|accepted| accepted.revision)
            .unwrap_or_default();
        ensure!(
            entry.scene_revision == Some(accepted_revision),
            "账本条目 {} 的场次版本与已采纳版本不一致",
            entry.id
        );
        ensure!(
            characters.contains(&entry.character_id),
            "账本条目 {} 引用了不存在的人物：{}",
            entry.id,
            entry.character_id
        );
        for evidence in &entry.evidence {
            validate_evidence(evidence, source_ids, evidence_ids, &entry.id)?;
        }
    }
    Ok(())
}
