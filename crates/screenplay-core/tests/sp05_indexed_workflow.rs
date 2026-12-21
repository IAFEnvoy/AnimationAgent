use anyhow::Result;
use screenplay_core::source_index::chapter::{self, CHUNK_SPEC_VERSION};
use screenplay_core::source_index::dependency::{carry_portable, reconcile};
use screenplay_core::source_index::normalize::{normalize_bytes, short_hash};
use screenplay_core::source_index::retrieval::{
    IndexedContext, RuntimeChapter, ScopedChunk,
};
use screenplay_core::source_index::summary::{
    AdaptationRange, CardCharacter, CardEvent, PortableGroupSummary,
    PortableMaterialCard, MATERIAL_PROMPT_VERSION,
};
use screenplay_core::source_index::DEFAULT_CHUNK_CHARS;
use screenplay_core::workflow::*;
use screenplay_core::*;
use serde_json::{Value as V, json};
use std::sync::Arc;

#[derive(Clone)]
struct Harness {
    document: Aascript,
    sources: WorkflowSources,
    all_chars: usize,
    calls: Vec<WorkflowCall>,
}

fn novel_text() -> String {
    let mut text = String::new();
    for index in 1..=42 {
        text.push_str(&format!("第{index}章 雨夜线索{index}\n"));
        text.push_str(&format!(
            "林夏在第{index}章的旧仓库里检查失踪多年的玉佩，周沉在一旁记录线索。"
        ));
        if index == 42 {
            text.push_str("第四十章独有密语只在结局出现，不应出现在前面的请求。");
        }
        for _ in 0..36 {
            text.push_str("雨声落在窗外，灯火微微摇晃，众人继续寻找真相，并记下每一条线索。");
        }
        text.push_str("\n\n");
    }
    text
}

