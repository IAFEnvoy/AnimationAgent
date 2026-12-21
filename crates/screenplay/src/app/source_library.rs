//! SP05 source-library panel, local index actions, consent flow and event
//! application. Rendering is bounded to visible chapter rows and one chunk
//! preview; full-source parsing and hashing happen in `source_jobs`.

use super::source_jobs::{
    self, IndexJobEvent, JobKind, LocalMetrics, MaterialConsent, VerifyIntent, VerifyPurpose,
    acknowledge_checkpoint, spawn_cache_load, spawn_local_index, spawn_material_job,
};
use super::source_verify::spawn_verification;
use super::*;
use screenplay_core::source_index::dependency::relocate_persisted_evidence;
use screenplay_core::source_index::summary::{IndexStatus, PortableIndex, TaskStatus};
use screenplay_core::workflow::material::material_cache_key;

impl ScreenplayApp {
    pub(super) fn reset_library_for_document(&mut self) {
        self.library.reset_for_document();
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let portable = session.document().sources.index.clone();
        if portable.generation.trim().is_empty() {
            return;
        }
        let document_id = session.document().header().id.clone();
        match spawn_cache_load(&mut self.library, &document_id, portable) {
            Ok(()) => self.library.notice = Some("正在后台载入应用本地索引缓存；不读取外部来源路径，不自动请求模型".into()),
            Err(error) => self.library.notice = Some(format!("本地索引缓存暂不可用：{error:#}；可核对来源或载入缓存重试")),
        }
    }

    pub(super) fn poll_source_library(&mut self, ctx: &e::Context) {
        let mut events = Vec::new();
        if let Some(receiver) = self.library.receiver.as_ref() {
            while let Ok(event) = receiver.try_recv() {
                events.push(event);
            }
        }
        for event in events {
            self.handle_index_event(event, ctx);
        }
        if self.library.running() {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }
    }

    fn handle_index_event(&mut self, event: IndexJobEvent, ctx: &e::Context) {
        let Some(job) = self.library.job.as_ref() else {
            return;
        };
        let job_id = job.id;
        let kind = job.kind;
        let doc_id = job.document_id.clone();
        let current_doc = self
            .session
            .as_ref()
            .map(|session| session.document().header().id.clone())
            .unwrap_or_default();
        let event_job = match &event {
            IndexJobEvent::Progress { job_id, .. }
            | IndexJobEvent::LocalDone { job_id, .. }
            | IndexJobEvent::MaterialProgress { job_id, .. }
            | IndexJobEvent::VerifyProgress { job_id, .. }
            | IndexJobEvent::Verified { job_id, .. }
            | IndexJobEvent::CacheLoaded { job_id, .. }
            | IndexJobEvent::Checkpoint { job_id, .. }
            | IndexJobEvent::MaterialDone { job_id, .. }
            | IndexJobEvent::Failed { job_id, .. }
            | IndexJobEvent::Cancelled { job_id, .. } => *job_id,
        };
        let (event_doc, checkpoint_ack) = match &event {
            IndexJobEvent::Progress { document_id, .. }
            | IndexJobEvent::LocalDone { document_id, .. }
            | IndexJobEvent::MaterialProgress { document_id, .. }
            | IndexJobEvent::VerifyProgress { document_id, .. }
            | IndexJobEvent::Verified { document_id, .. }
            | IndexJobEvent::CacheLoaded { document_id, .. }
            | IndexJobEvent::Checkpoint { document_id, .. }
            | IndexJobEvent::MaterialDone { document_id, .. }
            | IndexJobEvent::Failed { document_id, .. }
            | IndexJobEvent::Cancelled { document_id, .. } => (
                document_id.clone(),
                if let IndexJobEvent::Checkpoint { ack, .. } = &event {
                    Some(ack.clone())
                } else {
                    None
                },
            ),
        };
        if !source_jobs::index_event_matches(
            event_job,
            &event_doc,
            job_id,
            &doc_id,
            &current_doc,
        ) {
            if let Some(ack) = checkpoint_ack {
                acknowledge_checkpoint(&ack);
            }
            return;
        }
        match event {
            IndexJobEvent::Progress { done, total, message, .. } => {
                self.library.progress_done = done;
                self.library.progress_total = total;
                self.library.progress_message = message;
                if kind == JobKind::LocalIndex {
                    self.library.material.message = self.library.progress_message.clone();
                }
            }
            IndexJobEvent::LocalDone { document_id, result, runtime, elapsed_ms, .. } => {
                self.library.job = None;
                self.apply_local_done(&document_id, *result, runtime, elapsed_ms);
            }
            IndexJobEvent::MaterialProgress { progress, .. } => {
                self.library.progress_done = progress.done;
                self.library.progress_total = progress.total;
                self.library.progress_message = progress.message.clone();
                self.library.material = progress;
            }
            IndexJobEvent::VerifyProgress {
                file_name, done, total, files_done, files_total, ..
            } => {
                let verify = self.library.verify.get_or_insert_with(Default::default);
                verify.file_name = file_name;
                verify.done_bytes = done;
                verify.total_bytes = total;
                verify.files_done = files_done;
                verify.files_total = files_total;
                self.library.progress_message = format!(
                    "正在校验来源「{}」：{:.1} / {:.1} MiB（后台流式 SHA-256）",
                    verify.file_name,
                    done as f64 / 1_048_576.0,
                    total as f64 / 1_048_576.0
                );
            }
            IndexJobEvent::Verified { purpose, .. } => {
                self.library.job = None;
                self.library.verify = None;
                let Some(intent) = self.library.verify_intent.take() else {
                    self.library.error = Some("来源校验完成但缺少对应操作上下文，未开始外发".into());
                    return;
                };
                if intent.purpose != purpose {
                    self.library.error = Some("来源校验目的与当前操作不一致，未开始外发".into());
                    return;
                }
                self.complete_verification(intent, ctx);
                return;
            }
            IndexJobEvent::CacheLoaded { runtime, .. } => {
                self.library.job = None;
                self.library.runtime = Some(runtime);
                self.library.error = None;
                self.library.notice = Some("已从应用本地缓存载入索引；未读取外部来源文件，也未发起模型请求".into());
                self.ensure_library_selection();
            }
            IndexJobEvent::Checkpoint {
                portable, done, total, reused, rebuilt, failed, message, ack, ..
            } => {
                let applied = self.apply_library_document_with_portable(portable.clone(), "资料整理检查点已保存");
                if applied {
                    if !self.library.runtime.is_some() {
                        let _ = self.library.refresh_cache_runtime(&doc_id, &portable);
                    }
                    self.library.material = source_jobs::MaterialProgress {
                        running: true,
                        total,
                        done,
                        reused,
                        rebuilt,
                        failed,
                        message: message.clone(),
                        elapsed_ms: self
                            .library
                            .job
                            .as_ref()
                            .map(|job| job.started.elapsed().as_secs_f64() * 1000.0)
                            .unwrap_or(0.0),
                        ..Default::default()
                    };
                    self.library.progress_done = done;
                    self.library.progress_total = total;
                    self.library.progress_message = message;
                } else if let Some(job) = &self.library.job {
                    // A failed checkpoint save must stop further paid work.
                    job.cancel.store(true, Ordering::SeqCst);
                }
                acknowledge_checkpoint(&ack);
            }
            IndexJobEvent::MaterialDone {
                portable, done, total, reused, rebuilt, failed, elapsed_ms, message, ..
            } => {
                let started = self.library.job.as_ref().map(|job| job.started.elapsed().as_secs_f64() * 1000.0).unwrap_or(elapsed_ms);
                self.library.job = None;
                self.finish_material(portable, done, total, reused, rebuilt, failed, started, message);
            }
            IndexJobEvent::Failed { message, .. } => {
                self.library.job = None;
                self.library.material.running = false;
                self.library.verify = None;
                self.library.verify_intent = None;
                self.library.runtime = if kind == JobKind::LoadCache { None } else { self.library.runtime.take() };
                self.library.error = Some(message.clone());
                self.library.notice = None;
                self.library.material.message = message.clone();
                if kind == JobKind::LocalIndex {
                    self.status = "本地索引未切换：旧索引/正式稿保持可用".into();
                }
            }
            IndexJobEvent::Cancelled { portable, message, .. } => {
                self.library.job = None;
                self.library.material.running = false;
                self.library.verify = None;
                self.library.verify_intent = None;
                if let Some(portable) = portable {
                    let _ = self.apply_library_document_with_portable(portable, &message);
                }
                self.library.notice = Some(message);
            }
        }
        ctx.request_repaint();
    }

