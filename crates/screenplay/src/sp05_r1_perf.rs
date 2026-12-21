//! SP05-R1 performance fixtures (non-default test feature only).
//! These are pure local/SQLite measurements with deterministic simulated
//! summaries; the real DLL + GUI hierarchy is verified in `sp05_gui_e2e`.

use crate::index_store::{IndexStore, LocalBuildRequest};
use screenplay_core::source_index::chapter::CHUNK_SPEC_VERSION;
use screenplay_core::source_index::normalize::{sha256_hex, short_hash};
use screenplay_core::source_index::retrieval::{IndexedContext, summary_to_json};
use screenplay_core::source_index::summary::*;
use screenplay_core::source_index::summary_tree::{
    SummaryChildFingerprint, allowed_summary_frontier, summary_cache_key, summary_content_hash,
    summary_node_id, summary_source_fingerprint, summary_tree_coverage, valid_summary_ids,
};
use screenplay_core::workflow::material::{
    SummaryChild, material_cache_key, parse_material_group, summary_children_payload_chars,
    summary_group_request,
};
use screenplay_core::{Aascript, InputKind};
use serde_json::json;
use std::path::PathBuf;
use std::time::Instant;

fn delivery_dir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/sp05-r1-delivery");
    std::fs::create_dir_all(dir.join("fixtures/perf-r1")).unwrap();
    std::fs::create_dir_all(dir.join("logs")).unwrap();
    dir
}

fn generated_text(chapters: usize, paragraphs: usize) -> String {
    let mut text = String::with_capacity(chapters * (100 + paragraphs * 76));
    for index in 1..=chapters {
        text.push_str(&format!("第{index}章 长夜卷宗{index}\n"));
        text.push_str(&format!(
            "核心线索{index}：林夏与周沉在旧仓库里发现失踪多年的玉佩，雨声落在窗棂上。\n"
        ));
        for paragraph in 1..=paragraphs {
            text.push_str(&format!(
                "段落{paragraph}：灯火在长夜里微微摇晃，档案上的墨迹尚未干透，林夏把线索逐条记下，周沉核对时间与地点，远处传来更声。\n"
            ));
        }
        text.push('\n');
    }
    text
}

fn huge_single_chapter() -> String {
    let mut text = String::from("第1章 超长单章\n超长单章核心线索：林夏与周沉发现玉佩。\n");
    while text.chars().count() < 1_000_000 {
        text.push_str("灯火在长夜里微微摇晃，档案上的墨迹尚未干透，林夏把线索逐条记下，周沉核对时间与地点，远处传来更声。\n");
    }
    text
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(|a, b| a.total_cmp(b));
    values[values.len() / 2]
}

#[cfg(windows)]
fn process_memory() -> (u64, u64, u64) {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
    let ok = unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(),
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        )
    };
    assert_ne!(ok, 0, "GetProcessMemoryInfo failed");
    (
        counters.WorkingSetSize as u64,
        counters.PrivateUsage as u64,
        counters.PeakWorkingSetSize as u64,
    )
}

#[cfg(not(windows))]
fn process_memory() -> (u64, u64, u64) {
    (0, 0, 0)
}

fn remove_chapter(text: &str, number: usize) -> Option<String> {
    let start = text.find(&format!("第{number}章 "))?;
    let next = format!("第{}章 ", number + 1);
    let end = text[start..]
        .find(&next)
        .map(|offset| start + offset)
        .unwrap_or(text.len());
    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..start]);
    out.push_str(&text[end..]);
    Some(out)
}

fn local_request<'a>(raw: &'a str, old: Option<&'a PortableIndex>) -> LocalBuildRequest<'a> {
    LocalBuildRequest {
        document_id: "perf-r1",
        source_id: "src_perf",
        source_title: "R1性能夹具",
        raw: raw.as_bytes(),
        old,
        model: "local-perf-model",
        prompt_version: MATERIAL_PROMPT_VERSION,
        spec_version: 1,
        chunk_chars: screenplay_core::source_index::DEFAULT_CHUNK_CHARS,
    }
}