fn harness() -> Result<Harness> {
    let raw = novel_text();
    let normalized = normalize_bytes(raw.as_bytes()).map_err(anyhow::Error::msg)?;
    let all_chars = normalized.char_count();
    assert!(all_chars > 40_000);
    let built = chapter::build(&normalized, DEFAULT_CHUNK_CHARS);
    let rebuilt = reconcile(&normalized, &built, None);
    let chunks = rebuilt.chunks.clone();
    let mut portable = carry_portable(
        None,
        rebuilt,
        "gen-test-0001",
        CHUNK_SPEC_VERSION,
        DEFAULT_CHUNK_CHARS,
        "mock-long-model",
        MATERIAL_PROMPT_VERSION,
    );
    for chapter in &mut portable.chapters {
        chapter.source_id = "src_0001".into();
    }
    let first = portable.chapters.iter().find(|chapter| chapter.chunk_count > 0).unwrap();
    let last = portable.chapters.iter().rev().find(|chapter| chapter.chunk_count > 0).unwrap();
    portable.range = Some(AdaptationRange {
        start_chapter: first.key.clone(),
        end_chapter: last.key.clone(),
    });
    let mut runtime_chapters = Vec::<RuntimeChapter>::new();
    for chapter in &portable.chapters {
        let scoped = chunks
            .iter()
            .filter(|chunk| chunk.chapter_key == chapter.key)
            .map(|chunk| ScopedChunk {
                id: chunk.id.clone(),
                stable_key: chunk.stable_key.clone(),
                source_id: "src_0001".into(),
                chapter_key: chapter.key.clone(),
                chapter_title: chapter.title.clone(),
                start: chunk.start as u64,
                end: chunk.end as u64,
                content_hash: chunk.content_hash.clone(),
                text: Arc::from(chunk.text.clone()),
            })
            .collect::<Vec<_>>();
        runtime_chapters.push(RuntimeChapter {
            key: chapter.key.clone(),
            source_id: "src_0001".into(),
            ordinal: chapter.ordinal,
            title: chapter.title.clone(),
            level: chapter.level,
            volume: chapter.volume.clone(),
            start: chapter.start,
            end: chapter.end,
            content_hash: chapter.content_hash.clone(),
            chunks: scoped,
        });
    }
    let first_chunk = runtime_chapters.iter().flat_map(|c| c.chunks.iter()).next().unwrap().clone();
    let card_cache_key = short_hash("test-card", &[&first_chunk.stable_key], 24);
    portable.cards.push(PortableMaterialCard {
        id: "card_test".into(),
        source_id: "src_0001".into(),
        chapter_key: first_chunk.chapter_key.clone(),
        chunk_key: first_chunk.stable_key.clone(),
        chunk_id: first_chunk.id.clone(),
        content_hash: first_chunk.content_hash.clone(),
        cache_key: card_cache_key,
        model: "mock-long-model".into(),
        prompt_version: MATERIAL_PROMPT_VERSION,
        summary: "林夏在旧仓库检查失踪多年的玉佩，周沉记录线索；雨夜悬疑。".into(),
        characters: vec![CardCharacter {
            name: "林夏".into(),
            aliases: vec![],
            identity: "查案者".into(),
        }],
        events: vec![CardEvent {
            key: "ev1".into(),
            summary: "林夏发现玉佩".into(),
            participants: vec!["林夏".into(), "周沉".into()],
            prerequisites: vec![],
            result: "众人继续追查".into(),
            ..Default::default()
        }],
        ..Default::default()
    });
    portable.groups.push(PortableGroupSummary {
        id: "grp_test".into(),
        source_id: "all".into(),
        member_chapters: vec![first.key.clone()],
        level: 2,
        summary: "全书围绕林夏与周沉追查失踪玉佩的雨夜悬疑展开。".into(),
        key_points: vec!["玉佩失踪多年".into(), "旧仓库是线索地点".into()],
        characters: vec!["林夏".into(), "周沉".into()],
        events: vec!["ev1".into()],
        threads: vec!["玉佩来历".into()],
        model: "mock-long-model".into(),
        prompt_version: MATERIAL_PROMPT_VERSION,
        ..Default::default()
    });
    let context = IndexedContext {
        generation: "gen-test-0001".into(),
        spec_version: CHUNK_SPEC_VERSION,
        prompt_version: MATERIAL_PROMPT_VERSION,
        model: "mock-long-model".into(),
        chapters: runtime_chapters,
        index: portable.clone(),
    };
    let mut document = Aascript::new("百万字雨夜玉佩", InputKind::Novel);
    document.header_mut().input.brief = "保留林夏与周沉的悬疑主线，雨夜旧仓库，玉佩线索。".into();
    document.header_mut().input.source_refs = vec!["src_0001".into()];
    document.header_mut().input.ingest = IngestPath::Hierarchical;
    document.header_mut().input.target = TargetSpec {
        episodes: Some(1),
        scenes: Some(1),
        audience: "悬疑观众".into(),
        episode_minutes: Some(25),
        narrative_pov: "第三人称限制视角".into(),
        narration: "克制".into(),
        ..Default::default()
    };
    document.sources.materials.push(SourceMaterial {
        id: "src_0001".into(),
        title: "原创长篇测试小说".into(),
        origin: FactOrigin::Source,
        content: None,
        external_reference: Some("ref_0001".into()),
        char_count: Some(all_chars as u64),
        extra: Default::default(),
    });
    document.references.files.push(ExternalReference {
        id: "ref_0001".into(),
        title: "原创长篇测试小说".into(),
        path: "novel.txt".into(),
        size: raw.len() as u64,
        sha256: normalized.original_sha256.clone(),
        extra: Default::default(),
    });
    document.sources.index = portable;
    document.add_constraint("保留雨夜仓库的悬疑感");
    document.bible.style.summary = "冷峻、克制、少解释".into();
    document.add_style_rule("单条对白不超过 40 字");
    let sources = WorkflowSources::indexed(&document, Arc::new(context)).map_err(anyhow::Error::msg)?;
    Ok(Harness {
        document,
        sources,
        all_chars,
        calls: Vec::new(),
    })
}

fn evidence(call: &WorkflowCall) -> V {
    let input = &call.request.structured.as_ref().unwrap().input;
    let chunks = input["allowedChunks"].as_array().unwrap();
    let first = &chunks[0];
    let text = first["text"].as_str().unwrap();
    let excerpt = text.chars().take(40).collect::<String>();
    json!({"chunkId": first["chunkId"], "excerpt": excerpt})
}

