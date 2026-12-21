use super::*;
use screenplay_core::source_index::summary::{ChapterChange, PortableIndex, TaskStatus};
use std::time::Instant;

#[derive(Clone, Debug)]
enum LibraryAction {
    PickNew,
    Rebind,
    Refresh,
    LoadCache,
    Cancel,
    SelectChapter(String),
    SelectSearchHit(String),
    SelectEvidence(String),
    Search,
    StartMaterial,
    Pause,
    SetRange(String, String),
}

impl ScreenplayApp {
    pub(super) fn source_library_panel(&mut self, ui: &mut Ui) {
        self.serial_panel(ui.ctx());
        let Some(session) = self.session.as_ref() else {
            heading(ui, "小说取材");
            ui.label("先新建或打开一个剧本，再选择 UTF-8 TXT / Markdown 小说。");
            ui.weak("本地解析、切章、浏览、搜索不产生 API 请求；默认不复制原始小说。");
            return;
        };
        let doc = session.document();
        let doc_id = doc.header().id.clone();
        let kind = doc.header().input.kind;
        let read_only = session.is_read_only();
        let portable = doc.sources.index.clone();
        let evidence = doc.sources.evidence.iter().rev().take(12).cloned().collect::<Vec<_>>();
        let source_titles = doc
            .sources
            .materials
            .iter()
            .map(|material| format!("《{}》", material.title))
            .collect::<Vec<_>>();
        let workflow_active = self.workflow.has_active();
        let running = self.library.running();
        let material_running = self.library.material_running();
        let runtime = self.library.runtime.clone();
        let verify = self.library.verify.clone();
        let selected_chapter = self.library.selected_chapter.clone();
        let preview = self.library.preview.clone();
        let highlight = self.library.highlight.clone();
        let mut action: Option<LibraryAction> = None;
        let usable_chapters = portable
            .chapters
            .iter()
            .filter(|chapter| chapter.chunk_count > 0)
            .collect::<Vec<_>>();
        let mut start_ordinal = portable
            .range
            .as_ref()
            .and_then(|range| usable_chapters.iter().find(|chapter| chapter.key == range.start_chapter).map(|chapter| chapter.ordinal))
            .unwrap_or_else(|| usable_chapters.first().map(|chapter| chapter.ordinal).unwrap_or(0));
        let mut end_ordinal = portable
            .range
            .as_ref()
            .and_then(|range| usable_chapters.iter().find(|chapter| chapter.key == range.end_chapter).map(|chapter| chapter.ordinal))
            .unwrap_or_else(|| usable_chapters.last().map(|chapter| chapter.ordinal).unwrap_or(0));
        let mut range_changed = false;

        heading(ui, "小说取材与本地索引");
        let single = doc.header().extra.contains_key(serial::CHILD);
        if kind == InputKind::Novel {
            if ui.button(if single { "连载分集 · 返回总稿 / 查看进度" } else { "章节编排 / 连载…" }).clicked() {
                self.serial_ui.show(doc);
            }
            if let Ok(Some(b)) = serial::binding(doc) {
                ui.label(format!("第 {} 集 · 原文 [{}–{}) · 仅索引本集 · 继承摘要 {} 字", b.number,b.start,b.end,b.recap.chars().count()));
            }
        }
        ui.horizontal_wrapped(|ui| {
            if kind != InputKind::Idea {
                if ui.add_enabled(!single && !read_only && !running, e::Button::new("选择来源文件…").small()).clicked() {
                    action = Some(LibraryAction::PickNew);
                }
                if ui.add_enabled(!single && !read_only && !running, e::Button::new("重新绑定来源…").small()).clicked() {
                    action = Some(LibraryAction::Rebind);
                }
                if ui
                    .add_enabled(
                        !read_only && !running && !workflow_active,
                        e::Button::new(if portable.generation.is_empty() { "核对并建立索引" } else { "核对并刷新索引" }).small(),
                    )
                    .on_hover_text("读取并校验来源，在后台规范化、切章、分块；仅增量重算变化片段，不自动发起模型请求")
                    .clicked()
                {
                    action = Some(LibraryAction::Refresh);
                }
                if runtime.is_none()
                    && !portable.generation.is_empty()
                    && !running
                    && ui.add(e::Button::new("载入本地缓存").small()).clicked()
                {
                    action = Some(LibraryAction::LoadCache);
                }
                if ui
                    .add_enabled(!running && !workflow_active && !read_only, e::Button::new("确认外发并整理资料…").small())
                    .on_hover_text("先显示发送范围、模型、预计请求次数和费用风险；确认前零请求")
                    .clicked()
                {
                    action = Some(LibraryAction::StartMaterial);
                }
            }
            if running {
                if ui.add(e::Button::new("取消任务").small()).clicked() {
                    action = Some(LibraryAction::Cancel);
                }
                if material_running && ui.add(e::Button::new(if self.library.paused.load(Ordering::SeqCst) { "继续" } else { "暂停" }).small()).clicked() {
                    action = Some(LibraryAction::Pause);
                }
            }
        });
        ui.add_space(3.);
        ui.horizontal_wrapped(|ui| {
            ui.label(R::new(format!("索引状态：{}", portable.status.label())).strong().size(12.).color(theme::ACCENT));
            if !portable.generation.is_empty() {
                ui.label(R::new(format!("代际 {}", &portable.generation[..portable.generation.len().min(18)])).size(11.).color(theme::MUTED));
            }
            if portable.version != 0 {
                ui.label(R::new(format!("索引 v{} / 契约 v{} / 模型 {}", portable.spec_version, portable.prompt_version, if portable.model.is_empty() { "未指定" } else { &portable.model })).size(11.).color(theme::MUTED));
            }
        });
        if !source_titles.is_empty() {
            ui.add(e::Label::new(R::new(format!("来源：{}", source_titles.join("、"))).size(11.).color(theme::MUTED)).truncate());
        }
        if let Some(notice) = &self.library.notice {
            ui.add(e::Label::new(R::new(notice.as_str()).size(11.).color(theme::ACCENT)).wrap());
        }
        if let Some(error) = &self.library.error {
            ui.add(e::Label::new(R::new(error.as_str()).size(11.).color(theme::DANGER)).wrap());
        }
        if kind == InputKind::Idea {
            ui.label(R::new("创意输入不建立来源索引；需要长篇取材请新建为“小说”或“故事描述”。").size(11.).color(theme::MUTED));
        }
        if runtime.is_some() && !portable.generation.is_empty() {
            let rt = runtime.as_ref().unwrap();
            ui.label(
                R::new(format!(
                    "{} 章 · {} 片段 · {} 张资料卡 · {} 个摘要节点（成功 {}）· 资料整理任务 {}/{} 完成",
                    rt.chapters.len(),
                    rt.all_chunks().count(),
                    portable.cards.len(),
                    portable.groups.len(),
                    portable.groups.iter().filter(|node| node.is_done()).count(),
                    portable.tasks.iter().filter(|task| task.status == TaskStatus::Done).count(),
                    portable.tasks.len()
                ))
                .size(11.)
                .color(theme::MUTED),
            );
        } else if !portable.generation.is_empty() {
            ui.label(R::new("本地缓存尚未载入；可点「载入本地缓存」离线查看，不会读取外部来源文件。").size(11.).color(theme::MUTED));
        } else {
            ui.label(R::new("尚未建立本地索引。打开/导入不会自动读取来源或发送模型请求。").size(11.).color(theme::MUTED));
        }
        if let Some(verify) = verify {
            let total = verify.total_bytes.max(1);
            ui.add(
                e::ProgressBar::new(verify.done_bytes as f32 / total as f32)
                    .desired_width(f32::INFINITY)
                    .text(format!(
                        "来源校验 {:.1}/{:.1} MiB",
                        verify.done_bytes as f64 / 1_048_576.0,
                        verify.total_bytes as f64 / 1_048_576.0
                    )),
            );
            let file_progress = if verify.files_total > 1 {
                format!(" · 文件 {}/{}", verify.files_done + 1, verify.files_total)
            } else {
                String::new()
            };
            ui.add(
                e::Label::new(
                    R::new(format!(
                        "正在校验《{}》 · 后台流式 SHA-256 · 尚未外发{file_progress}",
                        verify.file_name
                    ))
                    .size(11.),
                )
                .truncate(),
            );
        } else if running {
            ui.add(e::ProgressBar::new(if self.library.progress_total == 0 {
                0.0
            } else {
                self.library.progress_done as f32 / self.library.progress_total as f32
            }).desired_width(f32::INFINITY));
            ui.add(e::Label::new(R::new(self.library.progress_message.as_str()).size(11.)).truncate());
        }
        ui.separator();
        if kind != InputKind::Idea && !portable.generation.is_empty() && workload_eligible(&portable) && !usable_chapters.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(R::new("改编范围").strong().size(12.));
                let enabled = !single && !running && !read_only && !workflow_active;
                let mut start_index = usable_chapters.iter().position(|chapter| chapter.ordinal == start_ordinal).unwrap_or(0);
                let mut end_index = usable_chapters.iter().position(|chapter| chapter.ordinal == end_ordinal).unwrap_or(usable_chapters.len().saturating_sub(1));
                let mut start_value = start_index + 1;
                let mut end_value = end_index + 1;
                ui.label("从第");
                if ui.add_enabled(enabled, e::DragValue::new(&mut start_value).range(1..=usable_chapters.len())).changed() {
                    start_index = start_value.saturating_sub(1);
                    start_ordinal = usable_chapters[start_index.min(usable_chapters.len() - 1)].ordinal;
                    range_changed = true;
                }
                ui.label("章");
                if ui.add_enabled(enabled, e::DragValue::new(&mut end_value).range(1..=usable_chapters.len())).changed() {
                    end_index = end_value.saturating_sub(1);
                    end_ordinal = usable_chapters[end_index.min(usable_chapters.len() - 1)].ordinal;
                    range_changed = true;
                }
                ui.label("章");
                if portable.range.is_some() && portable.range_chapters().is_empty() {
                    ui.label("原范围端点已失效，在线整理已阻止");
                    if ui.add_enabled(enabled, e::Button::new("确认当前范围")).clicked() {
                        range_changed = true;
                    }
                }
                if range_changed && start_ordinal > end_ordinal {
                    std::mem::swap(&mut start_ordinal, &mut end_ordinal);
                    range_changed = true;
                }
                if range_changed {
                    let start = usable_chapters.iter().find(|chapter| chapter.ordinal == start_ordinal);
                    let end = usable_chapters.iter().find(|chapter| chapter.ordinal == end_ordinal);
                    if let (Some(start), Some(end)) = (start, end) {
                        action = Some(LibraryAction::SetRange(start.key.clone(), end.key.clone()));
                    }
                }
                if let (Some(first), Some(last)) = (
                    usable_chapters.iter().find(|chapter| chapter.ordinal == start_ordinal),
                    usable_chapters.iter().find(|chapter| chapter.ordinal == end_ordinal),
                ) {
                    ui.add(e::Label::new(R::new(format!("{} → {}", first.title, last.title)).size(11.).color(theme::MUTED)).truncate());
                }
            });
        }
        ui.add_space(2.);
        ScrollArea::vertical()
            .id_salt("sp05-chapter-list")
            .max_height(175.)
            .auto_shrink([false, false])
            .show_rows(ui, 22., portable.chapters.len(), |ui, row_range| {
                for index in row_range {
                    let chapter = &portable.chapters[index];
                    let selected = selected_chapter.as_deref() == Some(chapter.key.as_str());
                    let title = if chapter.chunk_count == 0 {
                        format!("{} · {}", chapter.level.label(), chapter.title)
                    } else {
                        format!("{:03}  {}", chapter.ordinal + 1, chapter.title)
                    };
                    let suffix = match chapter.change {
                        ChapterChange::Unchanged => String::new(),
                        change => format!("  〔{}〕", change.label()),
                    };
                    let text = R::new(format!("{title}{suffix}")).size(12.);
                    let text = if chapter.needs_review || chapter.change == ChapterChange::Ambiguous {
                        text.color(theme::DANGER)
                    } else if chapter.chunk_count == 0 {
                        text.color(theme::MUTED)
                    } else {
                        text
                    };
                    let response = ui.add_enabled(chapter.chunk_count > 0, e::Button::selectable(selected, text));
                    if response.clicked() {
                        action = Some(LibraryAction::SelectChapter(chapter.key.clone()));
                    }
                }
            });
        ui.horizontal_wrapped(|ui| {
            let response = ui.add(
                TextEdit::singleline(&mut self.library.search_query)
                    .hint_text("本地搜索：人物、事件、中文关键词（不联网）")
                    .desired_width((ui.available_width() - 105.).max(140.)),
            );
            let enter = response.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
            if ui.button("搜索").clicked() || enter {
                action = Some(LibraryAction::Search);
            }
        });
        if let Some(elapsed) = self.library.search_elapsed_ms {
            ui.label(R::new(format!("命中 {} 条 · {:.1} ms · SQLite Unicode 子串检索", self.library.search_hits.len(), elapsed)).size(11.).color(theme::MUTED));
        }
        let hits = self.library.search_hits.clone();
        if !hits.is_empty() {
            ScrollArea::vertical()
                .id_salt("sp05-search-hits")
                .max_height(95.)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for hit in hits.iter().take(24) {
                        let label = format!("{} · {}", hit.chapter_title, hit.excerpt.replace('\n', " "));
                        if ui.add(e::Button::selectable(false, R::new(label).size(11.)).wrap()).clicked() {
                            action = Some(LibraryAction::SelectSearchHit(hit.chunk_id.clone()));
                        }
                    }
                });
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.label(R::new("原文预览").strong().size(12.));
            if let Some(preview) = &preview {
                ui.label(R::new(format!("{} · Unicode 字符 [{}, {}) · {}", preview.title, preview.start, preview.end, preview.chunk_id)).size(11.).color(theme::MUTED));
            }
        });
        if let Some(preview) = &preview {
            let mut job = e::text::LayoutJob::default();
            let normal = e::text::TextFormat {
                font_id: e::FontId::proportional(14.),
                color: C::from_rgb(216, 219, 225),
                ..Default::default()
            };
            let marked = e::text::TextFormat {
                font_id: e::FontId::proportional(14.),
                color: C::WHITE,
                background: C::from_rgb(116, 88, 24),
                ..Default::default()
            };
            if let Some(highlight) = highlight.as_ref().filter(|highlight| highlight.chunk_id == preview.chunk_id) {
                let chars = preview.text.chars().collect::<Vec<_>>();
                let local_start = highlight.start.saturating_sub(preview.start).min(chars.len() as u64) as usize;
                let local_end = highlight.end.saturating_sub(preview.start).min(chars.len() as u64) as usize;
                if local_start < local_end {
                    let before = chars[..local_start].iter().collect::<String>();
                    let middle = chars[local_start..local_end].iter().collect::<String>();
                    let after = chars[local_end..].iter().collect::<String>();
                    job.append(&before, 0.0, normal.clone());
                    job.append(&middle, 0.0, marked);
                    job.append(&after, 0.0, normal);
                } else {
                    job.append(&preview.text, 0.0, normal);
                }
            } else {
                job.append(&preview.text, 0.0, normal);
            }
            ScrollArea::vertical()
                .id_salt("sp05-preview")
                .max_height(190.)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add(e::Label::new(job).wrap());
                });
            if let Some(highlight) = &highlight {
                ui.label(R::new(format!("已高亮 {}：{}", highlight.label, highlight.excerpt)).size(11.).color(theme::ACCENT));
            }
        } else {
            ui.label(R::new("点击上方章节或搜索结果查看按需读取的片段预览；不会每帧读取全文。").size(11.).color(theme::MUTED));
        }
        if !evidence.is_empty() {
            ui.separator();
            ui.label(R::new(format!("已保存原文证据（显示最近 {} / 共 {} 条）", evidence.len(), doc.sources.evidence.len())).strong().size(12.));
            ScrollArea::vertical()
                .id_salt("sp05-saved-evidence")
                .max_height(90.)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for item in &evidence {
                        ui.horizontal(|ui| {
                            if ui.add(e::Button::new("定位").small()).clicked() {
                                action = Some(LibraryAction::SelectEvidence(item.id.clone()));
                            }
                            let stale = item.extra.get("sourceStale").and_then(serde_json::Value::as_bool).unwrap_or(false);
                            let text = format!(
                                "{} · [{}, {}){} · {}",
                                item.id,
                                item.start,
                                item.end,
                                if stale { " · 来源已变化，待核验" } else { "" },
                                item.excerpt.replace('\n', " ")
                            );
                            ui.add(e::Label::new(R::new(text).size(11.).color(if stale { theme::DANGER } else { theme::MUTED })).truncate());
                        });
                    }
                });
        }
        if !self.library.metrics.operation.is_empty() {
            let metrics = self.library.metrics.clone();
            ui.label(R::new(format!(
                "最近本地索引：{} · {} 字（{} 字节）/ {} 片段 · {:.1} ms · SQLite {:.2} MiB · 复用 {} 章 / 复用 {} 片段 / 重建 {} 片段",
                metrics.operation,
                metrics.normalized_chars,
                metrics.raw_bytes,
                metrics.total_chunks,
                metrics.elapsed_ms,
                metrics.database_bytes as f64 / 1_048_576.0,
                metrics.reused_chapters,
                metrics.reused_chunks,
                metrics.rebuilt_chunks
            )).size(11.).color(theme::MUTED));
        }

        match action {
            Some(LibraryAction::PickNew) => self.pick_source_file(false),
            Some(LibraryAction::Rebind) => self.pick_source_file(true),
            Some(LibraryAction::Refresh) => self.request_local_index(ui.ctx()),
            Some(LibraryAction::LoadCache) => self.load_cached_index(ui.ctx()),
            Some(LibraryAction::Cancel) => self.cancel_index_job(),
            Some(LibraryAction::Pause) => self.toggle_material_pause(),
            Some(LibraryAction::StartMaterial) => self.request_material_start(ui.ctx()),
            Some(LibraryAction::SetRange(start, end)) => {
                let updated_portable = if let Some(session) = self.session.as_mut() {
                    session.document_mut().sources.index.range = Some(screenplay_core::source_index::AdaptationRange {
                        start_chapter: start,
                        end_chapter: end,
                    });
                    Some(session.document().sources.index.clone())
                } else {
                    None
                };
                if let Some(portable) = updated_portable {
                    self.mark_edited();
                    self.library.notice = Some("改编范围已更新并保存为待保存修改；在线整理只会发送所选范围".into());
                    if let Some(runtime) = self.library.runtime.as_ref() {
                        let mut updated = (**runtime).clone();
                        updated.index = portable;
                        self.library.runtime = Some(Arc::new(updated));
                    }
                }
            }
            Some(LibraryAction::SelectChapter(key)) => {
                if let Some(runtime) = self.library.runtime.as_ref()
                    && let Some(chapter) = runtime.chapter(&key)
                {
                    let chunk = chapter.chunks.first().map(|chunk| chunk.id.clone()).unwrap_or_default();
                    self.library.select_chunk(&key, &chunk);
                } else {
                    self.library.notice = Some("该章尚未载入本地缓存或没有正文片段".into());
                }
            }
            Some(LibraryAction::SelectSearchHit(chunk_id)) => {
                let found = self
                    .library
                    .runtime
                    .as_ref()
                    .and_then(|runtime| runtime.all_chunks().find(|chunk| chunk.id == chunk_id))
                    .map(|chunk| (chunk.chapter_key.clone(), chunk.id.clone()));
                if let Some((chapter, id)) = found {
                    self.library.select_chunk(&chapter, &id);
                }
            }
            Some(LibraryAction::SelectEvidence(id)) => {
                let doc = self.session.as_ref().map(|session| session.document().clone());
                if let Some(doc) = doc {
                    if self.library.select_evidence(&doc, &id) {
                        self.left_tab = LeftTab::Library;
                        self.status = format!("已定位证据 {id}");
                    } else {
                        self.status = self.library.notice.clone().unwrap_or_else(|| "无法定位证据".into());
                    }
                }
            }
            Some(LibraryAction::Search) => {
                if let Ok(store) = self.library.store() {
                    let started = Instant::now();
                    match store.search_active(&doc_id, &self.library.search_query, 50) {
                        Ok(hits) => {
                            self.library.search_hits = hits;
                            self.library.search_elapsed_ms = Some(started.elapsed().as_secs_f64() * 1000.0);
                            self.library.error = None;
                        }
                        Err(error) => self.library.error = Some(format!("本地搜索失败：{error:#}")),
                    }
                }
            }
            None => {}
        }
    }

    pub(super) fn show_material_consent(&mut self, ctx: &e::Context) {
        let Some(consent) = self.library.open_consent.clone() else {
            return;
        };
        let mut window_open = true;
        let mut choice = 0u8;
        e::Window::new("确认外发与费用风险")
            .anchor(Align2::CENTER_CENTER, e::Vec2::ZERO)
            .collapsible(false)
            .resizable(false)
            .default_width(540.)
            .open(&mut window_open)
            .show(ctx, |ui| {
                ui.set_max_width(500.);
                ui.label(R::new("在线资料整理前请确认").strong().size(16.));
                ui.add_space(4.);
                ui.add(e::Label::new(R::new(format!("来源：{}", consent.source_title)).size(12.)).wrap());
                ui.add(e::Label::new(R::new(format!("改编范围：{}", consent.range_label)).size(12.)).wrap());
                ui.label(R::new(format!("模型：{}", consent.model)).size(12.));
                ui.label(R::new(format!("输入类型：{}（仍按此类型的事实权威审校）", consent.kind.label())).size(11.).color(theme::MUTED));
                ui.label(R::new(format!("范围统计：{} 章 · {} 个片段", consent.chapter_count, consent.chunk_count)).size(12.));
                ui.label(R::new(format!("本次预计请求：约 {} 次（资料卡 {} 次 + 分层摘要约 {} 次；可复用摘要节点 {} 个；已有缓存/未变片段会复用）", consent.estimated_requests, consent.uncached_chunks, consent.summary_requests_estimate, consent.reusable_summary_nodes)).size(12.).color(theme::ACCENT));
                let levels = consent
                    .summary_levels_estimate
                    .iter()
                    .enumerate()
                    .map(|(index, count)| format!("L{} 约 {count} 次", index + 1))
                    .collect::<Vec<_>>()
                    .join(" · ");
                ui.add(e::Label::new(R::new(format!("预计新增分层摘要：{levels}（按每组最多 8 个子节点估算；实际按预算动态调整，硬上限 {} 次/任务）", consent.summary_requests_upper)).size(11.).color(theme::MUTED)).wrap());
                ui.add_space(6.);
                ui.add(
                    e::Label::new(
                        R::new("这是在线操作，会调用模型服务并可能产生多次实际 API 费用。逐章/逐片整理所选范围意味着该范围的原文可能会被分批发送；每次只发送一个片段或一组压缩资料卡/下层摘要，摘要不含原文证据。\n\n不会发送未选章节、本机文件路径、聊天记录或密钥；资料整理只提取，不自动写剧本、不自动采纳。确认前零请求；开始后可暂停、取消或重试失败节点。请求数为字符预算驱动的预计值，实际 Token 以服务端返回为准。")
                            .size(12.)
                            .color(theme::MUTED),
                    )
                    .wrap(),
                );
                ui.add_space(10.);
                ui.horizontal(|ui| {
                    if ui.add(e::Button::new("确认外发并开始资料整理").min_size(vec2(190., 30.))).clicked() {
                        choice = 1;
                    }
                    if ui.button("取消（不发请求）").clicked() {
                        choice = 2;
                    }
                });
            });
        if choice == 1 {
            self.begin_material(ctx);
        } else if choice == 2 || !window_open {
            self.library.open_consent = None;
            self.library.notice = Some("已拒绝外发；未发出任何资料整理请求".into());
            ctx.request_repaint();
        } else {
            self.library.open_consent = Some(consent);
        }
    }
}

fn workload_eligible(portable: &PortableIndex) -> bool {
    !portable.chapters.is_empty()
}
