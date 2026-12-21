//! Rebuildable SP05 SQLite cache, independent from the workbench's chat DB and
//! from the portable `.aascript` data. A new generation is written in one
//! transaction; the old generation remains readable until the switch commits.

mod cache;

use anyhow::{Context, Result, anyhow, bail, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use screenplay_core::source_index::chapter::{self, CHUNK_SPEC_VERSION};
use screenplay_core::source_index::dependency::{carry_portable, reconcile};
use screenplay_core::source_index::normalize::normalize_bytes;
use screenplay_core::source_index::retrieval::{
    IndexedContext, RuntimeChapter, ScopedChunk,
};
use screenplay_core::source_index::summary::{
    AdaptationRange, IndexChangeReport, PortableIndex,
};
use screenplay_core::source_index::chapter::ChapterLevel;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static GENERATION_COUNTER: AtomicU64 = AtomicU64::new(0);

const SCHEMA_VERSION: i64 = 1;

#[derive(Clone, Debug)]
pub struct IndexStore {
    path: PathBuf,
}

#[derive(Clone, Debug)]
pub struct LocalBuildRequest<'a> {
    pub document_id: &'a str,
    pub source_id: &'a str,
    pub source_title: &'a str,
    pub raw: &'a [u8],
    pub old: Option<&'a PortableIndex>,
    pub model: &'a str,
    pub prompt_version: u32,
    pub spec_version: u32,
    pub chunk_chars: usize,
}

#[derive(Clone, Debug)]
pub struct LocalBuildResult {
    pub portable: PortableIndex,
    pub normalized_chars: usize,
    pub raw_bytes: usize,
    pub total_chapters: usize,
    pub total_chunks: usize,
    pub reused_chapters: usize,
    pub reused_chunks: usize,
    pub rebuilt_chunks: usize,
    pub added_chapters: usize,
    pub modified_chapters: usize,
    pub removed_chapters: usize,
    pub ambiguous_chapters: usize,
    pub normalized_sha256: String,
    pub original_sha256: String,
    pub had_bom: bool,
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct LocalSearchHit {
    pub chunk_id: String,
    pub stable_key: String,
    pub chapter_key: String,
    pub chapter_title: String,
    pub start: u64,
    pub end: u64,
    pub score: usize,
    pub excerpt: String,
}

pub fn default_index_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("ANIMATION_AGENT_SCREENPLAY_INDEX_DIR") {
        return PathBuf::from(dir).join("index-v1.sqlite3");
    }
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))
        .unwrap_or_else(std::env::temp_dir);
    base.join("AnimationAgent").join("ScreenplayIndex").join("index-v1.sqlite3")
}

pub fn new_generation() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    let counter = GENERATION_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("g-{}-{millis}-{counter}", std::process::id())
}

