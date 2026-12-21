//! Feature-gated release performance fixture for SP05. Run explicitly:
//!   cargo test --release --features smoke-index --bin aa_screenplay \
//!     -- --ignored sp05_million_char_performance --nocapture

use crate::index_store::{IndexStore, LocalBuildRequest};
use screenplay_core::source_index::summary::{
    INDEX_VERSION, MATERIAL_PROMPT_VERSION,
};
use std::path::PathBuf;
use std::time::Instant;

fn delivery_dir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/sp05-delivery");
    std::fs::create_dir_all(dir.join("fixtures")).unwrap();
    std::fs::create_dir_all(dir.join("logs")).unwrap();
    dir.canonicalize().unwrap_or(dir)
}

fn million_text() -> String {
    let mut text = String::with_capacity(3_300_000);
    for index in 1..=1000 {
        text.push_str(&format!("第{index}章 长夜卷宗{index}\n"));
        text.push_str(&format!(
            "这是第{index}章的故事。林夏与周沉在旧仓库里发现一枚失踪多年的玉佩，雨声落在窗棂上。\n"
        ));
        for paragraph in 0..16 {
            text.push_str(&format!(
                "第{index}章第{}段：灯火在长夜里微微摇晃，档案上的墨迹尚未干透，林夏把线索逐条记下，周沉在旁核对时间与地点，远处传来更声。\n",
                paragraph + 1
            ));
        }
        text.push('\n');
    }
    text
}

#[cfg(windows)]
fn process_memory() -> (u64, u64) {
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
    (counters.WorkingSetSize as u64, counters.PrivateUsage as u64)
}