fn analysis_json() -> String {
    json!({
        "version": 1, "inputKind": "novel",
        "summary": "林夏与周沉在雨夜旧仓库追查失踪玉佩的悬疑故事",
        "coreConflict": "玉佩失踪真相与时间压力",
        "theme": "真相与信任",
        "targetEpisodes": 1, "targetScenes": 1,
        "constraints": [{"text": "保留雨夜旧仓库的悬疑主线", "origin": "user"}],
        "conflicts": [], "notes": "仅使用索引摘要与有限原文"
    }).to_string()
}

fn outline_json(ev: &V) -> String {
    json!({
        "version": 1, "title": "雨夜玉佩",
        "logline": "林夏与周沉在旧仓库追查失踪玉佩",
        "premise": "雨夜，林夏在旧仓库发现失踪多年的玉佩，周沉记录线索并隐瞒部分真相。",
        "theme": "真相需要信任", "mainConflict": "调查真相与隐瞒之间的冲突",
        "ending": "两人选择继续追查玉佩来历",
        "outline": "第一场雨夜旧仓库发现玉佩，两人发生第一次试探与合作。",
        "style": {"summary": "冷峻克制", "rules": ["单条对白不超过 40 字"]},
        "worldRules": [{"text": "失踪多年的玉佩出现在旧仓库", "origin": "source", "evidence": [ev]}],
        "characters": [
            {"name": "林夏", "aliases": [], "identity": "查案者", "description": "在雨夜检查线索的人", "arcStart": "独自查案", "arcEnd": "选择与周沉合作", "facts": [{"text": "林夏在旧仓库检查玉佩", "origin": "source", "evidence": [ev]}]},
            {"name": "周沉", "aliases": [], "identity": "线索记录者", "description": "在旁记录线索的人", "arcStart": "保留秘密", "arcEnd": "参与调查", "facts": [{"text": "周沉记录线索", "origin": "source", "evidence": [ev]}]}
        ],
        "locations": [{"name": "旧仓库", "description": "雨夜中的查案地点", "facts": [{"text": "线索来自旧仓库", "origin": "source", "evidence": [ev]}]}],
        "organizations": [],
        "props": [{"name": "玉佩", "description": "失踪多年的关键物证", "facts": [{"text": "玉佩失踪多年", "origin": "source", "evidence": [ev]}]}],
        "relations": [{"from": "林夏", "to": "周沉", "kind": "trust", "state": "试探合作", "note": "共同查案", "origin": "source", "evidence": [ev]}],
        "events": [{"key": "e1", "participants": ["林夏", "周沉"], "causes": [], "effects": [], "reason": "调查旧仓库的玉佩", "consequence": "两人开始合作", "importance": 5, "status": "kept", "mergeTarget": null, "origin": "source", "evidence": [ev]}],
        "threads": [{"key": "t1", "kind": "伏笔", "title": "玉佩来历", "description": "玉佩为何失踪多年", "status": "open", "relatedEvents": ["e1"], "origin": "source", "evidence": [ev]}],
        "episodes": [{"title": "第一集", "purpose": "雨夜旧仓库的第一次查案"}],
        "conflicts": []
    }).to_string()
}

fn plan_json(document: &Aascript, ev: &V) -> String {
    let episode = document.header().episodes[0].id.clone();
    let lin = document.entities.characters.iter().find(|c| c.name == "林夏").unwrap().id.clone();
    let zhou = document.entities.characters.iter().find(|c| c.name == "周沉").unwrap().id.clone();
    let location = document.entities.locations[0].id.clone();
    let event = document.plot.events[0].id.clone();
    let thread = document.plot.threads[0].id.clone();
    json!({
        "version": 1,
        "episodes": [{
            "episodeId": episode, "title": "第一集", "purpose": "雨夜旧仓库查案",
            "scenes": [{
                "key": "s1", "title": "雨夜玉佩", "purpose": "让林夏与周沉第一次试探合作",
                "cast": [lin, zhou], "locationId": location, "time": "雨夜",
                "beats": [
                    {"who": [document.entities.characters[0].id], "action": "林夏在旧仓库检查玉佩", "intent": "确认物证", "turn": "发现失踪多年的玉佩", "change": "林夏决定追查", "origin": "source", "evidence": [ev]},
                    {"who": [document.entities.characters[1].id], "action": "周沉记录线索", "intent": "保留部分秘密", "turn": "周沉同意合作", "change": "两人建立试探合作", "origin": "source", "evidence": [ev]}
                ],
                "lookahead": "后续追查玉佩来历", "eventIds": [event], "threadIds": [thread], "evidence": [ev]
            }]
        }], "conflicts": []
    }).to_string()
}