    fn complete_verification(&mut self, intent: VerifyIntent, ctx: &e::Context) {
        let Some(session) = self.session.as_ref() else {
            self.library.error = Some("校验完成时当前文档已关闭；结果已丢弃，未开始外发".into());
            return;
        };
        let index = &session.document().sources.index;
        let current_model = self
            .chats
            .usable_capability()
            .map(|capability| capability.model.clone())
            .unwrap_or_default();
        if session.document().header().id != intent.document_id
            || index.generation != intent.generation
            || index.range != intent.range
            || current_model != intent.model
        {
            self.library.error = Some(
                "来源校验期间文档、索引代际、章节范围或模型配置已变化；旧校验结果已丢弃，请重新确认外发，未发出模型请求"
                    .into(),
            );
            return;
        }
        if let Some(consent) = &intent.consent
            && (consent.document_id != intent.document_id
                || consent.generation != intent.generation
                || consent.range != intent.range
                || consent.model != intent.model)
        {
            self.library.error = Some("外发确认上下文已变化；未发出模型请求，请重新确认".into());
            return;
        }
        self.library.error = None;
        match intent.purpose {
            VerifyPurpose::OpenMaterialConsent => {
                self.request_material_start_inner(ctx, true);
            }
            VerifyPurpose::ConfirmMaterial => {
                if let Some(consent) = intent.consent {
                    self.start_material_after_verify(ctx, consent);
                } else {
                    self.library.error = Some("缺少已确认的外发上下文；未发出请求".into());
                }
            }
            VerifyPurpose::StartWorkflow => {
                self.request_workflow_start_after_verify(ctx);
            }
        }
    }