#[test]
#[ignore = "百万字性能夹具，按报告中的显式命令运行"]
fn sp05_million_char_performance() {
    let dir = delivery_dir();
    let fixture = dir.join("fixtures/百万字长篇.txt");
    let text = million_text();
    std::fs::write(&fixture, text.as_bytes()).unwrap();
    assert!(text.chars().count() >= 1_000_000, "fixture chars {}", text.chars().count());
    let db = dir.join("fixtures/perf-index.sqlite3");
    for suffix in ["", "-wal", "-shm"] {
        let path = PathBuf::from(format!("{}{}", db.display(), suffix));
        if path.exists() {
            std::fs::remove_file(path).unwrap();
        }
    }
    let store = IndexStore::open(&db).unwrap();
    let started = Instant::now();
    let mut progress_calls = 0usize;
    let first = store
        .build_local(
            &LocalBuildRequest {
                document_id: "perf-doc",
                source_id: "src_0001",
                source_title: "百万字长篇",
                raw: text.as_bytes(),
                old: None,
                model: "local-performance-no-model",
                prompt_version: MATERIAL_PROMPT_VERSION,
                spec_version: INDEX_VERSION,
                chunk_chars: screenplay_core::source_index::DEFAULT_CHUNK_CHARS,
            },
            &|| false,
            &mut |_, _| progress_calls += 1,
        )
        .unwrap();
    let first_build_ms = started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(first.total_chapters, 1000);
    assert!(first.normalized_chars >= 1_000_000);
    let (ws_after_build, private_after_build) = process_memory();

    let open_started = Instant::now();
    let reopened_store = IndexStore::open(&db).unwrap();
    let runtime = reopened_store.load_runtime("perf-doc", &first.portable).unwrap();
    let reopen_ms = open_started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(runtime.chapters.len(), 1000);
    assert!(runtime.all_chunks().count() >= 1000);
    let (ws_after_reopen, private_after_reopen) = process_memory();

    let search_started = Instant::now();
    let hits = reopened_store.search_active("perf-doc", "玉佩 雨夜", 20).unwrap();
    let search_ms = search_started.elapsed().as_secs_f64() * 1000.0;
    assert!(!hits.is_empty());
    let sqlite_bytes = reopened_store.cache_size_bytes();

    let changed = text.replace(
        "这是第500章的故事。林夏与周沉在旧仓库里发现一枚失踪多年的玉佩，雨声落在窗棂上。",
        "这是第500章的故事。林夏与周沉在旧仓库里发现一枚带有暗格的玉佩，雨声落在窗棂上。",
    );
    assert_ne!(changed, text);
    let modified_started = Instant::now();
    let modified = store
        .build_local(
            &LocalBuildRequest {
                document_id: "perf-doc",
                source_id: "src_0001",
                source_title: "百万字长篇",
                raw: changed.as_bytes(),
                old: Some(&first.portable),
                model: "local-performance-no-model",
                prompt_version: MATERIAL_PROMPT_VERSION,
                spec_version: INDEX_VERSION,
                chunk_chars: screenplay_core::source_index::DEFAULT_CHUNK_CHARS,
            },
            &|| false,
            &mut |_, _| {},
        )
        .unwrap();
    let modified_ms = modified_started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(modified.modified_chapters, 1);
    assert_eq!(modified.added_chapters, 0);
    assert!(modified.reused_chapters >= 999, "reused {}", modified.reused_chapters);
    assert!(modified.rebuilt_chunks <= 2, "rebuilt chunks {}", modified.rebuilt_chunks);

    let inserted_text = format!("序章 新增前言\n这是插在最前面的一段全新文字，不影响旧章节。\n\n{changed}");
    let inserted_started = Instant::now();
    let inserted = store
        .build_local(
            &LocalBuildRequest {
                document_id: "perf-doc",
                source_id: "src_0001",
                source_title: "百万字长篇",
                raw: inserted_text.as_bytes(),
                old: Some(&modified.portable),
                model: "local-performance-no-model",
                prompt_version: MATERIAL_PROMPT_VERSION,
                spec_version: INDEX_VERSION,
                chunk_chars: screenplay_core::source_index::DEFAULT_CHUNK_CHARS,
            },
            &|| false,
            &mut |_, _| {},
        )
        .unwrap();
    let inserted_ms = inserted_started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(inserted.added_chapters, 1);
    assert_eq!(inserted.modified_chapters, 0);
    assert!(inserted.reused_chapters >= 1000, "reused {}", inserted.reused_chapters);
    assert!(inserted.rebuilt_chunks <= 2, "rebuilt chunks {}", inserted.rebuilt_chunks);

    // All unchanged old chapter keys survive front insertion.
    let inserted_runtime = store.load_runtime("perf-doc", &inserted.portable).unwrap();
    assert_eq!(inserted_runtime.chapters.len(), 1001);
    let old_first = first.portable.chapters.iter().find(|chapter| chapter.ordinal > 0).unwrap();
    assert!(inserted_runtime.chapter(&old_first.key).is_some());
    // Inserted preface itself is a new chunk; old chunks remain stable.
    assert!(inserted.portable.chapters.iter().any(|chapter| chapter.title.contains("新增前言")));

    let metrics = serde_json::json!({
        "fixture": fixture.to_string_lossy(),
        "original_chars": text.chars().count(),
        "file_bytes": text.len(),
        "chapters": first.total_chapters,
        "chunks": first.total_chunks,
        "first_index_ms": first_build_ms,
        "reopen_and_runtime_load_ms": reopen_ms,
        "sqlite_cache_bytes": sqlite_bytes,
        "search_ms": search_ms,
        "search_hits": hits.len(),
        "working_set_bytes_after_build": ws_after_build,
        "private_commit_bytes_after_build": private_after_build,
        "working_set_bytes_after_reopen": ws_after_reopen,
        "private_commit_bytes_after_reopen": private_after_reopen,
        "progress_callbacks": progress_calls,
        "modify_one_chapter": {
            "modified_chapters": modified.modified_chapters,
            "reused_chapters": modified.reused_chapters,
            "rebuilt_chunks": modified.rebuilt_chunks,
            "reused_chunks": modified.reused_chunks,
            "elapsed_ms": modified_ms,
        },
        "front_insert": {
            "added_chapters": inserted.added_chapters,
            "reused_chapters": inserted.reused_chapters,
            "rebuilt_chunks": inserted.rebuilt_chunks,
            "reused_chunks": inserted.reused_chunks,
            "elapsed_ms": inserted_ms,
        },
        "measurement_note": "Release test process; working set/private commit are GetProcessMemoryInfo at points, not peak. Timing is a single inline observation, not a guarantee."
    });
    let metrics_path = dir.join("perf-metrics.json");
    std::fs::write(&metrics_path, serde_json::to_string_pretty(&metrics).unwrap()).unwrap();
    eprintln!("{}", serde_json::to_string_pretty(&metrics).unwrap());
    assert!(modified_ms > 0.0 && inserted_ms > 0.0);
    // Leave the million-character fixture for reproducibility; do not leave a
    // huge WAL active. The cache remains a local file under target only.
    drop(runtime);
    drop(reopened_store);
}