fn scene_json(document: &Aascript, scene_id: &str, ev: &V) -> String {
    let scene = document.scene(scene_id).unwrap();
    let lin = scene.plan.cast[0].clone();
    let beat0 = scene.plan.beats[0].id.clone();
    let beat1 = scene.plan.beats[1].id.clone();
    json!({
        "version": 1,
        "blocks": [
            {"key": null, "kind": "dialogue", "speaker": lin, "text": "这枚玉佩为何会在这里？", "beat": beat0, "origin": "inferred", "evidence": []},
            {"key": null, "kind": "narration", "speaker": null, "text": "雨声压低了旧仓库里的脚步，林夏在灯下检查失踪多年的玉佩。", "beat": beat0, "origin": "source", "evidence": [ev]},
            {"key": null, "kind": "dialogue", "speaker": scene.plan.cast[1].clone(), "text": "先记下线索，再查它的来历。", "beat": beat1, "origin": "inferred", "evidence": []}
        ],
        "note": "索引证据驱动的小说改编场景"
    }).to_string()
}

fn apply(document: &mut Aascript, sources: &WorkflowSources, call: &WorkflowCall, raw: &str) -> Result<()> {
    let output = parse_and_validate_for_call(call, raw, document, sources, call.request.output.max_chars)?;
    *document = apply_model_output(
        document,
        call,
        &output,
        &[Some(aa_agent_api::ServerUsage { input: 100, output: 40, total: 140, cached: Some(10) })],
        sources,
    )?;
    Ok(())
}

#[test]
fn long_novel_indexed_workflow_is_bounded_evidence_grounded_and_persistent() -> Result<()> {
    let harness = harness()?;
    let mut document = harness.document.clone();
    let sources = harness.sources.clone();
    document = start_workflow(&document, "sp05-core-run", &sources)?;
    let mut serialized_requests = Vec::new();
    let (next, call) = schedule_next(&document, &sources)?;
    document = next;
    let call = call.unwrap();
    serialized_requests.push(serde_json::to_string(&call.request)?);
    apply(&mut document, &sources, &call, &analysis_json())?;

    let (next, call) = schedule_next(&document, &sources)?;
    document = next;
    let call = call.unwrap();
    serialized_requests.push(serde_json::to_string(&call.request)?);
    let ev = evidence(&call);
    apply(&mut document, &sources, &call, &outline_json(&ev))?;
    assert_eq!(document.header().workflow.phase, WorkflowPhase::AwaitingOutlineApproval);
    document = confirm_outline(&document, false)?;

    let (next, call) = schedule_next(&document, &sources)?;
    document = next;
    let call = call.unwrap();
    serialized_requests.push(serde_json::to_string(&call.request)?);
    let ev = evidence(&call);
    let raw = plan_json(&document, &ev);
    apply(&mut document, &sources, &call, &raw)?;
    assert_eq!(document.header().workflow.phase, WorkflowPhase::AwaitingPlanApproval);
    document = confirm_plan(&document, false)?;

    for stage in 0..3 {
        let (next, call) = schedule_next(&document, &sources)?;
        document = next;
        let call = call.unwrap();
        serialized_requests.push(serde_json::to_string(&call.request)?);
        let scene_id = call.action.scene_id().unwrap().to_owned();
        match stage {
            0 => {
                let ev = evidence(&call);
                let raw = scene_json(&document, &scene_id, &ev);
                apply(&mut document, &sources, &call, &raw)?;
            }
            1 => {
                let audit = json!({"version":1,"summary":"时间线与证据引用一致，通过","issues":[]}).to_string();
                apply(&mut document, &sources, &call, &audit)?;
            }
            _ => {
                let ledger = json!({"version":1,"characters":[],"relations":[],"occurredEvents":[],"plantedThreads":[],"paidOffThreads":[],"note":"无新增状态变化"}).to_string();
                apply(&mut document, &sources, &call, &ledger)?;
            }
        }
    }
    assert_eq!(document.header().workflow.phase, WorkflowPhase::AwaitingSceneAcceptance);
    let scene_id = document.header().workflow.target_scene_id.clone().unwrap();
    assert_eq!(document.scene(&scene_id).unwrap().accepted, None);
    document = accept_scene(&document, false)?;
    let (final_doc, call) = schedule_next(&document, &sources)?;
    assert!(call.is_none());
    assert_eq!(final_doc.header().workflow.phase, WorkflowPhase::Completed);
    let scene = final_doc.scene(&scene_id).unwrap();
    assert!(scene.accepted.is_some());
    let accepted = scene.accepted.as_ref().unwrap();
    assert!(accepted.blocks.iter().any(|block| !block.source_refs.is_empty()));
    assert!(!final_doc.sources.evidence.is_empty());
    assert!(final_doc.sources.index.chapters.len() >= 42);
    assert_eq!(final_doc.sources.index.generation, "gen-test-0001");
    // No request carries the whole book or a late-chapter sentinel.
    assert!(serialized_requests.len() >= 6);
    for request in &serialized_requests {
        assert!(request.chars().count() < 40_000, "request must stay bounded: {}", request.chars().count());
        assert!(!request.contains("第四十章独有密语"), "later knowledge leaked into an earlier call");
        assert!(!request.contains("C:\\") && !request.contains("E:\\"));
    }
    assert!(harness.all_chars > 40_000);

    // Save/reopen keeps the portable index and accepted evidence but not full source or SQLite.
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("long.aascript");
    screenplay_core::package::write(&path, &final_doc, false)?;
    let reopened = screenplay_core::package::read(&path)?;
    assert_eq!(reopened.sources.index.generation, "gen-test-0001");
    assert_eq!(reopened.sources.index.chapters.len(), final_doc.sources.index.chapters.len());
    assert_eq!(reopened.scene(&scene_id).unwrap().accepted, scene.accepted);
    assert!(reopened.sources.evidence.iter().all(|e| !e.excerpt.is_empty()));
    assert!(reopened.sources.materials.iter().all(|material| material.content.is_none()));
    let zip_len = std::fs::metadata(&path)?.len();
    assert!(zip_len < final_doc.sources.index.cards.len().max(1) as u64 * 50_000 + 200_000);
    Ok(())
}

