use super::*;
use screenplay_core::source_index::summary::TaskStatus;

impl ScreenplayApp {
    /// Right-hand creation panel's SP05 status block. It reads only compact
    /// in-memory metadata; it never hashes the source, queries SQLite or clones
    /// the full novel during a frame.
    pub(super) fn index_progress_panel(&mut self, ui: &mut Ui) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let kind = session.document().header().input.kind;
        if kind == InputKind::Idea {
            return;
        }
        let portable = session.document().sources.index.clone();
        let runtime = self.library.runtime.clone();
        let local_running = self.library.local_running();
        let material_running = self.library.material_running();
        let verify = self.library.verify.clone();
        let running = self.library.running();
        let paused = self.library.paused.load(Ordering::SeqCst);
        let workflow_active = self.workflow.has_active();
        let read_only = session.is_read_only();
        let mut start = false;
        let mut pause = false;
        let mut cancel = false;
        let mut load_cache = false;
        ui.add_space(2.);
        ui.horizontal_wrapped(|ui| {
            ui.label(R::new("长篇取材").strong().size(14.));
            ui.label(R::new(format!("· {}", portable.status.label())).size(12.).color(theme::ACCENT));
        });
        if portable.generation.is_empty() && kind == InputKind::Novel {
            ui.add(
                e::Label::new(
                    R::new("请先在左侧「小说取材」选择来源并核对建立本地索引；首次打开不会自动读取来源或外发。")
                        .size(11.)
                        .color(theme::MUTED),
                )
                .wrap(),
            );
            ui.separator();
            return;
        }
        if !portable.generation.is_empty() {
            let chapters = runtime.as_ref().map(|runtime| runtime.chapters.len()).unwrap_or(portable.chapters.len());
            let selected = portable.range_chapters().into_iter().filter(|chapter| chapter.chunk_count > 0).count();
            let chunks = runtime.as_ref().map(|runtime| {
                let keys = portable.range_chapters().into_iter().map(|chapter| chapter.key.as_str()).collect::<std::collections::HashSet<_>>();
                runtime.chapters.iter().filter(|chapter| keys.contains(chapter.key.as_str())).map(|chapter| chapter.chunks.len()).sum::<usize>()
            }).unwrap_or(0);
            ui.add(
                e::Label::new(
                    R::new(format!("当前改编范围：{} / {} 章 · {} 个可取证片段", selected, chapters, chunks)).size(11.).color(theme::MUTED),
                )
                .wrap(),
            );
            ui.label(
                R::new(format!(
                    "资料卡 {} · 摘要节点 {}（成功 {}）· 任务完成 {}/{}",
                    portable.cards.len(),
                    portable.groups.len(),
                    portable.groups.iter().filter(|node| node.is_done()).count(),
                    portable.tasks.iter().filter(|task| task.status == TaskStatus::Done).count(),
                    portable.tasks.len()
                ))
                .size(11.)
                .color(theme::MUTED),
            );
        }
        if let Some(verify) = verify {
            let total = verify.total_bytes.max(1);
            ui.add(
                e::ProgressBar::new(verify.done_bytes as f32 / total as f32)
                    .desired_width(f32::INFINITY)
                    .text(format!(
                        "校验 {:.1}/{:.1} MiB",
                        verify.done_bytes as f64 / 1_048_576.0,
                        verify.total_bytes as f64 / 1_048_576.0
                    )),
            );
            ui.add(
                e::Label::new(
                    R::new(format!(
                        "正在校验来源《{}》：{:.1} / {:.1} MiB（后台流式 SHA-256，零外发）",
                        verify.file_name,
                        verify.done_bytes as f64 / 1_048_576.0,
                        verify.total_bytes as f64 / 1_048_576.0
                    ))
                    .size(11.)
                    .color(theme::MUTED),
                )
                .wrap(),
            );
        } else if local_running {
            let total = self.library.progress_total.max(1);
            ui.add(e::ProgressBar::new(self.library.progress_done as f32 / total as f32).desired_width(f32::INFINITY));
            ui.add(e::Label::new(R::new(self.library.progress_message.as_str()).size(11.)).truncate());
            if ui.add(e::Button::new("取消本地索引").small()).clicked() {
                cancel = true;
            }
        } else if material_running || !self.library.material.message.is_empty() {
            let material = &self.library.material;
            let total = material.total.max(1);
            let fraction = material.done as f32 / total as f32;
            ui.add(e::ProgressBar::new(fraction).desired_width(f32::INFINITY).text(format!("{}/{}", material.done, material.total)));
            ui.add(
                e::Label::new(
                    R::new(format!(
                        "资料整理：已完成 {} · 复用 {} · 待/已重建 {} · 失败 {} · {:.1}s{}",
                        material.done,
                        material.reused,
                        material.rebuilt,
                        material.failed,
                        material.elapsed_ms / 1000.0,
                        if material_running && paused { " · 已暂停" } else if material_running { " · 串行进行中" } else { "" }
                    ))
                    .size(11.)
                    .color(theme::MUTED),
                )
                .wrap(),
            );
            if material_running {
                ui.horizontal(|ui| {
                    if ui.add(e::Button::new(if paused { "继续" } else { "暂停" }).small()).clicked() {
                        pause = true;
                    }
                    if ui.add(e::Button::new("取消").small()).clicked() {
                        cancel = true;
                    }
                });
            }
            if material.level > 0 {
                let level_total = material.level_total.max(1);
                ui.add(
                    e::ProgressBar::new(material.level_done as f32 / level_total as f32)
                        .desired_width(f32::INFINITY)
                        .text(format!(
                            "L{} {}/{}",
                            material.level, material.level_done, material.level_total
                        )),
                );
                ui.add(
                    e::Label::new(
                        R::new(format!(
                            "{} · 本层复用 {} · 新生成 {} · 失败 {}",
                            material.message,
                            material.level_reused,
                            material.level_rebuilt,
                            material.level_failed
                        ))
                        .size(11.)
                        .color(theme::MUTED),
                    )
                    .wrap(),
                );
                if material.total_chapters > 0 {
                    ui.add(
                        e::Label::new(
                            R::new(format!(
                                "当前摘要覆盖章节：{}/{}",
                                material.coverage_chapters, material.total_chapters
                            ))
                            .size(11.)
                            .color(theme::MUTED),
                        )
                        .wrap(),
                    );
                }
            }
        }
        ui.add(
            e::Label::new(R::new(format!("实际 Token 用量：{}", portable.usage.label())).size(11.).color(theme::MUTED)).wrap(),
        );
        if let Some(error) = &self.library.error {
            ui.add(e::Label::new(R::new(error.as_str()).size(11.).color(theme::DANGER)).wrap());
        }
        if !running && !workflow_active && !read_only {
            ui.horizontal_wrapped(|ui| {
                if portable.generation.is_empty() {
                    // The source page owns local indexing.
                } else if runtime.is_none() {
                    if ui.add(e::Button::new("载入本地缓存").small()).clicked() {
                        load_cache = true;
                    }
                } else if ui
                    .add_enabled(
                        matches!(portable.status, screenplay_core::source_index::IndexStatus::LocalReady | screenplay_core::source_index::IndexStatus::Ready | screenplay_core::source_index::IndexStatus::Partial),
                        e::Button::new(if portable.status == screenplay_core::source_index::IndexStatus::LocalReady { "整理资料…" } else { "继续/重试资料整理…" }).small(),
                    )
                    .clicked()
                {
                    start = true;
                }
            });
        }
        if let Some(m) = (!self.library.metrics.operation.is_empty()).then(|| self.library.metrics.clone()) {
            ui.label(R::new(format!(
                "{}：{} 字 / {} 章 / {} 片段，{:.1} ms；复用 {} 章，重建 {} 片段；缓存 {:.2} MiB",
                m.operation, m.normalized_chars, m.total_chapters, m.total_chunks, m.elapsed_ms,
                m.reused_chapters, m.rebuilt_chunks, m.database_bytes as f64 / 1_048_576.0
            )).size(10.5).color(theme::MUTED));
        }
        ui.separator();
        if cancel {
            self.cancel_index_job();
        } else if pause {
            self.toggle_material_pause();
        } else if load_cache {
            self.load_cached_index(ui.ctx());
        } else if start {
            self.request_material_start(ui.ctx());
        }
    }
}