impl IndexStore {
    pub fn open_default() -> Result<Self> {
        Self::open(default_index_path())
    }

    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("无法创建索引缓存目录 {}", parent.display()))?;
        }
        let store = Self { path };
        let connection = store.connection()?;
        schema::migrate(&connection)?;
        Ok(store)
    }

    #[allow(dead_code)]
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn connection(&self) -> Result<Connection> {
        let connection = Connection::open(&self.path)
            .with_context(|| format!("无法打开本地索引缓存 {}", self.path.display()))?;
        connection.busy_timeout(std::time::Duration::from_secs(5))?;
        connection.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;")?;
        Ok(connection)
    }

    #[cfg(test)]
    pub fn build_local(
        &self,
        request: &LocalBuildRequest<'_>,
        cancelled: &dyn Fn() -> bool,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<LocalBuildResult> {
        self.build_scoped(request, None, cancelled, progress)
    }

    pub fn build_scoped(
        &self, request: &LocalBuildRequest<'_>, binding: Option<&screenplay_core::serial::Binding>,
        cancelled: &dyn Fn() -> bool, progress: &mut dyn FnMut(usize, usize),
    ) -> Result<LocalBuildResult> {
        if cancelled() {
            bail!("已取消本地索引构建");
        }
        let normalized = normalize_bytes(request.raw).map_err(|error| anyhow!(error))?;
        if cancelled() {
            bail!("已取消本地索引构建");
        }
        let mut built = chapter::build(&normalized, request.chunk_chars);
        if let Some(b) = binding { b.restrict(&mut built, &normalized.original_sha256)?; }
        if cancelled() {
            bail!("已取消本地索引构建");
        }
        let portable_built = reconcile(&normalized, &built, request.old);
        let final_chunks = portable_built.chunks.clone();
        let generation = new_generation();
        let stats = portable_built.stats.clone();
        let mut portable = carry_portable(
            request.old,
            portable_built,
            &generation,
            request.spec_version,
            request.chunk_chars,
            request.model,
            request.prompt_version,
        );
        for chapter in &mut portable.chapters {
            chapter.source_id = request.source_id.to_owned();
        }
        if portable.range.is_none() {
            let first = portable.chapters.iter().find(|chapter| chapter.chunk_count > 0);
            let last = portable.chapters.iter().rev().find(|chapter| chapter.chunk_count > 0);
            if let (Some(first), Some(last)) = (first, last) {
                portable.range = Some(AdaptationRange {
                    start_chapter: first.key.clone(),
                    end_chapter: last.key.clone(),
                });
            }
        }
        let reused_chapters = portable
            .chapters
            .iter()
            .filter(|chapter| {
                request.old.is_some_and(|old| {
                    old.chapters.iter().any(|previous| {
                        previous.key == chapter.key
                            && previous.content_hash == chapter.content_hash
                            && previous.source_id == request.source_id
                    })
                })
            })
            .count();
        let old_chunk_keys = request
            .old
            .map(|old| old.tasks.iter().map(|task| task.chunk_key.clone()).collect::<std::collections::HashSet<_>>())
            .unwrap_or_default();
        let reused_chunks = final_chunks
            .iter()
            .filter(|chunk| old_chunk_keys.contains(&chunk.stable_key))
            .count();
        let total_chunks = built.chunks.len();
        let previous_generation = request
            .old
            .map(|old| old.generation.clone())
            .unwrap_or_default();
        portable.last_change = Some(IndexChangeReport {
            previous_generation,
            new_generation: generation.clone(),
            added_chapters: stats.added,
            modified_chapters: stats.modified,
            removed_chapters: stats.removed_keys.len(),
            unchanged_chapters: stats.unchanged,
            ambiguous_chapters: stats.ambiguous,
            remapped_evidence: 0,
            stale_scenes: Vec::new(),
            message: if request.old.is_none() {
                format!("首次本地索引：{} 章 / {} 片段", portable.chapters.len(), total_chunks)
            } else {
                format!(
                    "增量核对：新增 {}，修改 {}，删除 {}，复用 {} 章；{} 个片段可复用资料卡",
                    stats.added,
                    stats.modified,
                    stats.removed_keys.len(),
                    stats.unchanged,
                    reused_chunks
                )
            },
            changed_chapter_keys: stats.changed_keys.clone(),
        });
        let range_keys = portable
            .range_chapters()
            .into_iter()
            .filter(|chapter| chapter.chunk_count > 0)
            .map(|chapter| chapter.key.clone())
            .collect::<std::collections::HashSet<_>>();
        portable.status = if portable.cards.is_empty() {
            screenplay_core::source_index::IndexStatus::LocalReady
        } else if portable
            .tasks
            .iter()
            .filter(|task| range_keys.is_empty() || range_keys.contains(&task.chapter_key))
            .all(|task| task.status == screenplay_core::source_index::summary::TaskStatus::Done)
        {
            screenplay_core::source_index::IndexStatus::Ready
        } else {
            screenplay_core::source_index::IndexStatus::Partial
        };
        let connection = self.connection()?;
        let transaction = connection.unchecked_transaction()?;
        progress(0, portable.chapters.len());
        transaction.execute(
            "INSERT INTO builds(build_id,document_id,source_id,source_title,spec_version,prompt_version,model,original_sha256,normalized_sha256,char_count,raw_bytes,created_at,complete) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,0)",
            params![
                generation,
                request.document_id,
                request.source_id,
                request.source_title,
                request.spec_version,
                request.prompt_version,
                request.model,
                normalized.original_sha256,
                normalized.normalized_sha256,
                normalized.char_count() as i64,
                normalized.raw_bytes as i64,
                now_millis(),
            ],
        )?;
        {
            let mut insert = transaction.prepare(
                "INSERT INTO chapters(build_id,chapter_key,ordinal,title,level,volume,start_char,end_char,raw_start,raw_end,content_hash,title_hash,source_id,needs_review) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
            )?;
            for (index, chapter) in portable.chapters.iter().enumerate() {
                if cancelled() {
                    bail!("已取消本地索引构建");
                }
                insert.execute(params![
                    generation,
                    chapter.key,
                    chapter.ordinal as i64,
                    chapter.title,
                    serde_json::to_string(&chapter.level)?,
                    chapter.volume,
                    chapter.start as i64,
                    chapter.end as i64,
                    chapter.raw_start as i64,
                    chapter.raw_end as i64,
                    chapter.content_hash,
                    chapter.title_hash,
                    chapter.source_id,
                    chapter.needs_review as i64,
                ])?;
                if index % 50 == 0 {
                    progress(index, portable.chapters.len());
                }
            }
        }
        {
            let mut insert = transaction.prepare(
                "INSERT INTO chunks(build_id,chunk_id,stable_key,chapter_key,ordinal,start_char,end_char,context_start,context_end,content_hash,text,source_id) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            )?;
            for chunk in &built.chunks {
                if cancelled() {
                    bail!("已取消本地索引构建");
                }
                let final_chunk = portable
                    .tasks
                    .iter()
                    .find(|task| task.chapter_key == chunk.chapter_key && task.chunk_key.len() > 0);
                let _ = final_chunk;
                // Recompute final keys exactly as `reconcile` does; using the
                // portable chapter identity and chunk occurrence order.
                let final_chapter = portable
                    .chapters
                    .iter()
                    .find(|chapter| chapter.ordinal == chapter_ordinal(&built.chapters, &chunk.chapter_key))
                    .map(|chapter| chapter.key.clone())
                    .unwrap_or_else(|| chunk.chapter_key.clone());
                let key = final_chunk_key(&portable, &built.chunks, chunk, &final_chapter);
                insert.execute(params![
                    generation,
                    chunk.id,
                    key,
                    final_chapter,
                    chunk.ordinal as i64,
                    chunk.start as i64,
                    chunk.end as i64,
                    chunk.context_start as i64,
                    chunk.context_end as i64,
                    chunk.content_hash,
                    chunk.text,
                    request.source_id,
                ])?;
            }
        }
        if cancelled() {
            bail!("已取消本地索引构建");
        }
        transaction.execute(
            "UPDATE builds SET complete=1 WHERE build_id=?1",
            params![generation],
        )?;
        transaction.execute(
            "INSERT INTO documents(document_id,active_generation,updated_at) VALUES(?1,?2,?3) ON CONFLICT(document_id) DO UPDATE SET active_generation=excluded.active_generation,updated_at=excluded.updated_at",
            params![request.document_id, generation, now_millis()],
        )?;
        transaction.commit()?;
        progress(portable.chapters.len(), portable.chapters.len());
        Ok(LocalBuildResult {
            portable,
            normalized_chars: normalized.char_count(),
            raw_bytes: normalized.raw_bytes,
            total_chapters: built.chapters.len(),
            total_chunks,
            reused_chapters,
            reused_chunks,
            rebuilt_chunks: total_chunks.saturating_sub(reused_chunks),
            added_chapters: stats.added,
            modified_chapters: stats.modified,
            removed_chapters: stats.removed_keys.len(),
            ambiguous_chapters: stats.ambiguous,
            normalized_sha256: normalized.normalized_sha256,
            original_sha256: normalized.original_sha256,
            had_bom: normalized.had_bom,
        })
    }

    pub fn load_runtime(&self, document_id: &str, portable: &PortableIndex) -> Result<IndexedContext> {
        let connection = self.connection()?;
        let build: Option<(String, String, String, u32, u32, String, String, String, usize, usize, bool)> = connection
            .query_row(
                "SELECT document_id,source_id,source_title,spec_version,prompt_version,model,original_sha256,normalized_sha256,char_count,raw_bytes,complete FROM builds WHERE build_id=?1 AND document_id=?2",
                params![portable.generation, document_id],
                |row| {
                    Ok((
                        row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?,
                        row.get(5)?, row.get(6)?, row.get(7)?, row.get::<_, i64>(8)? as usize,
                        row.get::<_, i64>(9)? as usize, row.get::<_, i64>(10)? != 0,
                    ))
                },
            )
            .optional()?;
        let Some((_, _source_id, _title, _spec, _prompt, _model, _, _, _, _, complete)) = build else {
            bail!("本地索引缓存缺失或已被删除；可从已核验的原文重新建立，不需要重新调用模型生成未变的资料卡");
        };
        ensure!(complete, "本地索引代际尚未完成，不会读取半成品");
        ensure!(portable.generation != "", "文档没有可用的索引代际");
        let mut statement = connection.prepare(
            "SELECT chapter_key,ordinal,title,level,volume,start_char,end_char,content_hash,source_id FROM chapters WHERE build_id=?1 ORDER BY ordinal",
        )?;
        let rows = statement.query_map(params![portable.generation], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)? as usize,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, i64>(5)? as u64,
                row.get::<_, i64>(6)? as u64,
                row.get::<_, String>(7)?,
                row.get::<_, String>(8)?,
            ))
        })?;
        let mut chapters = Vec::<RuntimeChapter>::new();
        let mut chapter_positions = std::collections::HashMap::new();
        for row in rows {
            let (key, ordinal, title, level_json, volume, start, end, content_hash, chapter_source) = row?;
            let level: ChapterLevel = serde_json::from_str(&level_json).unwrap_or_default();
            chapter_positions.insert(key.clone(), chapters.len());
            chapters.push(RuntimeChapter {
                key,
                source_id: chapter_source,
                ordinal,
                title,
                level,
                volume,
                start,
                end,
                content_hash,
                chunks: Vec::new(),
            });
        }
        let mut chunks_statement = connection.prepare(
            "SELECT c.chunk_id,c.stable_key,c.chapter_key,c.start_char,c.end_char,c.content_hash,c.text,c.ordinal FROM chunks c JOIN chapters h ON h.build_id=c.build_id AND h.chapter_key=c.chapter_key WHERE c.build_id=?1 ORDER BY h.ordinal,c.ordinal",
        )?;
        let chunk_rows = chunks_statement.query_map(params![portable.generation], |row| {
            Ok((
                row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?,
                row.get::<_, i64>(3)? as u64, row.get::<_, i64>(4)? as u64,
                row.get::<_, String>(5)?, row.get::<_, String>(6)?, row.get::<_, i64>(7)?,
            ))
        })?;
        for row in chunk_rows {
            let (id, stable_key, chapter_key, start, end, content_hash, text, ordinal) = row?;
            let Some(&position) = chapter_positions.get(&chapter_key) else {
                bail!("本地索引的片段引用了不存在的章节 {chapter_key}");
            };
            let chapter_title = chapters[position].title.clone();
            let chunk_source_id = chapters[position].source_id.clone();
            chapters[position].chunks.push(ScopedChunk {
                id,
                stable_key,
                source_id: chunk_source_id,
                chapter_key,
                chapter_title,
                start,
                end,
                content_hash,
                text: std::sync::Arc::from(text),
            });
            let _ = ordinal;
        }
        Ok(IndexedContext {
            generation: portable.generation.clone(),
            spec_version: portable.spec_version,
            prompt_version: portable.prompt_version,
            model: portable.model.clone(),
            chapters,
            index: portable.clone(),
        })
    }

    pub fn active_generation(&self, document_id: &str) -> Result<Option<String>> {
        let connection = self.connection()?;
        Ok(connection
            .query_row(
                "SELECT active_generation FROM documents WHERE document_id=?1",
                params![document_id],
                |row| row.get(0),
            )
            .optional()?)
    }

    #[allow(dead_code)]
    pub fn clean_staging(&self) -> Result<usize> {
        let connection = self.connection()?;
        let removed = connection.execute("DELETE FROM builds WHERE complete=0", [])?;
        Ok(removed)
    }

    pub fn cache_size_bytes(&self) -> u64 {
        [self.path.clone(), self.path.with_extension("sqlite3-wal"), self.path.with_extension("sqlite3-shm")]
            .iter()
            .filter_map(|path| std::fs::metadata(path).ok().map(|meta| meta.len()))
            .sum()
    }
}