#[test]
fn indexed_evidence_rejects_fake_chunks_wrong_versions_and_ambiguity() -> Result<()> {
    let harness = harness()?;
    let mut document = harness.document.clone();
    let sources = harness.sources.clone();
    document = start_workflow(&document, "sp05-evidence-reject", &sources)?;
    let (next, call) = schedule_next(&document, &sources)?;
    document = next;
    let call = call.unwrap();
    apply(&mut document, &sources, &call, &analysis_json())?;
    let (next, call) = schedule_next(&document, &sources)?;
    document = next;
    let call = call.unwrap();
    let mut outline: V = serde_json::from_str(&outline_json(&evidence(&call)))?;
    outline["events"][0]["evidence"][0]["chunkId"] = json!("chapter_999_chunk_999");
    let err = apply(&mut document, &sources, &call, &outline.to_string()).unwrap_err();
    assert!(err.to_string().contains("证据无法定位") || err.to_string().contains("不在本次允许"));
    // A raw start/end without chunkId must not be trusted in indexed mode.
    let mut outline: V = serde_json::from_str(&outline_json(&evidence(&call)))?;
    outline["events"][0]["evidence"][0] = json!({"sourceId":"src_0001","start":0,"end":8,"excerpt":"林夏在第1章"});
    assert!(apply(&mut document, &sources, &call, &outline.to_string()).is_err());
    // A verbatim sentence that occurs many times in one chunk is ambiguous.
    let allowed = call.request.structured.as_ref().unwrap().input["allowedChunks"][0].clone();
    let chunk_id = allowed["chunkId"].as_str().unwrap();
    let mut outline: V = serde_json::from_str(&outline_json(&evidence(&call)))?;
    outline["events"][0]["evidence"][0] = json!({"chunkId": chunk_id, "excerpt": "雨声"});
    let err = apply(&mut document, &sources, &call, &outline.to_string()).unwrap_err();
    assert!(err.to_string().contains("出现") && err.to_string().contains("次"), "{err}");
    Ok(())
}