    fn apply_library_document_with_portable(&mut self, portable: PortableIndex, message: &str) -> bool {
        let Some(session) = self.session.as_ref() else {
            self.library.error = Some("当前没有打开的剧本".into());
            return false;
        };
        if session.is_read_only() {
            self.library.error = Some("当前文档只读，不能写回索引检查点；可载入缓存查看，正式稿未改变".into());
            return false;
        }
        let mut next = session.document().clone();
        next.sources.index = portable;
        next.header_mut().input.ingest = if next.sources.index.groups.is_empty() {
            IngestPath::Indexed
        } else {
            IngestPath::Hierarchical
        };
        self.commit_library_document(next, message)
    }

    fn commit_library_document(&mut self, next: Aascript, message: &str) -> bool {
        let doc_id = next.header().id.clone();
        let Some(session) = self.session.as_mut() else {
            return false;
        };
        if session.document().header().id != doc_id {
            self.library.error = Some("文档已切换，迟到索引结果已丢弃".into());
            return false;
        }
        if session.is_read_only() {
            self.library.error = Some("当前文档只读，未写回索引状态".into());
            return false;
        }
        let result = if session.path().is_some() {
            session.commit_prepared(next).map_err(|error| format!("{error:#}"))
        } else {
            *session.document_mut() = next;
            self.dirty = true;
            Ok(())
        };
        match result {
            Ok(()) => {
                if self.session.as_ref().is_some_and(|session| session.path().is_some()) {
                    self.dirty = false;
                }
                self.status = message.to_owned();
                self.library.error = None;
                true
            }
            Err(error) => {
                self.library.error = Some(format!("保存索引检查点失败：{error}；未继续后续请求"));
                false
            }
        }
    }