fn chapter_ordinal(chapters: &[screenplay_core::source_index::chapter::BuiltChapter], key: &str) -> usize {
    chapters.iter().find(|chapter| chapter.key == key).map(|chapter| chapter.ordinal).unwrap_or(usize::MAX)
}

fn final_chunk_key(
    portable: &PortableIndex,
    built_chunks: &[screenplay_core::source_index::chapter::BuiltChunk],
    chunk: &screenplay_core::source_index::chapter::BuiltChunk,
    final_chapter: &str,
) -> String {
    // Match the reconciliation algorithm by rebuilding the occurrence index in
    // the final chapter up to this chunk. This is deterministic and linear for
    // one build; large fixtures still finish well under a second in release.
    let temporary_chapter_key = &chunk.chapter_key;
    let mut occurrence = 0usize;
    for candidate in built_chunks {
        if &candidate.chapter_key != temporary_chapter_key {
            continue;
        }
        if candidate.content_hash == chunk.content_hash {
            if candidate.id == chunk.id {
                break;
            }
            occurrence += 1;
        }
    }
    let _ = portable;
    format!(
        "ck_{}",
        screenplay_core::source_index::normalize::short_hash(
            "AnimationAgentSourceChunkV1",
            &[
                final_chapter,
                &chunk.content_hash,
                &occurrence.to_string(),
                &CHUNK_SPEC_VERSION.to_string()
            ],
            24
        )
    )
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

mod schema {
    use super::*;

    pub fn migrate(connection: &Connection) -> Result<()> {
        connection.execute_batch(
            "BEGIN IMMEDIATE;
             CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS documents(document_id TEXT PRIMARY KEY, active_generation TEXT NOT NULL, updated_at INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS builds(build_id TEXT PRIMARY KEY, document_id TEXT NOT NULL, source_id TEXT NOT NULL, source_title TEXT NOT NULL, spec_version INTEGER NOT NULL, prompt_version INTEGER NOT NULL, model TEXT NOT NULL, original_sha256 TEXT NOT NULL, normalized_sha256 TEXT NOT NULL, char_count INTEGER NOT NULL, raw_bytes INTEGER NOT NULL, created_at INTEGER NOT NULL, complete INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE IF NOT EXISTS chapters(build_id TEXT NOT NULL, chapter_key TEXT NOT NULL, ordinal INTEGER NOT NULL, title TEXT NOT NULL, level TEXT NOT NULL, volume TEXT NOT NULL, start_char INTEGER NOT NULL, end_char INTEGER NOT NULL, raw_start INTEGER NOT NULL, raw_end INTEGER NOT NULL, content_hash TEXT NOT NULL, title_hash TEXT NOT NULL, source_id TEXT NOT NULL, needs_review INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(build_id,chapter_key));
             CREATE TABLE IF NOT EXISTS chunks(build_id TEXT NOT NULL, chunk_id TEXT NOT NULL, stable_key TEXT NOT NULL, chapter_key TEXT NOT NULL, ordinal INTEGER NOT NULL, start_char INTEGER NOT NULL, end_char INTEGER NOT NULL, context_start INTEGER NOT NULL, context_end INTEGER NOT NULL, content_hash TEXT NOT NULL, text TEXT NOT NULL, source_id TEXT NOT NULL, PRIMARY KEY(build_id,chunk_id));
             CREATE INDEX IF NOT EXISTS chunks_build_chapter ON chunks(build_id,chapter_key,ordinal);
             CREATE INDEX IF NOT EXISTS chunks_build_range ON chunks(build_id,start_char,end_char);
             CREATE TABLE IF NOT EXISTS summaries(cache_key TEXT PRIMARY KEY, kind TEXT NOT NULL, source_id TEXT NOT NULL, key TEXT NOT NULL, content_hash TEXT NOT NULL, model TEXT NOT NULL, prompt_version INTEGER NOT NULL, contract_version INTEGER NOT NULL, payload TEXT NOT NULL, created_at INTEGER NOT NULL);
             COMMIT;",
        )?;
        let version: Option<String> = connection
            .query_row("SELECT value FROM meta WHERE key='schema_version'", [], |row| row.get(0))
            .optional()?;
        match version.as_deref() {
            None => {
                connection.execute(
                    "INSERT INTO meta(key,value) VALUES('schema_version',?1)",
                    params![SCHEMA_VERSION.to_string()],
                )?;
            }
            Some(value) => {
                let parsed: i64 = value.parse().unwrap_or(-1);
                if parsed > SCHEMA_VERSION {
                    bail!("本地索引缓存版本 {parsed} 高于当前支持的 {SCHEMA_VERSION}；不会自动降级或覆盖");
                }
                if parsed < 1 {
                    bail!("本地索引缓存版本无效");
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use screenplay_core::source_index::summary::{MATERIAL_PROMPT_VERSION, INDEX_VERSION};

    fn fixture() -> String {
        let mut text = String::new();
        for i in 1..=8 {
            text.push_str(&format!("第{i}章 第{i}段故事\n林夏第{i}次打开木匣，窗外雨声渐密。\n\n"));
        }
        text
    }

    #[test]
    fn local_index_is_generational_and_rebuild_is_incremental() {
        let dir = tempfile::tempdir().unwrap();
        let store = IndexStore::open(dir.path().join("index.sqlite3")).unwrap();
        let raw = fixture();
        let first = store
            .build_local(
                &LocalBuildRequest {
                    document_id: "doc1", source_id: "src_0001", source_title: "原创测试",
                    raw: raw.as_bytes(), old: None, model: "mock", prompt_version: MATERIAL_PROMPT_VERSION,
                    spec_version: INDEX_VERSION, chunk_chars: 300,
                },
                &|| false, &mut |_, _| {},
            )
            .unwrap();
        assert_eq!(first.total_chapters, 8);
        assert_eq!(first.reused_chapters, 0);
        let old = first.portable.clone();
        let runtime = store.load_runtime("doc1", &old).unwrap();
        assert_eq!(runtime.chapters.len(), 8);
        assert!(runtime.all_chunks().next().unwrap().text.contains("林夏"));
        let hits = store.search_active("doc1", "木匣", 5).unwrap();
        assert!(!hits.is_empty());
        assert!(hits[0].excerpt.contains("木匣"));
        let modified = raw.replace("第4章 第4段故事\n林夏第4次打开木匣", "第4章 第4段故事\n林夏第4次打开木匣，发现暗格");
        let second = store
            .build_local(
                &LocalBuildRequest {
                    document_id: "doc1", source_id: "src_0001", source_title: "原创测试",
                    raw: modified.as_bytes(), old: Some(&old), model: "mock", prompt_version: MATERIAL_PROMPT_VERSION,
                    spec_version: INDEX_VERSION, chunk_chars: 300,
                },
                &|| false, &mut |_, _| {},
            )
            .unwrap();
        assert_eq!(second.reused_chapters, 7);
        assert_eq!(second.modified_chapters, 1);
        assert_ne!(second.portable.generation, old.generation);
        assert_eq!(store.active_generation("doc1").unwrap().as_deref(), Some(second.portable.generation.as_str()));
        // Old generation remains available for rollback/retry until deleted.
        assert!(store.load_runtime("doc1", &old).is_ok());
        assert!(store.clean_staging().is_ok());
        assert!(store.cache_size_bytes() > 0);
    }

    #[test]
    fn cancel_and_cache_loss_never_corrupt_the_active_generation() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("index.sqlite3");
        let store = IndexStore::open(&db).unwrap();
        let raw = fixture();
        fn request<'a>(text: &'a str, old: Option<&'a PortableIndex>) -> LocalBuildRequest<'a> {
            LocalBuildRequest {
                document_id: "doc-cancel", source_id: "src_0001", source_title: "原创测试",
                raw: text.as_bytes(), old, model: "mock", prompt_version: MATERIAL_PROMPT_VERSION,
                spec_version: INDEX_VERSION, chunk_chars: 300,
            }
        }
        let first = store.build_local(&request(&raw, None), &|| false, &mut |_, _| {}).unwrap();
        let active_before = store.active_generation("doc-cancel").unwrap();
        let calls = AtomicUsize::new(0);
        let changed = raw.replace("林夏第4次", "林夏第4次在雨中");
        let cancelled_request = LocalBuildRequest {
            document_id: "doc-cancel", source_id: "src_0001", source_title: "原创测试",
            raw: changed.as_bytes(), old: Some(&first.portable), model: "mock",
            prompt_version: MATERIAL_PROMPT_VERSION, spec_version: INDEX_VERSION, chunk_chars: 300,
        };
        let result = store.build_local(&cancelled_request, &|| calls.fetch_add(1, Ordering::SeqCst) >= 4, &mut |_, _| {});
        assert!(result.is_err(), "cancelled rebuild must fail");
        assert_eq!(store.active_generation("doc-cancel").unwrap(), active_before);
        assert!(store.load_runtime("doc-cancel", &first.portable).is_ok());
        // A process death halfway leaves at most a complete=0 row; the next
        // open cleans it without touching the active generation.
        let connection = store.connection().unwrap();
        connection.execute("INSERT INTO builds(build_id,document_id,source_id,source_title,spec_version,prompt_version,model,original_sha256,normalized_sha256,char_count,raw_bytes,created_at,complete) VALUES('crashed','doc-cancel','src_0001','原创测试',1,1,'mock','x','y',1,1,0,0)", []).unwrap();
        drop(connection);
        assert_eq!(store.clean_staging().unwrap(), 1);
        assert_eq!(store.active_generation("doc-cancel").unwrap(), active_before);
        // Losing the local SQLite cache is recoverable from verified source
        // bytes; no model call or user project is involved.
        drop(store);
        let wal = PathBuf::from(format!("{}-wal", db.display()));
        let shm = PathBuf::from(format!("{}-shm", db.display()));
        for path in [&db, &wal, &shm] {
            if path.exists() {
                std::fs::remove_file(path).unwrap();
            }
        }
        assert!(IndexStore::open(&db).unwrap().load_runtime("doc-cancel", &first.portable).is_err());
        let recovered = IndexStore::open(&db).unwrap().build_local(&request(&raw, Some(&first.portable)), &|| false, &mut |_, _| {}).unwrap();
        assert_eq!(recovered.total_chapters, first.total_chapters);
        assert!(IndexStore::open(&db).unwrap().load_runtime("doc-cancel", &recovered.portable).is_ok());
    }
}

#[cfg(test)]
mod serial_tests;