#[test]
fn tiny_budget_pauses_instead_of_truncating_required_context() -> Result<()> {
    let mut harness = harness()?;
    let sources_tight = WorkflowSources {
        evidence_budget_chars: 8,
        ..harness.sources.clone()
    };
    let document = start_workflow(&harness.document, "sp05-tiny-budget", &sources_tight)?;
    let err = schedule_next(&document, &sources_tight).unwrap_err();
    assert!(matches!(err, WorkflowError::TooLong(_)), "{err}");
    assert_eq!(document.header().workflow.phase, WorkflowPhase::Preparing);
    assert_ne!(document.header().workflow.in_flight, Some(WorkflowAction::GenerateAnalysis));
    harness.calls.clear();
    Ok(())
}

#[test]
fn long_description_uses_index_but_keeps_development_contract() -> Result<()> {
    let harness = harness()?;
    let mut document = harness.document.clone();
    let brief = novel_text();
    assert!(brief.chars().count() > 40_000);
    document.header_mut().input.kind = InputKind::Description;
    document.header_mut().input.brief = brief.clone();
    document.header_mut().input.source_refs.clear();
    document.header_mut().input.ingest = IngestPath::Hierarchical;
    document.sources.materials.clear();
    document.references.files.clear();
    document.sources.materials.push(SourceMaterial {
        id: "src_brief".into(),
        title: "长篇故事描述".into(),
        origin: FactOrigin::User,
        content: None,
        external_reference: None,
        char_count: Some(brief.chars().count() as u64),
        extra: Default::default(),
    });
    let mut context = (*harness.sources.index.clone().unwrap()).clone();
    for chapter in &mut context.chapters {
        chapter.source_id = "src_brief".into();
        for chunk in &mut chapter.chunks {
            chunk.source_id = "src_brief".into();
        }
    }
    for chapter in &mut context.index.chapters {
        chapter.source_id = "src_brief".into();
    }
    for card in &mut context.index.cards {
        card.source_id = "src_brief".into();
    }
    context.generation = context.index.generation.clone();
    document.sources.index = context.index.clone();
    let sources = WorkflowSources::indexed(&document, Arc::new(context)).map_err(anyhow::Error::msg)?;
    let started = start_workflow(&document, "sp05-description-long", &sources)?;
    let (scheduled, call) = schedule_next(&started, &sources)?;
    let call = call.unwrap();
    assert_eq!(call.action, WorkflowAction::GenerateAnalysis);
    let input = &call.request.structured.as_ref().unwrap().input;
    assert!(input.get("sourceIndex").is_some());
    assert!(input.get("allowedChunks").is_some());
    assert!(serde_json::to_string(input)?.chars().count() < 40_000);
    assert!(!serde_json::to_string(&call.request)?.contains("第四十章独有密语"));
    let mut analysis: V = serde_json::from_str(&analysis_json())?;
    analysis["inputKind"] = json!("description");
    let mut next = scheduled;
    let output = parse_and_validate_for_call(
        &call,
        &analysis.to_string(),
        &next,
        &sources,
        call.request.output.max_chars,
    )?;
    next = apply_model_output(&next, &call, &output, &[None], &sources)?;
    assert_eq!(next.header().workflow.phase, WorkflowPhase::GeneratingOutline);
    assert_eq!(next.header().input.kind, InputKind::Description);
    Ok(())
}