    fn apply_local_done(
        &mut self,
        document_id: &str,
        result: crate::index_store::LocalBuildResult,
        runtime: Arc<screenplay_core::source_index::IndexedContext>,
        elapsed_ms: f64,
    ) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        if session.document().header().id != document_id {
            return;
        }
        if session.is_read_only() {
            self.library.error = Some("当前文档只读，本地索引已生成但无法写入设计稿状态；未改变正式稿或旧索引".into());
            return;
        }
        let mut next = session.document().clone();
        let had_old = !next.sources.index.generation.is_empty();
        next.sources.index = result.portable.clone();
        let source_id = next
            .sources
            .index
            .chapters
            .first()
            .map(|chapter| chapter.source_id.clone())
            .unwrap_or_default();
        let updated_reference = next
            .sources
            .materials
            .iter()
            .find(|material| material.id == source_id)
            .and_then(|material| material.external_reference.clone());
        if let Some(material) = next
            .sources
            .materials
            .iter_mut()
            .find(|material| material.id == source_id)
        {
            material.char_count = Some(result.normalized_chars as u64);
            material.extra.insert("normalizedSha256".into(), serde_json::Value::String(result.normalized_sha256.clone()));
            material.extra.insert("originalSha256".into(), serde_json::Value::String(result.original_sha256.clone()));
            material.extra.insert("hadBom".into(), serde_json::Value::Bool(result.had_bom));
            material.extra.insert("encoding".into(), serde_json::Value::String("utf-8".into()));
        }
        if let Some(reference_id) = updated_reference
            && let Some(reference) = next.references.files.iter_mut().find(|item| item.id == reference_id)
        {
            reference.sha256 = result.original_sha256.clone();
            reference.size = result.raw_bytes as u64;
        }
        next.header_mut().input.ingest = if next.sources.index.groups.is_empty() {
            IngestPath::Indexed
        } else {
            IngestPath::Hierarchical
        };
        let mut relocation_summary = String::new();
        if had_old {
            match relocate_persisted_evidence(&next, &runtime) {
                Ok(report) => {
                    match wf::invalidate_source_scenes(
                        &report.document,
                        &report.affected_scenes,
                        "来源内容变化后，以下场次的原文证据无法通过唯一逐字重定位；旧账本不再作为有效上下文，其他场次保留。",
                    ) {
                        Ok((mut invalidated, invalidation)) => {
                            if let Some(change) = invalidated.sources.index.last_change.as_mut() {
                                change.remapped_evidence = report.remapped_evidence;
                                change.stale_scenes = invalidation.changed_scenes.clone();
                                change.message = format!(
                                    "{}；重定位证据 {} 条，待核验 {} 条，受影响场次 {} 个",
                                    change.message,
                                    report.remapped_evidence,
                                    report.failed_evidence,
                                    invalidation.changed_scenes.len()
                                );
                            }
                            relocation_summary = format!(
                                "；证据重定位 {} 条，无法唯一重定位 {} 条，标记过期 {} 个场次",
                                report.remapped_evidence,
                                report.failed_evidence,
                                invalidation.changed_scenes.len()
                            );
                            if !invalidation.changed_scenes.is_empty() && self.workflow.has_active() {
                                self.workflow.request_cancel();
                            }
                            if !invalidation.changed_scenes.is_empty() {
                                self.workflow_notice = Some(format!(
                                    "来源变化：{} 个场次因证据无法唯一重定位而标记过期；已采纳正文未删除，旧账本已排除，请核对后继续或停止。",
                                    invalidation.changed_scenes.len()
                                ));
                            } else if report.remapped_evidence > 0 {
                                self.workflow_notice = Some(format!(
                                    "来源变化：已重定位 {} 条证据，所有既有场次仍保持有效",
                                    report.remapped_evidence
                                ));
                            }
                            next = invalidated;
                        }
                        Err(error) => {
                            self.library.error = Some(format!("来源变化后的工作流失效处理失败：{error}；未切换设计稿索引"));
                            return;
                        }
                    }
                }
                Err(error) => {
                    self.library.error = Some(format!("来源变化后的证据重定位失败：{error}；未切换设计稿索引"));
                    return;
                }
            }
        }
        let notice = if had_old {
            let ambiguous = if result.ambiguous_chapters > 0 {
                format!("；{} 个同名/重复章节待人工核验，未盲目迁移", result.ambiguous_chapters)
            } else {
                String::new()
            };
            format!(
                "增量重建完成：新增 {}、修改 {}、删除 {}、复用 {} 章；{} 个片段可复用资料卡{}{}",
                result.added_chapters,
                result.modified_chapters,
                result.removed_chapters,
                result.reused_chapters,
                result.reused_chunks,
                relocation_summary,
                ambiguous
            )
        } else {
            format!(
                "首次本地索引完成：{} 字、{} 章、{} 个片段；尚未发起任何在线请求",
                result.normalized_chars, result.total_chapters, result.total_chunks
            )
        };
        if !self.commit_library_document(next, &notice) {
            return;
        }
        self.library.metrics = LocalMetrics {
            operation: if had_old { "增量重建".into() } else { "首次本地索引".into() },
            normalized_chars: result.normalized_chars,
            raw_bytes: result.raw_bytes,
            total_chapters: result.total_chapters,
            total_chunks: result.total_chunks,
            elapsed_ms,
            database_bytes: self.library.store.as_ref().map(|store| store.cache_size_bytes()).unwrap_or(0),
            reused_chapters: result.reused_chapters,
            reused_chunks: result.reused_chunks,
            rebuilt_chunks: result.rebuilt_chunks,
        };
        self.library.progress_done = result.total_chapters;
        self.library.progress_total = result.total_chapters;
        self.library.progress_message = notice.clone();
        self.library.notice = Some(notice);
        self.library.error = None;
        self.library.runtime = Some(runtime);
        self.library.last_local_result = Some(result);
        self.ensure_library_selection();
        self.left_tab = LeftTab::Library;
        self.agent_mode = AgentMode::Create;
    }

    fn ensure_library_selection(&mut self) {
        let Some(runtime) = self.library.runtime.as_ref() else {
            return;
        };
        if self
            .library
            .selected_chapter
            .as_ref()
            .is_none_or(|key| runtime.chapter(key).is_none())
        {
            let first = runtime
                .chapters
                .iter()
                .find(|chapter| !chapter.chunks.is_empty())
                .map(|chapter| (chapter.key.clone(), chapter.chunks[0].id.clone()));
            if let Some((chapter, chunk)) = first {
                self.library.select_chunk(&chapter, &chunk);
            }
        }
    }

    fn finish_material(
        &mut self,
        portable: PortableIndex,
        done: usize,
        total: usize,
        reused: usize,
        rebuilt: usize,
        failed: usize,
        elapsed_ms: f64,
        message: String,
    ) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let doc_id = session.document().header().id.clone();
        if portable.generation != session.document().sources.index.generation {
            self.library.error = Some("迟到或不匹配文档版本的资料整理结果已丢弃".into());
            return;
        }
        if !self.apply_library_document_with_portable(portable.clone(), &message) {
            return;
        }
        if let Some(runtime) = self.library.runtime.as_ref() {
            let mut updated = (**runtime).clone();
            updated.index = portable.clone();
            self.library.runtime = Some(Arc::new(updated));
        }
        self.library.material = source_jobs::MaterialProgress {
            running: false,
            total,
            done,
            reused,
            rebuilt,
            failed,
            message: message.clone(),
            elapsed_ms,
            ..Default::default()
        };
        self.library.progress_done = done;
        self.library.progress_total = total;
        self.library.progress_message = message.clone();
        if failed > 0 {
            self.library.error = Some(format!(
                "{failed} 个资料卡或分层摘要节点失败；其余成功节点与检查点已保存。可重试失败节点，已完成节点不会再次请求。"
            ));
        } else {
            self.library.error = None;
        }
        self.library.notice = Some(format!("{}；实际用量：{}", message, portable.usage.label()));
        let _ = doc_id;
        self.left_tab = LeftTab::Library;
        self.agent_mode = AgentMode::Create;
    }

    pub(super) fn pick_source_file(&mut self, rebind: bool) {
        let picked = rfd::FileDialog::new()
            .add_filter("UTF-8 小说文本（TXT / Markdown）", &["txt", "md", "markdown"])
            .pick_file();
        let Some(path) = picked else {
            return;
        };
        self.bind_source_path(path, rebind);
    }

    fn bind_source_path(&mut self, path: PathBuf, rebind: bool) {
        if self.session.as_ref().is_some_and(|s| s.document().header().extra.contains_key(serial::CHILD)) {
            self.library.error = Some("连载原文已锁定，请在总稿中重新绑定".into());
            return;
        }
        let Some(session) = self.session.as_mut() else {
            self.new_dialog = Some(NewScript::default());
            return;
        };
        if session.is_read_only() {
            self.library.error = Some("当前文档只读，不能绑定或重新绑定来源".into());
            return;
        }
        let metadata = match std::fs::metadata(&path) {
            Ok(metadata) if metadata.is_file() => metadata,
            Ok(_) => {
                self.library.error = Some("所选来源路径不是文件".into());
                return;
            }
            Err(error) => {
                self.library.error = Some(format!("无法读取所选来源文件信息：{error}"));
                return;
            }
        };
        let existing_external = session
            .document()
            .sources
            .materials
            .iter()
            .find(|material| material.external_reference.is_some())
            .map(|material| (material.id.clone(), material.external_reference.clone().unwrap()));
        let should_rebind = rebind || existing_external.is_some();
        if should_rebind && let Some((_, reference_id)) = existing_external {
            let title = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .filter(|stem| !stem.is_empty())
                .unwrap_or("来源文件")
                .to_owned();
            let path_text = match path.to_str() {
                Some(text) => text.to_owned(),
                None => {
                    self.library.error = Some("来源路径不是有效 UTF-8".into());
                    return;
                }
            };
            {
                let doc = session.document_mut();
                if let Some(reference) = doc.references.files.iter_mut().find(|item| item.id == reference_id) {
                    reference.path = path_text;
                    reference.title = title.clone();
                    reference.size = metadata.len();
                    // Keep the old SHA-256 until a verified rebuild succeeds.
                }
                if let Some(material) = doc
                    .sources
                    .materials
                    .iter_mut()
                    .find(|material| material.external_reference.as_deref() == Some(reference_id.as_str()))
                {
                    material.title = title;
                }
                if !doc.sources.index.generation.is_empty() {
                    doc.sources.index.status = IndexStatus::SourceChanged;
                    doc.sources.index.last_error = Some("来源已重新绑定，待核对指纹并增量重建".into());
                }
            }
            self.mark_edited();
            self.library.notice = Some("已重新绑定路径；旧索引在核验前不视为已更新，请执行「核对并刷新索引」".into());
            self.library.runtime = None;
            self.library.preview = None;
            self.library.selected_chunk = None;
            self.library.error = None;
            self.left_tab = LeftTab::Library;
            return;
        }
        // Adding a new explicitly chosen UTF-8 TXT/Markdown source.
        if session.document().header().input.kind == InputKind::Idea {
            self.library.error = Some("当前为创意输入；创意不建立小说索引。请新建为小说或故事描述类型".into());
            return;
        }
        let fingerprint = match fingerprint_file(&path) {
            Ok(fingerprint) => fingerprint,
            Err(error) => {
                self.library.error = Some(format!("无法读取所选来源文件：{error:#}"));
                return;
            }
        };
        let title = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .filter(|stem| !stem.is_empty())
            .unwrap_or("来源文件")
            .to_owned();
        match session.document_mut().attach_external_source(&path, &fingerprint) {
            Ok(_) => {
                if session.document().header().input.kind == InputKind::Description {
                    // An explicit long-description source is still developed
                    // under description rules; kind is never silently changed.
                }
                self.mark_edited();
                self.library.notice = Some(format!("已绑定来源《{title}》；点击「核对并建立索引」开始本地切章，不产生 API 请求"));
                self.library.error = None;
                self.left_tab = LeftTab::Library;
                self.library.runtime = None;
                self.library.preview = None;
                self.library.selected_chunk = None;
            }
            Err(error) => self.library.error = Some(format!("绑定来源失败：{error:#}")),
        }
    }

    pub(super) fn request_local_index(&mut self, ctx: &e::Context) {
        let Some(session) = self.session.as_ref() else {
            self.library.error = Some("请先新建或打开一个剧本".into());
            return;
        };
        if self.library.running() {
            self.library.notice = Some("已有索引任务在运行；请等待、暂停或取消".into());
            return;
        }
        if self.workflow.has_active() {
            self.library.notice = Some("创作请求正在运行；请先暂停或等待完成，再核对/刷新小说索引".into());
            return;
        }
        if session.is_read_only() {
            self.library.error = Some("当前文档只读，不能更新索引状态；可载入已有本地缓存查看".into());
            return;
        }
        let doc = session.document();
        let kind = doc.header().input.kind;
        if kind == InputKind::Idea {
            self.library.notice = Some("创意输入没有外部来源，不建立小说索引；短描述和短小说继续走 SP03 直读".into());
            return;
        }
        let model = self.chats.usable_capability().map(|capability| capability.model.clone()).unwrap_or_default();
        let old = (!doc.sources.index.generation.is_empty()).then(|| doc.sources.index.clone());
        if kind == InputKind::Description {
            let brief = doc.header().input.brief.clone();
            let doc_id = doc.header().id.clone();
            if brief.chars().count() <= wf::MAX_SOURCE_CHARS {
                self.library.notice = Some(format!(
                    "当前描述约 {} 字，未超过 SP03 直读上限 {} 字，继续直读；无需建立索引",
                    brief.chars().count(),
                    wf::MAX_SOURCE_CHARS
                ));
                return;
            }
            let needs_material = !doc.sources.materials.iter().any(|material| material.id == "src_brief");
            if needs_material {
                let mut next = doc.clone();
                next.sources.materials.push(SourceMaterial {
                    id: "src_brief".into(),
                    title: "故事描述".into(),
                    origin: FactOrigin::User,
                    content: None,
                    external_reference: None,
                    char_count: Some(brief.chars().count() as u64),
                    extra: Default::default(),
                });
                if !self.commit_library_document(next, "已为长篇故事描述准备索引来源") {
                    return;
                }
                self.mark_edited();
            }
            let result = spawn_local_index(
                &mut self.library,
                &doc_id,
                "src_brief",
                "故事描述",
                PathBuf::new(),
                Some(brief.into_bytes()),
                None,
                old,
                &model,
            );
            match result {
                Ok(()) => {
                    self.library.notice = Some("长故事描述正在后台建立本地索引；原文按用户输入处理，补充仍须标为推断".into());
                    self.library.error = None;
                    self.left_tab = LeftTab::Library;
                    self.agent_mode = AgentMode::Create;
                    ctx.request_repaint();
                }
                Err(error) => self.library.error = Some(format!("无法启动本地索引：{error:#}")),
            }
            return;
        }
        let material = doc
            .sources
            .materials
            .iter()
            .find(|material| {
                doc.header().input.source_refs.contains(&material.id)
                    && material.external_reference.is_some()
            })
            .or_else(|| doc.sources.materials.iter().find(|material| material.external_reference.is_some()));
        let Some(material) = material else {
            self.library.error = Some("小说尚未绑定来源文件。请点击「选择来源文件…」明确选择一个 UTF-8 TXT/Markdown 文件".into());
            return;
        };
        let Some(reference_id) = material.external_reference.clone() else {
            return;
        };
        let Some(reference) = doc.references.files.iter().find(|reference| reference.id == reference_id) else {
            self.library.error = Some("来源材料引用的外部文件记录缺失".into());
            return;
        };
        let reference_path = Path::new(&reference.path);
        let path = if reference_path.is_absolute() {
            reference_path.to_path_buf()
        } else {
            session
                .path()
                .and_then(Path::parent)
                .unwrap_or_else(|| Path::new("."))
                .join(reference_path)
        };
        match std::fs::metadata(&path) {
            Ok(metadata) if metadata.is_file() => {}
            Ok(_) => {
                self.library.error = Some(format!(
                    "来源路径不是文件：{}。已保存的剧本与摘录仍可离线查看；请用「重新绑定来源…」选择文件。",
                    path.display()
                ));
                return;
            }
            Err(_) => {
                self.library.error = Some(format!(
                    "来源文件缺失：{}。已保存的剧本与摘录仍可离线查看，不会自动扫描目录；请把文件放回原处或「重新绑定来源…」选择并核对指纹。",
                    path.display()
                ));
                return;
            }
        }
        let doc_id = doc.header().id.clone();
        let title = material.title.clone();
        let source_id = material.id.clone();
        let binding = match serial::binding(doc) {
            Ok(value) => value,
            Err(error) => { self.library.error = Some(error.to_string()); return; }
        };
        match spawn_local_index(&mut self.library, &doc_id, &source_id, &title, path, None, binding, old, &model) {
            Ok(()) => {
                self.library.notice = Some("正在后台读取、规范化、切章并建立本地索引；此阶段不产生任何 API 请求".into());
                self.library.error = None;
                self.left_tab = LeftTab::Library;
                self.agent_mode = AgentMode::Create;
                ctx.request_repaint();
            }
            Err(error) => self.library.error = Some(format!("无法启动本地索引：{error:#}")),
        }
    }

    pub(super) fn load_cached_index(&mut self, ctx: &e::Context) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let doc_id = session.document().header().id.clone();
        let portable = session.document().sources.index.clone();
        if portable.generation.trim().is_empty() {
            self.library.notice = Some("文档没有已保存的本地索引代际；请先核对来源并建立索引".into());
            return;
        }
        match spawn_cache_load(&mut self.library, &doc_id, portable) {
            Ok(()) => {
                self.library.error = None;
                self.library.notice = Some("正在从应用本地缓存载入索引；不读取外部来源路径".into());
                self.left_tab = LeftTab::Library;
                self.agent_mode = AgentMode::Create;
                ctx.request_repaint();
            }
            Err(error) => self.library.error = Some(format!("无法载入本地缓存：{error:#}")),
        }
    }

    pub(super) fn request_material_start(&mut self, ctx: &e::Context) {
        self.request_material_start_inner(ctx, false);
    }

    pub(super) fn request_material_start_inner(&mut self, ctx: &e::Context, verified: bool) {
        if self.library.running() {
            self.library.notice = Some("已有索引任务在运行".into());
            return;
        }
        if self.workflow.has_active() {
            self.library.notice = Some("创作工作流正在运行；请先完成或暂停模型阶段，再整理来源资料".into());
            return;
        }
        let Some(session) = self.session.as_ref() else {
            return;
        };
        if session.is_read_only() {
            self.library.error = Some("当前文档只读，不能写入资料整理检查点".into());
            return;
        }
        let doc = session.document();
        let kind = doc.header().input.kind;
        if !matches!(kind, InputKind::Novel | InputKind::Description) || doc.sources.index.generation.is_empty() {
            self.library.notice = Some("请先为小说或长篇故事描述建立本地索引".into());
            return;
        }
        if !matches!(
            doc.sources.index.status,
            IndexStatus::LocalReady | IndexStatus::Ready | IndexStatus::Partial | IndexStatus::Materializing
        ) {
            self.library.notice = Some("来源已变化或索引缓存缺失，请先核对来源并刷新本地索引".into());
            return;
        }
        let Some(runtime) = self.library.runtime.as_ref() else {
            self.library.notice = Some("本地索引尚未载入。请点击「载入本地缓存」或「核对并刷新索引」后再整理".into());
            return;
        };
        if runtime.generation != doc.sources.index.generation {
            self.library.notice = Some("已载入的索引版本与设计稿不一致，请重新载入缓存或刷新索引".into());
            return;
        }
        let Some(capability) = self.chats.usable_capability().cloned() else {
            self.library.notice = Some("Agent 尚未配置可用模型；离线浏览和搜索仍可用".into());
            return;
        };
        if !capability.configured {
            self.library.notice = Some("Agent 未配置模型或凭据；离线索引仍可用，未发出请求".into());
            return;
        }
        if !capability.supports_source_index() {
            self.library.notice = Some(
                "当前 aa_agent.dll 未声明长篇小说资料整理阶段（workflow_index）；聊天和 SP03 短篇仍可用，请更新同版本 DLL 后重启".into(),
            );
            return;
        }
        if !verified {
            let path = self
                .session
                .as_ref()
                .and_then(|session| session.path().map(Path::to_path_buf));
            let document = match self.session.as_ref() {
                Some(session) => session.document().clone(),
                None => return,
            };
            match spawn_verification(
                &mut self.library,
                document,
                path,
                VerifyPurpose::OpenMaterialConsent,
                capability.model.clone(),
                None,
            ) {
                Ok(()) => {
                    self.library.error = None;
                    self.library.notice = Some(
                        "正在后台流式校验所选范围的来源指纹；校验期间仍可离线浏览，完成后才显示外发确认，不会自动发送请求"
                            .into(),
                    );
                    self.left_tab = LeftTab::Library;
                    self.agent_mode = AgentMode::Create;
                    ctx.request_repaint();
                }
                Err(error) => {
                    self.library.error = Some(format!("无法开始来源校验：{error:#}"));
                }
            }
            return;
        }
        let portable = &doc.sources.index;
        let range_keys = portable
            .range_chapters()
            .into_iter()
            .filter(|chapter| chapter.chunk_count > 0)
            .map(|chapter| chapter.key.clone())
            .collect::<std::collections::HashSet<_>>();
        let selected_chapters = portable
            .range_chapters()
            .into_iter()
            .filter(|chapter| chapter.chunk_count > 0)
            .collect::<Vec<_>>();
        let total_chunks = runtime
            .chapters
            .iter()
            .filter(|chapter| range_keys.contains(&chapter.key))
            .map(|chapter| chapter.chunks.len())
            .sum::<usize>();
        let mut uncached_chunks = 0usize;
        for chunk in runtime.chapters.iter().filter(|chapter| range_keys.contains(&chapter.key)).flat_map(|chapter| chapter.chunks.iter()) {
            let cache_key = material_cache_key(chunk, &capability.model, screenplay_core::source_index::MATERIAL_PROMPT_VERSION, screenplay_core::source_index::chapter::CHUNK_SPEC_VERSION);
            let ready = portable.tasks.iter().any(|task| {
                task.chunk_key == chunk.stable_key
                    && task.status == TaskStatus::Done
                    && portable.cards.iter().any(|card| {
                        card.chunk_key == chunk.stable_key
                            && card.content_hash == chunk.content_hash
                            && card.cache_key == cache_key
                    })
            });
            if !ready {
                uncached_chunks += 1;
            }
        }
        // Estimate each recursive level until one root. The real planner stops
        // as soon as the frontier fits the target summary budget and may shrink
        // a group when its structure fails the op 3 input limit; the UI labels
        // this as an estimate, never as server token usage.
        let reusable_summary_nodes = portable
            .groups
            .iter()
            .filter(|node| {
                node.protocol_version
                    == screenplay_core::source_index::SUMMARY_PROTOCOL_VERSION
                    && node.prompt_version
                        == screenplay_core::source_index::SUMMARY_PROMPT_VERSION
                    && node.model == capability.model
                    && node.is_done()
                    && !node.member_chapters.is_empty()
                    && node
                        .member_chapters
                        .iter()
                        .all(|key| range_keys.contains(key))
            })
            .count();
        let mut levels = Vec::new();
        let mut pending = total_chunks.max(1);
        while pending > 0 {
            let groups = pending.div_ceil(screenplay_core::source_index::SUMMARY_MAX_CHILDREN);
            levels.push(groups);
            if groups <= 1 {
                break;
            }
            pending = groups;
        }
        let summary_requests_total = levels.iter().sum::<usize>();
        let summary_requests_estimate = summary_requests_total
            .saturating_sub(reusable_summary_nodes.min(summary_requests_total));
        let (range_label, start_key, end_key) = match (&portable.range, selected_chapters.first(), selected_chapters.last()) {
            (Some(range), Some(first), Some(last)) if first.key == range.start_chapter && last.key == range.end_chapter => (
                format!("第 {} 章「{}」至第 {} 章「{}」（共 {} 章）", first.ordinal + 1, first.title, last.ordinal + 1, last.title, selected_chapters.len()),
                first.key.clone(),
                last.key.clone(),
            ),
            (_, Some(first), Some(last)) => (
                format!("第 {} 章「{}」至第 {} 章「{}」（共 {} 章）", first.ordinal + 1, first.title, last.ordinal + 1, last.title, selected_chapters.len()),
                first.key.clone(),
                last.key.clone(),
            ),
            _ => {
                self.library.notice = Some("所选改编范围内没有可整理的章节".into());
                return;
            }
        };
        let _ = (start_key, end_key);
        let titles = doc
            .sources
            .materials
            .iter()
            .filter(|material| range_keys.len() > 0 && runtime.chapters.iter().any(|chapter| chapter.source_id == material.id && range_keys.contains(&chapter.key)))
            .map(|material| format!("《{}》", material.title))
            .collect::<Vec<_>>();
        self.library.open_consent = Some(MaterialConsent {
            generation: portable.generation.clone(),
            range: portable.range.clone(),
            document_id: doc.header().id.clone(),
            kind,
            model: capability.model.clone(),
            source_title: if titles.is_empty() { "所选来源".into() } else { titles.join("、") },
            chapter_count: selected_chapters.len(),
            chunk_count: total_chunks,
            uncached_chunks,
            estimated_requests: uncached_chunks + summary_requests_estimate,
            summary_requests_estimate,
            summary_requests_upper: screenplay_core::source_index::SUMMARY_MAX_REQUESTS,
            summary_levels_estimate: levels,
            reusable_summary_nodes,
            range_label,
        });
        self.library.notice = None;
        ctx.request_repaint();
    }

    pub(super) fn begin_material(&mut self, ctx: &e::Context) {
        let Some(consent) = self.library.open_consent.take() else {
            return;
        };
        let current_model = self
            .chats
            .usable_capability()
            .map(|capability| capability.model.clone())
            .unwrap_or_default();
        let Some(session) = self.session.as_ref() else {
            return;
        };
        if !source_jobs::consent_context_matches(
            &consent,
            &session.document().header().id,
            &session.document().sources.index.generation,
            &session.document().sources.index.range,
            &current_model,
        )
            || session.document().header().workflow.phase != WorkflowPhase::Idle
                && session.document().header().workflow.has_active_run()
            || self.library.job.is_some()
        {
            self.library.error = Some("文档或运行状态已变化；未发出资料整理请求，请重新确认".into());
            return;
        }
        let path = session.path().map(Path::to_path_buf);
        let document = session.document().clone();
        match spawn_verification(
            &mut self.library,
            document,
            path,
            VerifyPurpose::ConfirmMaterial,
            consent.model.clone(),
            Some(consent),
        ) {
            Ok(()) => {
                self.library.error = None;
                self.library.notice = Some(
                    "确认后再次后台流式核对来源指纹；通过后才会开始资料请求，若内容已变则要求重新确认"
                        .into(),
                );
                self.left_tab = LeftTab::Library;
                self.agent_mode = AgentMode::Create;
                ctx.request_repaint();
            }
            Err(error) => self.library.error = Some(format!("无法开始确认前校验：{error:#}")),
        }
    }

    fn start_material_after_verify(&mut self, ctx: &e::Context, consent: MaterialConsent) {
        let current_model = self
            .chats
            .usable_capability()
            .map(|capability| capability.model.clone())
            .unwrap_or_default();
        let Some(session) = self.session.as_ref() else {
            return;
        };
        if !source_jobs::consent_context_matches(
            &consent,
            &session.document().header().id,
            &session.document().sources.index.generation,
            &session.document().sources.index.range,
            &current_model,
        )
            || self.library.job.is_some()
        {
            self.library.error = Some("确认后上下文已变化；未发出模型请求，请重新核对并确认".into());
            return;
        }
        let Some(runtime) = self.library.runtime.as_ref() else {
            self.library.error = Some("本地索引运行时未载入；未发出请求".into());
            return;
        };
        let document = session.document().clone();
        if runtime.generation != document.sources.index.generation {
            self.library.error = Some("索引代际与设计稿不一致；未发出请求".into());
            return;
        }
        let mut scoped = (**runtime).clone();
        scoped.index = document.sources.index.clone();
        let chunk_count = consent.chunk_count;
        match spawn_material_job(
            &mut self.library,
            document,
            Arc::new(scoped),
            consent.model.clone(),
        ) {
            Ok(()) => {
                self.library.error = None;
                self.library.progress_done = 0;
                self.library.progress_total = chunk_count;
                self.library.progress_message = "资料整理已确认，开始逐片串行整理…".into();
                self.library.material = source_jobs::MaterialProgress {
                    running: true,
                    total: chunk_count,
                    message: "资料整理已确认，开始逐片串行整理…".into(),
                    ..Default::default()
                };
                self.left_tab = LeftTab::Library;
                self.agent_mode = AgentMode::Create;
                ctx.request_repaint();
            }
            Err(error) => self.library.error = Some(format!("无法启动资料整理：{error:#}")),
        }
    }

    pub(super) fn cancel_index_job(&mut self) {
        self.library.request_cancel();
    }

    pub(super) fn toggle_material_pause(&mut self) {
        if !self.library.material_running() {
            return;
        }
        let paused = self.library.paused.load(Ordering::SeqCst);
        self.library.paused.store(!paused, Ordering::SeqCst);
        self.library.notice = Some(if paused {
            "资料整理已继续".into()
        } else {
            "资料整理已暂停：不会发起新请求，进行中的请求等待返回或取消".into()
        });
    }
}