fn measure_scale(dir: &PathBuf, name: &str, text: &str, chapter_count: usize) -> serde_json::Value {
    let mut initial = Vec::new();
    let mut reopen = Vec::new();
    let mut unchanged_ms = Vec::new();
    let mut modified_ms = Vec::new();
    let mut inserted_ms = Vec::new();
    let mut deleted_ms = Vec::new();
    let mut unchanged_reused = Vec::new();
    let mut modified = Vec::new();
    let mut inserted = Vec::new();
    let mut deleted = Vec::new();
    let mut db_bytes = 0u64;
    let middle = (chapter_count / 2).max(1);
    let marker = if chapter_count == 1 {
        "超长单章核心线索".to_owned()
    } else {
        format!("核心线索{middle}")
    };
    let changed = text.replacen(&marker, &format!("{marker}（已修改）"), 1);
    assert_ne!(changed, text);
    let inserted_text = format!("序章 新增前言\n这是插在最前面的全新文字，不影响旧章节。\n\n{changed}");
    let deleted_text = remove_chapter(&inserted_text, middle);
    for iteration in 0..3 {
        let db = dir.join(format!("fixtures/perf-r1/{name}-{iteration}.sqlite3"));
        for suffix in ["", "-wal", "-shm"] {
            let path = PathBuf::from(format!("{}{}", db.display(), suffix));
            if path.exists() {
                std::fs::remove_file(path).unwrap();
            }
        }
        let store = IndexStore::open(&db).unwrap();
        let started = Instant::now();
        let first = store.build_local(&local_request(text, None), &|| false, &mut |_, _| {}).unwrap();
        initial.push(started.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(first.total_chapters, chapter_count);
        assert!(first.normalized_chars > 0);
        let started = Instant::now();
        let runtime = store.load_runtime("perf-r1", &first.portable).unwrap();
        reopen.push(started.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(runtime.chapters.len(), chapter_count);
        let started = Instant::now();
        let same = store.build_local(&local_request(text, Some(&first.portable)), &|| false, &mut |_, _| {}).unwrap();
        unchanged_ms.push(started.elapsed().as_secs_f64() * 1000.0);
        unchanged_reused.push(same.reused_chapters);
        let started = Instant::now();
        let next = store
            .build_local(&local_request(&changed, Some(&first.portable)), &|| false, &mut |_, _| {})
            .unwrap();
        modified_ms.push(started.elapsed().as_secs_f64() * 1000.0);
        modified.push((next.modified_chapters, next.reused_chapters, next.rebuilt_chunks, next.reused_chunks));
        let started = Instant::now();
        let inserted_result = store
            .build_local(&local_request(&inserted_text, Some(&next.portable)), &|| false, &mut |_, _| {})
            .unwrap();
        inserted_ms.push(started.elapsed().as_secs_f64() * 1000.0);
        inserted.push((
            inserted_result.added_chapters,
            inserted_result.reused_chapters,
            inserted_result.rebuilt_chunks,
            inserted_result.reused_chunks,
        ));
        if let Some(raw) = &deleted_text {
            let started = Instant::now();
            let deleted_result = store
                .build_local(&local_request(raw, Some(&inserted_result.portable)), &|| false, &mut |_, _| {})
                .unwrap();
            deleted_ms.push(started.elapsed().as_secs_f64() * 1000.0);
            deleted.push((
                deleted_result.removed_chapters,
                deleted_result.reused_chapters,
                deleted_result.rebuilt_chunks,
                deleted_result.reused_chunks,
            ));
        }
        db_bytes = store.cache_size_bytes();
        if iteration == 0 {
            let _ = runtime;
        }
    }
    let modified_median = modified[1];
    let inserted_median = inserted[1];
    let deleted_median = if deleted.is_empty() { None } else { Some(deleted[1]) };
    json!({
        "scale": name,
        "chars": text.chars().count(),
        "bytes": text.len(),
        "chapters": chapter_count,
        "chunks": {
            "note": "首次构建的片段数可由 SQLite chunks 数复核；这里记录修改/前插的复用片段数",
            "modified_reused_chunks": modified_median.3,
            "modified_rebuilt_chunks": modified_median.2,
            "insert_reused_chunks": inserted_median.3
        },
        "iterations": 3,
        "initial_index_ms_runs": initial,
        "initial_index_ms_median": median(initial),
        "reopen_load_runtime_ms_runs": reopen,
        "reopen_load_runtime_ms_median": median(reopen),
        "unchanged_rebuild_ms_runs": unchanged_ms,
        "unchanged_rebuild_ms_median": median(unchanged_ms),
        "unchanged_reused_chapters": unchanged_reused,
        "modified_one_chapter": {
            "runs_ms": modified_ms, "median_ms": median(modified_ms),
            "modified_chapters": modified_median.0,
            "reused_chapters": modified_median.1,
            "rebuilt_chunks": modified_median.2,
            "reused_chunks": modified_median.3
        },
        "front_insert": {
            "runs_ms": inserted_ms, "median_ms": median(inserted_ms),
            "added_chapters": inserted_median.0,
            "reused_chapters": inserted_median.1,
            "rebuilt_chunks": inserted_median.2,
            "reused_chunks": inserted_median.3
        },
        "delete_middle_chapter": deleted_median.map(|value| json!({
            "runs_ms": deleted_ms, "median_ms": median(deleted_ms.clone()),
            "removed_chapters": value.0, "reused_chapters": value.1,
            "rebuilt_chunks": value.2, "reused_chunks": value.3
        })),
        "sqlite_cache_bytes_last": db_bytes
    })
}

fn make_cards(runtime: &IndexedContext, model: &str) -> Vec<PortableMaterialCard> {
    runtime
        .all_chunks()
        .enumerate()
        .map(|(index, chunk)| {
            let cache_key = material_cache_key(
                chunk,
                model,
                MATERIAL_PROMPT_VERSION,
                CHUNK_SPEC_VERSION,
            );
            PortableMaterialCard {
                id: format!("card_{}", &cache_key[..24]),
                source_id: chunk.source_id.clone(),
                chapter_key: chunk.chapter_key.clone(),
                chunk_key: chunk.stable_key.clone(),
                chunk_id: chunk.id.clone(),
                content_hash: chunk.content_hash.clone(),
                cache_key,
                model: model.into(),
                prompt_version: MATERIAL_PROMPT_VERSION,
                summary: format!(
                    "第{}片段摘要：林夏与周沉在雨夜旧仓库核对玉佩，线索指向未回收的约定，角色状态与地点随时间顺序变化。",
                    index + 1
                ),
                ..Default::default()
            }
        })
        .collect()
}

#[derive(Clone)]
enum Record {
    Card(PortableMaterialCard),
    Node(PortableGroupSummary),
}

impl Record {
    fn id(&self) -> &str {
        match self {
            Self::Card(card) => &card.id,
            Self::Node(node) => &node.id,
        }
    }
    fn fp(&self) -> &str {
        match self {
            Self::Card(card) => &card.cache_key,
            Self::Node(node) => &node.content_hash,
        }
    }
    fn source_fp(&self) -> &str {
        match self {
            Self::Card(card) => &card.cache_key,
            Self::Node(node) => &node.source_fingerprint,
        }
    }
    fn chapters(&self) -> Vec<String> {
        match self {
            Self::Card(card) => vec![card.chapter_key.clone()],
            Self::Node(node) => node.member_chapters.clone(),
        }
    }
    fn sources(&self) -> Vec<String> {
        match self {
            Self::Card(card) => vec![card.source_id.clone()],
            Self::Node(node) => node.source_ids.clone(),
        }
    }
    fn child(&self) -> SummaryChild<'_> {
        match self {
            Self::Card(card) => SummaryChild::Card(card),
            Self::Node(node) => SummaryChild::Node(node),
        }
    }
}

fn build_summary_tree(
    document: &Aascript,
    cards: &[PortableMaterialCard],
    old_groups: &[PortableGroupSummary],
    model: &str,
) -> serde_json::Value {
    let mut current = cards.iter().cloned().map(Record::Card).collect::<Vec<_>>();
    let mut output = Vec::new();
    let mut per_level = Vec::new();
    let mut max_request_chars = 0usize;
    let mut max_request_bytes = 0usize;
    let mut level = 1u32;
    let (mut total_hits, mut total_generated) = (0usize, 0usize);
    let mut generated_groups = Vec::new();
    loop {
        let mut parents = Vec::new();
        let (mut hits, mut generated) = (0usize, 0usize);
        for (group_index, group) in current.chunks(SUMMARY_MAX_CHILDREN).enumerate() {
            let child_ids = group.iter().map(|item| item.id().to_owned()).collect::<Vec<_>>();
            let mut chapters = Vec::new();
            let mut sources = Vec::new();
            let mut child_fingerprints = Vec::new();
            let mut child_sources = Vec::new();
            for item in group {
                for chapter in item.chapters() {
                    if !chapters.contains(&chapter) { chapters.push(chapter); }
                }
                for source in item.sources() {
                    if !sources.contains(&source) { sources.push(source); }
                }
                child_fingerprints.push(SummaryChildFingerprint {
                    id: item.id().to_owned(), fingerprint: item.fp().to_owned(),
                });
                child_sources.push(item.source_fp().to_owned());
            }
            sources.sort();
            let id = summary_node_id(level, &child_ids);
            let content_hash = summary_content_hash(level, &child_fingerprints);
            let source_fingerprint = summary_source_fingerprint(&child_sources);
            let cache_key = summary_cache_key(
                &id, level, &content_hash, &chapters, &source_fingerprint, model,
                SUMMARY_PROMPT_VERSION, SUMMARY_PROTOCOL_VERSION,
            );
            if let Some(node) = old_groups.iter().find(|node| {
                node.cache_key == cache_key && node.id == id && node.level == level
                    && node.status == TaskStatus::Done && node.is_done()
            }) {
                hits += 1;
                parents.push(Record::Node(node.clone()));
                continue;
            }
            generated += 1;
            let children = group.iter().map(Record::child).collect::<Vec<_>>();
            let child_chars = summary_children_payload_chars(&children);
            let request = summary_group_request(
                document, &id, level, &chapters, &child_ids, &children, &content_hash,
                &sources, &source_fingerprint, &format!("perf-l{level}-{group_index}"),
            )
            .expect("performance summary request must fit");
            let serialized = serde_json::to_string(&request).unwrap();
            max_request_chars = max_request_chars.max(serialized.chars().count());
            max_request_bytes = max_request_bytes.max(serde_json::to_vec(&request).unwrap().len());
            // Sized so a full eight-child request remains below the 64k
            // character structured-input limit while the 1000-chapter
            // frontier still requires three summary levels.
            let length = match level { 1 => 600usize, 2 => 3_000usize, _ => 1_500usize };
            let raw = json!({
                "version": 2, "groupId": id, "childIds": child_ids,
                "summary": format!("L{level}-{group_index}") + &"摘要".repeat(length / 2),
                "keyPoints": ["主线与转折"], "characters": ["林夏", "周沉"],
                "characterChanges": ["角色状态变化"], "locations": ["旧仓库"],
                "events": ["关键事件"], "causalLinks": ["因果推进"],
                "relations": ["合作关系变化"], "threads": ["未回收伏笔"],
                "timeline": ["时间顺序"], "unresolved": ["悬而未决"], "evidence": []
            }).to_string();
            let node = parse_material_group(
                &raw, &id, level, &chapters, &child_ids, &content_hash, &sources,
                &source_fingerprint, child_chars, model, SUMMARY_PROMPT_VERSION,
            ).expect("deterministic summary must compress");
            generated_groups.push(node.clone());
            parents.push(Record::Node(node));
        }
        let nodes = parents.iter().map(|r| match r { Record::Node(n) => n, _ => unreachable!() }).collect::<Vec<_>>();
        let frontier_chars = nodes.iter().map(|node| serde_json::to_string(&summary_to_json(node)).unwrap().chars().count()).sum::<usize>();
        per_level.push(json!({
            "level": level, "nodes": parents.len(), "cache_hits": hits,
            "generated": generated, "frontier_serialized_chars": frontier_chars
        }));
        total_hits += hits;
        total_generated += generated;
        output.extend(generated_groups.iter().filter(|node| node.level == level).cloned());
        if frontier_chars <= SUMMARY_TREE_TARGET_CHARS || level >= SUMMARY_MAX_LEVEL || parents.len() <= 1 {
            break;
        }
        current = parents;
        level += 1;
    }
    json!({
        "levels": per_level, "max_level": level,
        "total_cache_hits": total_hits, "total_generated": total_generated,
        "max_serialized_request_chars": max_request_chars,
        "request_char_budget": "agent-api MAX_STRUCTURED_INPUT_CHARS character budget; no token estimate",
        "generated_nodes": generated_groups.len(),
        "_nodes": generated_groups,
        "max_serialized_request_bytes": max_request_bytes
    })
}

fn without_private_nodes(mut value: serde_json::Value) -> serde_json::Value {
    if let Some(object) = value.as_object_mut() {
        object.remove("_nodes");
    }
    value
}

#[test]
#[ignore = "SP05-R1 多规模性能与摘要树指标，按报告命令显式运行"]
fn sp05_r1_multiscale_performance_and_summary_tree_metrics() {
    let dir = delivery_dir();
    let mut scales = Vec::new();
    let text_a = generated_text(10, 18);
    let text_b = generated_text(100, 18);
    let text_c = generated_text(1000, 18);
    let text_d = huge_single_chapter();
    let text_e = generated_text(1000, 0);
    let entries = [
        ("A-10k", text_a.clone(), 10usize),
        ("B-100k", text_b.clone(), 100),
        ("C-1M-1000ch", text_c.clone(), 1000),
        ("D-single-long-chapter", text_d.clone(), 1),
        ("E-many-short-chapters", text_e.clone(), 1000),
    ];
    for (name, text, chapters) in &entries {
        std::fs::write(dir.join(format!("fixtures/perf-r1/{name}.txt")), text.as_bytes()).unwrap();
        scales.push(measure_scale(&dir, name, text, *chapters));
    }
    // Build deterministic 1000-chapter runtime from the C fixture.
    let c_db = dir.join("fixtures/perf-r1/C-1M-1000ch-0.sqlite3");
    let store = IndexStore::open(&c_db).unwrap();
    let c_first = store.build_local(
        &LocalBuildRequest {
            document_id: "perf-r1-summary",
            source_id: "src_perf",
            source_title: "R1摘要树",
            raw: text_c.as_bytes(),
            old: None,
            model: "perf-summary-model",
            prompt_version: MATERIAL_PROMPT_VERSION,
            spec_version: 1,
            chunk_chars: screenplay_core::source_index::DEFAULT_CHUNK_CHARS,
        },
        &|| false,
        &mut |_, _| {},
    ).unwrap();
    let runtime = store.load_runtime("perf-r1-summary", &c_first.portable).unwrap();
    let cards = make_cards(&runtime, "perf-summary-model");
    assert_eq!(cards.len(), runtime.all_chunks().count());
    let document = Aascript::new("R1性能摘要树", InputKind::Novel);
    let initial = build_summary_tree(&document, &cards, &[], "perf-summary-model");
    let initial_nodes = initial["_nodes"].as_array().cloned().unwrap_or_default();
    let initial_groups = initial_nodes
        .iter()
        .filter_map(|value| serde_json::from_value::<PortableGroupSummary>(value.clone()).ok())
        .collect::<Vec<_>>();
    let unchanged = build_summary_tree(&document, &cards, &initial_groups, "perf-summary-model");
    let mut changed_cards = cards.clone();
    let changed_index = changed_cards.len() / 2;
    let changed_key = short_hash("sp05-r1-perf-changed", &[&changed_cards[changed_index].cache_key], 40);
    changed_cards[changed_index].cache_key = changed_key.clone();
    changed_cards[changed_index].content_hash = sha256_hex(b"changed");
    changed_cards[changed_index].id = format!("card_{}", &changed_key[..24]);
    let modified = build_summary_tree(&document, &changed_cards, &initial_groups, "perf-summary-model");
    let mut index = runtime.index.clone();
    index.model = "perf-summary-model".into();
    index.cards = cards.clone();
    index.groups = initial_groups.clone();
    index.status = IndexStatus::Ready;
    index.tasks = runtime
        .all_chunks()
        .map(|chunk| MaterialTask {
            chunk_key: chunk.stable_key.clone(),
            chapter_key: chunk.chapter_key.clone(),
            status: TaskStatus::Done,
            cache_key: material_cache_key(
                chunk, "perf-summary-model", MATERIAL_PROMPT_VERSION, CHUNK_SPEC_VERSION
            ),
            ..Default::default()
        })
        .collect();
    let allowed = index
        .chapters
        .iter()
        .filter(|chapter| chapter.chunk_count > 0)
        .map(|chapter| chapter.key.clone())
        .collect::<std::collections::BTreeSet<_>>();
    let allowed_refs = allowed.iter().map(String::as_str).collect();
    let coverage = summary_tree_coverage(&index, &allowed_refs);
    assert!(coverage.complete, "摘要树必须完整覆盖 1000 章");
    assert_eq!(coverage.covered_chapters.len(), allowed.len());
    assert!(coverage.covered_chapters.contains(&index.chapters[0].key));
    assert!(coverage.covered_chapters.contains(&index.chapters[499].key));
    assert!(coverage.covered_chapters.contains(&index.chapters[999].key));
    let frontier_chars = allowed_summary_frontier(&index, &allowed_refs)
        .iter()
        .map(|node| serde_json::to_string(&summary_to_json(node)).unwrap().chars().count())
        .sum::<usize>();
    assert!(frontier_chars <= SUMMARY_TREE_TARGET_CHARS);
    let doc_path = dir.join("fixtures/perf-r1/1000章摘要索引.aascript");
    for suffix in ["", ".lock"] {
        let path = PathBuf::from(format!("{}{}", doc_path.display(), suffix));
        if path.exists() {
            std::fs::remove_file(&path).unwrap();
        }
    }
    let mut portable_doc = document.clone();
    portable_doc.sources.index = index.clone();
    portable_doc.header_mut().input.source_refs.push("src_perf".into());
    portable_doc.references.files.push(screenplay_core::ExternalReference {
        id: "ref_perf".into(),
        title: "R1性能来源".into(),
        path: "perf-source-not-embedded.txt".into(),
        size: text_c.len() as u64,
        sha256: sha256_hex(text_c.as_bytes()),
        extra: Default::default(),
    });
    portable_doc.sources.materials.push(screenplay_core::SourceMaterial {
        id: "src_perf".into(),
        title: "R1性能来源".into(),
        origin: screenplay_core::FactOrigin::Source,
        content: None,
        external_reference: Some("ref_perf".into()),
        char_count: Some(text_c.chars().count() as u64),
        extra: Default::default(),
    });
    screenplay_core::package::write(&doc_path, &portable_doc, false).unwrap();
    let aascript_bytes = std::fs::metadata(&doc_path).unwrap().len();
    let initial_public = without_private_nodes(initial.clone());
    let unchanged_clean = without_private_nodes(unchanged.clone());
    let modified_clean = without_private_nodes(modified.clone());
    let summary_metrics = json!({
        "fixture": "C-1M-1000ch (纯核心确定性本地模拟摘要，不是真实模型/GUI性能)",
        "cards": cards.len(),
        "chapters": index.chapters.len(),
        "summary_levels": initial_public["levels"],
        "max_level": initial_public["max_level"],
        "coverage_complete": coverage.complete,
        "covered_chapters": coverage.covered_chapters.len(),
        "frontier_nodes": coverage.frontier_ids.len(),
        "frontier_serialized_chars": frontier_chars,
        "target_summary_chars": SUMMARY_TREE_TARGET_CHARS,
        "initial_build": initial_public,
        "unchanged_rebuild": unchanged_clean,
        "one_chapter_changed": modified_clean,
        "max_actual_group_request": {
            "serialized_structured_request_chars": initial_public["max_serialized_request_chars"],
            "serialized_structured_request_bytes": initial_public["max_serialized_request_bytes"],
            "note": "单次 op3 结构化请求体的本地模拟测量，不含 HTTP 包装；真实 HTTP 最大字节数见 request-audit.json"
        },
        "valid_nodes_verified": valid_summary_ids(&portable_doc.sources.index).len(),
        "aascript_bytes": aascript_bytes,
        "measurement_note": "所有尺度各 3 次，取中位数；纯本地 SQLite/核心模拟，不调用真实付费模型。"
    });
    let memory = process_memory();
    let mut metrics = json!({
        "scales": scales,
        "measurement_note": "Release test process, 3 runs each, medians; local only. Memory is point sample."
    });
    metrics["memory_after_all_scales"] = json!({
        "working_set_bytes": memory.0, "private_bytes": memory.1, "peak_working_set_bytes": memory.2
    });
    // 64 MiB background hash, 3 real streaming reads; no index build because
    // an all-ASCII 64 MiB file exceeds the 12M-character novel limit.
    let hash_path = dir.join("fixtures/perf-r1/F-64MiB.txt");
    std::fs::write(&hash_path, vec![b'a'; 64 * 1024 * 1024]).unwrap();
    let mut hash_ms = Vec::new();
    let mut hash_value = String::new();
    for _ in 0..3 {
        let started = Instant::now();
        let (sha, bytes) = screenplay_core::source_index::normalize::sha256_file_streaming(
            &hash_path, &|| false, &mut |_, _| {}
        ).unwrap();
        hash_ms.push(started.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(bytes, 64 * 1024 * 1024);
        hash_value = sha;
    }
    metrics["hash_64mib"] = json!({
        "bytes": 64 * 1024 * 1024, "runs_ms": hash_ms, "median_ms": median(hash_ms.clone()),
        "sha256": hash_value,
        "note": "真实后台流式读取/哈希；64 MiB ASCII 仅用于哈希吞吐与取消测试，字符数超限不用于正文索引"
    });
    let perf_path = dir.join("perf-metrics.json");
    let summary_path = dir.join("summary-tree-metrics.json");
    std::fs::write(&perf_path, serde_json::to_string_pretty(&metrics).unwrap()).unwrap();
    std::fs::write(&summary_path, serde_json::to_string_pretty(&summary_metrics).unwrap()).unwrap();
    eprintln!("R1 perf: {perf_path:?} summary: {summary_path:?}");
}