#[test]
fn material_card_requires_verbatim_evidence_inside_the_only_allowed_chunk() -> Result<()> {
    let harness = harness()?;
    let call = {
        let document = start_workflow(&harness.document, "sp05-material-test", &harness.sources)?;
        let (_, call) = schedule_next(&document, &harness.sources)?;
        call.unwrap()
    };
    let allowed = call.request.structured.as_ref().unwrap().input["allowedChunks"][0].clone();
    let chunk = ScopedChunk {
        id: allowed["chunkId"].as_str().unwrap().to_owned(),
        stable_key: "ck_test_chunk".into(),
        source_id: "src_0001".into(),
        chapter_key: "ch_test".into(),
        chapter_title: "第一章".into(),
        start: allowed["start"].as_u64().unwrap(),
        end: allowed["end"].as_u64().unwrap(),
        content_hash: "hash_test".into(),
        text: Arc::from(allowed["text"].as_str().unwrap()),
    };
    let excerpt = chunk.text.chars().take(36).collect::<String>();
    let request = screenplay_core::workflow::material::material_request(
        &harness.document,
        &chunk,
        "sp05-mat-1",
        "mock-long-model",
    )?;
    let input = request.structured.as_ref().unwrap().input.clone();
    assert_eq!(input["chunkId"], chunk.id);
    assert!(request.stage == aa_agent_api::GenerationStage::WorkflowIndex);
    let good = json!({
        "version": 1, "chunkId": chunk.id, "summary": "林夏发现玉佩",
        "characters":[{"name":"林夏","aliases":[],"identity":"查案者"}],
        "relations": [], "events":[{"key":"e1","summary":"发现玉佩","participants":["林夏"],"prerequisites":[],"result":"继续追查","time":"雨夜","location":"旧仓库","propsBefore":[],"propsAfter":[],"evidence":[{"chunkId":chunk.id,"excerpt":excerpt}]}],
        "threads": [], "unresolved": [], "evidence":[{"chunkId":chunk.id,"excerpt":excerpt}]
    });
    let card = screenplay_core::workflow::material::parse_material_card(
        &good.to_string(),
        &chunk,
        "mock-long-model",
        MATERIAL_PROMPT_VERSION,
        "gen-test-0001",
    )?;
    assert_eq!(card.characters[0].name, "林夏");
    assert!(!card.evidence.is_empty());
    assert_eq!(card.prompt_version, MATERIAL_PROMPT_VERSION);
    let mut forged = good.clone();
    forged["events"][0]["evidence"][0]["chunkId"] = json!("other_chunk");
    assert!(screenplay_core::workflow::material::parse_material_card(
        &forged.to_string(), &chunk, "mock-long-model", MATERIAL_PROMPT_VERSION, "g"
    ).is_err());
    let mut nonexact = good.clone();
    nonexact["events"][0]["evidence"][0]["excerpt"] = json!("林夏发现了一枚不存在的玉佩");
    assert!(screenplay_core::workflow::material::parse_material_card(
        &nonexact.to_string(), &chunk, "mock-long-model", MATERIAL_PROMPT_VERSION, "g"
    ).is_err());
    let mut old_version = good;
    old_version["version"] = json!(99);
    assert!(screenplay_core::workflow::material::parse_material_card(
        &old_version.to_string(), &chunk, "mock-long-model", MATERIAL_PROMPT_VERSION, "g"
    ).is_err());
    Ok(())
}

#[test]
fn source_invalidation_keeps_accepted_text_and_drops_only_affected_ledger_rows() -> Result<()> {
    let harness = harness()?;
    let mut document = harness.document.clone();
    let episode = document.add_episode("第一集")?;
    let first = document.add_scene(&episode, "受影响场")?;
    let second = document.add_scene(&episode, "不受影响场")?;
    let accepted = ScriptDraft {
        revision: 1,
        basis: Basis::default(),
        blocks: vec![ScriptBlock {
            key: "d1".into(),
            kind: BlockKind::Dialogue,
            speaker: None,
            text: "这段已采纳正文必须保留。".into(),
            beat: None,
            origin: FactOrigin::Inferred,
            source_refs: vec![],
            extra: Default::default(),
        }],
        extra: Default::default(),
    };
    for scene_id in [&first, &second] {
        let scene = document.scene_mut(scene_id).unwrap();
        scene.status = SceneStatus::Accepted;
        scene.accepted = Some(accepted.clone());
        scene.stale = false;
    }
    for (id, scene) in [("ledger_first", &first), ("ledger_second", &second)] {
        document.ledger.entries.push(LedgerEntry {
            id: id.into(),
            scene_id: scene.clone(),
            character_id: "char_0001".into(),
            scene_revision: Some(1),
            changes: vec![],
            origin: FactOrigin::Inferred,
            evidence: vec![],
            extra: Default::default(),
        });
    }
    document.header_mut().workflow.phase = WorkflowPhase::Completed;
    let ledger_revision = document.header().ledger_revision;
    document.header_mut().workflow.set_checkpoint_at(ledger_revision, "test");
    let (next, report) = invalidate_source_scenes(&document, std::slice::from_ref(&first), "测试来源证据失效")?;
    assert_eq!(report.changed_scenes, vec![first.clone()]);
    let first_scene = next.scene(&first).unwrap();
    assert!(first_scene.stale);
    assert_eq!(first_scene.accepted.as_ref().unwrap().blocks[0].text, "这段已采纳正文必须保留。");
    let second_scene = next.scene(&second).unwrap();
    assert!(!second_scene.stale);
    assert!(second_scene.accepted.is_some());
    assert_eq!(next.ledger.entries.len(), 1);
    assert_eq!(next.ledger.entries[0].scene_id, second);
    assert_eq!(next.header().workflow.phase, WorkflowPhase::Paused);
    assert_eq!(
        next.header().workflow.interaction.as_ref().map(|item| item.kind),
        Some(InteractionKind::UpstreamChanged)
    );
    Ok(())
}

#[test]
fn narrowed_range_excludes_old_cards_groups_and_missing_endpoints() -> Result<()> {
    use screenplay_core::source_index::retrieval::{group_cards, select_context, selection_json, RetrievalStage};
    let h = harness()?;
    let mut ctx = (*h.sources.index.unwrap()).clone();
    let a = ctx.chapters[0].key.clone();
    let b = ctx.chapters[1].key.clone();
    ctx.index.range = Some(AdaptationRange { start_chapter: b.clone(), end_chapter: b.clone() });
    ctx.index.groups = vec![PortableGroupSummary {
        id: "mixed".into(), member_chapters: vec![a.clone(), b.clone()], summary: "outside".into(), ..Default::default()
    }];
    ctx.index.cards[0].chapter_key = a;
    ctx.index.cards[0].id = "outside-card".into();
    let groups = group_cards(&ctx, 8);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].member_chapters, vec![b.clone()]);
    let inside = ctx.scoped_chunks().first().unwrap().id.clone();
    let selection = select_context(&ctx, RetrievalStage::Analysis, "", &[inside].into(), 16000).unwrap();
    assert_eq!(selection.scope.chunks.len(), 1);
    assert_eq!(selection.scope.chunks[0].chapter_key, b);
    assert!(selection.used_summaries.is_empty());
    let mut card = ctx.index.cards[0].clone();
    card.id = "inside-card".into();
    card.chapter_key = b;
    card.summary = "超过剩余预算".into();
    ctx.index.cards.push(card);
    let required = [selection.scope.chunks[0].id.clone()].into();
    let exact = select_context(&ctx, RetrievalStage::Analysis, "", &required, selection.estimated_chars).unwrap();
    assert!(exact.used_summaries.is_empty());
    assert!(selection_json(&ctx, &["mixed".into(), "outside-card".into()]).is_empty());
    ctx.index.range.as_mut().unwrap().end_chapter = "deleted".into();
    assert!(ctx.index.range_chapters().is_empty());
    assert!(ctx.scoped_chunks().is_empty());
    assert!(group_cards(&ctx, 8).is_empty());
    assert!(select_context(&ctx, RetrievalStage::Analysis, "", &Default::default(), 16000).is_err());
    Ok(())
}

#[test]
fn complete_request_budget_includes_metadata() -> Result<()> {
    let h = harness()?;
    let document = start_workflow(&h.document, "sp05-complete-budget", &h.sources)?;
    let (_, call) = schedule_next(&document, &h.sources)?;
    let call = call.unwrap();
    let prompt = call.request.structured.as_ref().unwrap();
    // The budget is computed over the complete structured request, not only
    // the summary prose: contract/system/schema/JSON metadata are all present.
    let expected_total = prompt.contract.chars().count()
        + prompt.system.chars().count()
        + prompt.schema.chars().count()
        + prompt.input_chars();
    assert_eq!(prompt.total_chars(), expected_total);
    assert_eq!(call.manifest.input_chars, prompt.input_chars());
    assert_eq!(call.manifest.total_chars, expected_total);
    let summary = prompt.input["sourceIndex"]["summaries"][0]["summary"]
        .as_str()
        .unwrap();
    assert!(expected_total > summary.chars().count());
    assert!(prompt.input["sourceIndex"]["coverage"].is_object());
    assert!(prompt.input["sourceIndex"]["summaryBudgetChars"].as_u64().is_some());
    assert!(prompt.input["allowedChunks"].is_array());
    assert_eq!(call.manifest.estimated_tokens, expected_total / 2);
    Ok(())
}
