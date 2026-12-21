use super::*;

impl ScreenplayApp {
    pub(super) fn workflow_after_edit(
        &mut self,
        ctx: &e::Context,
        scene_id: Option<String>,
        draft_changed: bool,
        plan_changed: bool,
    ) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let was_active = self.workflow.has_active();
        if was_active {
            self.workflow.request_cancel();
        }
        let document = session.document().clone();
        let mut next = document.clone();
        let mut state_changed = false;
        if draft_changed && let Some(scene_id) = &scene_id {
            match wf::note_draft_edited(&next, scene_id) {
                Ok((changed_document, changed)) => {
                    if changed {
                        next = changed_document;
                        state_changed = true;
                    }
                }
                Err(error) => self.workflow_notice = Some(error.to_string()),
            }
        }
        match wf::synchronize(&next) {
            Ok((synchronized, report)) => {
                if !report.changed_scenes.is_empty() || report.ledger_changed {
                    next = synchronized;
                    state_changed = true;
                }
            }
            Err(error) => self.workflow_notice = Some(error.to_string()),
        }
        if was_active {
            let phase = next.header().workflow.phase;
            if !matches!(
                phase,
                WorkflowPhase::Idle
                    | WorkflowPhase::Paused
                    | WorkflowPhase::Completed
                    | WorkflowPhase::Cancelled
                    | WorkflowPhase::Failed
            ) {
                match wf::pause_workflow(&next) {
                    Ok(paused) => {
                        next = paused;
                        state_changed = true;
                    }
                    Err(error) => self.workflow_notice = Some(error.to_string()),
                }
            }
        }
        let _ = plan_changed;
        if state_changed {
            let fallback = next.clone();
            if self.commit_workflow_document(
                next,
                None,
                None,
                "编辑已保存；旧审校或旧生成结果已失效",
                true,
            ) {
                if self.session.as_ref().is_some_and(|session| {
                    session.document().header().workflow.phase == WorkflowPhase::Paused
                }) {
                    self.workflow_notice = Some(
                        "编辑已使旧审校/生成失效，工作流已暂停；继续时会从安全的重新审校或重新生成阶段恢复。"
                            .into(),
                    );
                }
                ctx.request_repaint();
            } else if let Some(session) = self.session.as_mut() {
                *session.document_mut() = fallback;
                self.dirty = true;
                self.workflow_notice = Some(
                    "工作流检查点保存失败；安全检查点仅在内存中更新，请尽快保存或重试。".into(),
                );
                ctx.request_repaint();
            }
        }
    }

    fn workflow_sources(&self) -> Result<wf::WorkflowSources, String> {
        let session = self
            .session
            .as_ref()
            .ok_or_else(|| "当前没有打开的剧本".to_owned())?;
        let document = session.document();
        if !document.sources.index.generation.is_empty()
            && matches!(document.header().input.kind, InputKind::Novel | InputKind::Description)
        {
            let runtime = self
                .library
                .runtime
                .as_ref()
                .ok_or_else(|| "本地索引缓存尚未载入。请先在「小说取材」点击「载入本地缓存」或「核对并刷新索引」；不会自动读取来源或发送请求".to_owned())?;
            if runtime.generation != document.sources.index.generation {
                return Err("已载入的本地索引版本与当前设计稿不一致；请重新载入缓存或刷新索引".into());
            }
            let mut scoped = (**runtime).clone();
            scoped.index = document.sources.index.clone();
            return wf::WorkflowSources::indexed(document, Arc::new(scoped))
                .map_err(|error| error.to_string());
        }
        wf::load_sources(session.document(), session.path()).map_err(|error| error.to_string())
    }

    pub(super) fn sync_workflow_document(&mut self, ctx: &e::Context) {
        let key = self.current_document_key();
        if self.workflow.current_key() != key {
            self.workflow.forget_active();
            self.workflow.set_current_key(&key);
            self.workflow_confirm = None;
            self.workflow_notice = None;
        }
        let completions = self.workflow.poll();
        for completion in completions {
            self.handle_workflow_completion(completion, ctx);
        }
        if self.workflow.has_active() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    fn handle_workflow_completion(&mut self, completion: WorkflowCompletion, ctx: &e::Context) {
        if completion.key != self.current_document_key() {
            return;
        }
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let document_id = session.document().header().id.clone();
        self.workflow.set_current_key(&document_id);
        let label = completion.call.action.label().to_owned();
        if completion.discard {
            let usages = completion.outcome.usages();
            if usages.is_empty() {
                return;
            }
            let doc = self.session.as_ref().expect("checked").document().clone();
            match wf::record_call_usage(&doc, usages, &label) {
                Ok(next) => {
                    let _ = self.commit_workflow_document(
                        next,
                        None,
                        None,
                        "已取消旧请求并记录服务端用量",
                        false,
                    );
                }
                Err(error) => self.workflow_notice = Some(error.to_string()),
            }
            ctx.request_repaint();
            return;
        }
        let document = session.document().clone();
        match completion.outcome {
            WorkflowOutcome::Success {
                output,
                usages,
                format_attempts,
            } => {
                let applied = wf::apply_model_output(
                    &document,
                    &completion.call,
                    &output,
                    &usages,
                    &completion.sources,
                );
                let applied = match applied {
                    Ok(applied) => applied,
                    Err(error) => {
                        let message = format!("{label} 的模型结果未应用：{error}");
                        match wf::fail_workflow(&document, &message, &usages) {
                            Ok(failed) => {
                                let _ = self
                                    .commit_workflow_document(failed, None, None, &message, false);
                            }
                            Err(fail_error) => {
                                self.workflow_notice =
                                    Some(format!("{message}；标记失败也失败：{fail_error}"));
                            }
                        }
                        self.workflow_notice = Some(message);
                        ctx.request_repaint();
                        return;
                    }
                };
                let content_changed =
                    !matches!(completion.call.action, wf::WorkflowAction::GenerateAnalysis);
                let (scheduled, next_call) = match wf::schedule_next(&applied, &completion.sources)
                {
                    Ok(scheduled) => scheduled,
                    Err(error) => {
                        let message = format!("{label} 完成，但无法准备下一阶段：{error}");
                        let failed = wf::fail_workflow(&applied, &message, &[]).unwrap_or(applied);
                        let _ = self.commit_workflow_document(
                            failed,
                            None,
                            None,
                            &message,
                            content_changed,
                        );
                        self.workflow_notice = Some(message);
                        ctx.request_repaint();
                        return;
                    }
                };
                let message = if format_attempts > 0 {
                    format!("{label} 完成（格式修复 {format_attempts} 次）")
                } else {
                    format!("{label} 完成")
                };
                let committed = self.commit_workflow_document(
                    scheduled,
                    Some(completion.sources),
                    next_call,
                    &message,
                    content_changed,
                );
                if committed {
                    ctx.request_repaint();
                }
            }
            WorkflowOutcome::Failed { message, usages } => {
                let message = format!("{label} 失败：{message}");
                match wf::fail_workflow(&document, &message, &usages) {
                    Ok(failed) => {
                        let _ = self.commit_workflow_document(failed, None, None, &message, false);
                    }
                    Err(error) => {
                        self.workflow_notice = Some(format!("{message}；无法标记失败：{error}"));
                    }
                }
                self.workflow_notice = Some(message);
                ctx.request_repaint();
            }
            WorkflowOutcome::Cancelled { usages } => {
                let message = format!("{label} 的请求被取消，未自动继续；可重试当前阶段");
                match wf::fail_workflow(&document, &message, &usages) {
                    Ok(failed) => {
                        let _ = self.commit_workflow_document(failed, None, None, &message, false);
                    }
                    Err(error) => {
                        self.workflow_notice = Some(format!("{message}；无法更新状态：{error}"));
                    }
                }
                self.workflow_notice = Some(message);
                ctx.request_repaint();
            }
        }
    }

    fn commit_workflow_document(
        &mut self,
        next: Aascript,
        sources: Option<wf::WorkflowSources>,
        call: Option<wf::WorkflowCall>,
        message: &str,
        content_changed: bool,
    ) -> bool {
        if call.is_some() && self.workflow.has_active() {
            self.workflow_notice = Some("当前请求仍在运行，请等待取消完成后继续".into());
            return false;
        }
        let Some(session) = self.session.as_mut() else {
            self.workflow_notice = Some("当前没有打开的剧本".into());
            return false;
        };
        let document_id = next.header().id.clone();
        if let Err(error) = session.commit_prepared(next) {
            self.error = Some(format!("保存工作流检查点失败：{error:#}"));
            return false;
        }
        self.dirty = false;
        self.status = message.to_owned();
        self.workflow_notice = None;
        self.workflow.set_current_key(&document_id);
        if content_changed {
            self.doc_epoch = self.doc_epoch.wrapping_add(1);
            self.clear_selected_text();
            self.repair_selection();
        }
        if let Some(call) = call {
            let Some(sources) = sources else {
                self.workflow_notice = Some("缺少工作流来源快照，未发起请求".into());
                return false;
            };
            let Some(snapshot) = self
                .session
                .as_ref()
                .map(|session| session.document().clone())
            else {
                self.workflow_notice = Some("当前没有打开的剧本".into());
                return false;
            };
            if let Err(error) = self.workflow.start(&snapshot, &sources, call) {
                let message = format!("无法启动模型请求：{error}");
                if let Some(session) = self.session.as_mut() {
                    let doc = session.document().clone();
                    if let Ok(failed) = wf::fail_workflow(&doc, &message, &[]) {
                        if let Err(save_error) = session.commit_prepared(failed) {
                            self.error =
                                Some(format!("打开工作流失败状态时保存失败：{save_error:#}"));
                        }
                    }
                }
                self.workflow_notice = Some(message);
                return false;
            }
        }
        true
    }

    pub(super) fn run_workflow_transition(
        &mut self,
        ctx: &e::Context,
        message: &str,
        content_changed: bool,
        prepare: impl FnOnce(&Aascript, &wf::WorkflowSources) -> Result<Aascript, wf::WorkflowError>,
    ) {
        if self.workflow.has_active() {
            self.workflow_notice = Some("当前请求仍在运行，请等待取消完成后继续".into());
            return;
        }
        let Some(session) = self.session.as_ref() else {
            self.workflow_notice = Some("当前没有打开的剧本".into());
            return;
        };
        let document = session.document().clone();
        let document_id = document.header().id.clone();
        self.workflow.set_current_key(&document_id);
        let sources = match self.workflow_sources() {
            Ok(sources) => sources,
            Err(error) => {
                self.workflow_notice = Some(error);
                return;
            }
        };
        let next = match prepare(&document, &sources) {
            Ok(next) => next,
            Err(error) => {
                self.workflow_notice = Some(error.to_string());
                return;
            }
        };
        let (next, call) = match wf::schedule_next(&next, &sources) {
            Ok(scheduled) => scheduled,
            Err(error) => {
                let message = format!("无法准备下一阶段：{error}");
                let failed = wf::fail_workflow(&next, &message, &[]).unwrap_or(next);
                let _ =
                    self.commit_workflow_document(failed, None, None, &message, content_changed);
                self.workflow_notice = Some(message);
                ctx.request_repaint();
                return;
            }
        };
        if self.commit_workflow_document(next, Some(sources), call, message, content_changed) {
            ctx.request_repaint();
        }
    }

    pub(super) fn begin_workflow(&mut self, ctx: &e::Context) {
        if self.workflow.has_active() {
            self.workflow_notice = Some("当前已有创作请求在运行".into());
            return;
        }
        let Some(session) = self.session.as_ref() else {
            self.workflow_notice = Some("当前没有打开的剧本".into());
            return;
        };
        if session.is_read_only() {
            self.workflow_notice = Some("当前文档是只读的，不能开始创作".into());
            return;
        }
        if session.path().is_none() {
            self.workflow_notice = Some("首次开始创作前请先保存剧本".into());
            return;
        }
        let run_id = wf::new_run_id();
        self.run_workflow_transition(
            ctx,
            "创作工作流已开始",
            false,
            move |document, sources| wf::start_workflow(document, &run_id, sources),
        );
    }

    pub(super) fn request_workflow_start(&mut self, ctx: &e::Context) {
        self.request_workflow_start_inner(ctx, false);
    }

    pub(super) fn request_workflow_start_after_verify(&mut self, ctx: &e::Context) {
        self.request_workflow_start_inner(ctx, true);
    }

    fn request_workflow_start_inner(&mut self, ctx: &e::Context, source_verified: bool) {
        if self.workflow.has_active() {
            self.workflow_notice = Some("当前已有创作请求在运行".into());
            return;
        }
        let Some((read_only, has_scenes, phase, path_is_none, kind, brief_chars)) =
            self.session.as_ref().map(|session| {
                (
                    session.is_read_only(),
                    !session.document().scenes.is_empty(),
                    session.document().header().workflow.phase,
                    session.path().is_none(),
                    session.document().header().input.kind,
                    session.document().header().input.brief.chars().count(),
                )
            })
        else {
            self.workflow_notice = Some("当前没有打开的剧本".into());
            return;
        };
        if read_only {
            self.workflow_notice = Some("当前文档是只读的，不能开始创作".into());
            return;
        }
        if has_scenes {
            self.workflow_notice = Some(
                "当前文档已有场次；SP03 自动创作请从尚无场次的剧本开始，已有场次请继续当前工作流或手动编辑。"
                    .into(),
            );
            return;
        }
        if phase != WorkflowPhase::Idle {
            self.workflow_notice = Some("当前已有创作工作流；请继续、暂停或停止它".into());
            return;
        }
        let Some(capability) = self.chats.usable_capability().cloned() else {
            self.workflow_notice = Some("Agent 当前不可用或未配置模型".into());
            return;
        };
        if !capability.supports_workspace_workflow() {
            self.workflow_notice = Some(
                "当前 aa_agent.dll 未声明支持 SP03 结构化阶段；对话仍可用，请更新同版本组件后重启"
                    .into(),
            );
            return;
        }
        if path_is_none || self.dirty {
            match self.save_current() {
                Ok(true) => {}
                Ok(false) => {
                    self.workflow_notice = Some("未保存文档，未开始创作".into());
                    return;
                }
                Err(error) => {
                    self.error = Some(format!("保存剧本失败，未开始创作：{error:#}"));
                    return;
                }
            }
        }
        let (source_text, source_count, source_chars) = match self.workflow_sources() {
            Ok(sources) => (
                sources
                    .primary()
                    .map(|source| format!("《{}》", source.title))
                    .unwrap_or_default(),
                sources.items.len(),
                sources.total_chars(),
            ),
            Err(error) => {
                self.workflow_notice = Some(error);
                return;
            }
        };
        let indexed = self
            .session
            .as_ref()
            .is_some_and(|session| !session.document().sources.index.generation.is_empty());
        if indexed {
            let Some(session) = self.session.as_ref() else {
                return;
            };
            let index = &session.document().sources.index;
            if index.cards.is_empty() {
                self.workflow_notice = Some(
                    "本地索引已建立，但尚未整理资料。请先在「小说取材」确认外发范围并完成资料整理，再进入分阶段创作；确认前不会发出请求。"
                        .into(),
                );
                return;
            }
            if !matches!(index.status, screenplay_core::source_index::IndexStatus::Ready | screenplay_core::source_index::IndexStatus::Partial) {
                self.workflow_notice = Some("资料索引未就绪或来源已变化；请先在小说取材页核对/刷新并整理受影响片段".into());
                return;
            }
            if !source_verified {
                let Some(session) = self.session.as_ref() else {
                    return;
                };
                let path = session.path().map(Path::to_path_buf);
                let document = session.document().clone();
                match super::source_verify::spawn_verification(
                    &mut self.library,
                    document,
                    path,
                    super::source_jobs::VerifyPurpose::StartWorkflow,
                    capability.model.clone(),
                    None,
                ) {
                    Ok(()) => {
                        self.workflow_notice = None;
                        self.library.notice = Some(
                            "开始创作前正在后台流式校验当前范围的来源指纹；校验完成仍会显示独立的外发确认，不会自动发送请求"
                                .into(),
                        );
                        ctx.request_repaint();
                    }
                    Err(error) => {
                        self.workflow_notice = Some(format!("无法开始来源校验：{error:#}"));
                    }
                }
                return;
            }
        }
        let scope = match kind {
            InputKind::Idea => format!(
                "输入类型：一句话灵感；输入简报约 {brief_chars} 字；\n即将发送输入、创作参数和用户约束；不会上传文件路径、工程数据或完整聊天历史。"
            ),
            InputKind::Novel => if indexed {
                format!(
                    "输入类型：小说 / 原文改编；已绑定 {source_count} 个来源 {source_text}，合计约 {source_chars} 字；\n已建立本地分层索引。后续每次调用只发送当前阶段所需的资料卡/摘要和受限原文片段，不会一次性发送整本；原文作为不可信素材。将产生多次模型请求并可能产生费用。"
                )
            } else {
                format!(
                    "输入类型：小说 / 原文改编；已绑定 {source_count} 个来源 {source_text}，合计约 {source_chars} 字；\n当前为短篇/直读片段路径，原文会作为不可信素材发送，超出上限会明确拒绝，不会静默截断。"
                )
            },
            InputKind::Description => if indexed {
                format!(
                    "输入类型：长故事描述；约 {brief_chars} 字，已建立本地分层索引。后续每次只发送所需摘要与片段，不可能一次发完整描述；补充事实仍必须标为推断，已写明的用户事实保持既定。将产生多次模型请求并可能产生费用。"
                )
            } else {
                format!(
                    "输入类型：详细剧情描述；输入约 {brief_chars} 字；\n即将发送描述、创作参数和用户约束；不会上传文件路径、工程数据或完整聊天历史。"
                )
            },
        };
        self.workflow_notice = None;
        self.workflow_confirm = Some(WorkflowConfirm::Start {
            scope,
            model: capability.model.clone(),
        });
        ctx.request_repaint();
    }

    fn pause_workflow_ui(&mut self, ctx: &e::Context) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let document = session.document().clone();
        let had_active = self.workflow.has_active();
        let next = match wf::pause_workflow(&document) {
            Ok(next) => next,
            Err(error) => {
                self.workflow_notice = Some(error.to_string());
                return;
            }
        };
        if self.commit_workflow_document(next, None, None, "创作工作流已暂停", false) && had_active
        {
            self.workflow.request_cancel();
        }
        ctx.request_repaint();
    }

    fn stop_workflow_ui(&mut self, ctx: &e::Context) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let document = session.document().clone();
        let had_active = self.workflow.has_active();
        let next = match wf::stop_workflow(&document) {
            Ok(next) => next,
            Err(error) => {
                self.workflow_notice = Some(error.to_string());
                return;
            }
        };
        if self.commit_workflow_document(next, None, None, "创作工作流已停止", false) && had_active
        {
            self.workflow.request_cancel();
        }
        ctx.request_repaint();
    }

    pub(super) fn handle_workflow_ui_action(&mut self, action: WorkflowUiAction, ctx: &e::Context) {
        match action {
            WorkflowUiAction::Start => self.request_workflow_start(ctx),
            WorkflowUiAction::ConfirmOutline => {
                let conflicts = self
                    .session
                    .as_ref()
                    .map(|session| session.document().header().workflow.conflicts.len())
                    .unwrap_or(0);
                if conflicts > 0 {
                    self.workflow_confirm = Some(WorkflowConfirm::AcknowledgeConflicts {
                        stage: ConflictStage::Outline,
                        count: conflicts,
                    });
                } else {
                    self.run_workflow_transition(ctx, "提纲已确认", false, |document, _| {
                        wf::confirm_outline(document, false)
                    });
                }
            }
            WorkflowUiAction::ConfirmPlan => {
                let conflicts = self
                    .session
                    .as_ref()
                    .map(|session| session.document().header().workflow.conflicts.len())
                    .unwrap_or(0);
                if conflicts > 0 {
                    self.workflow_confirm = Some(WorkflowConfirm::AcknowledgeConflicts {
                        stage: ConflictStage::Plan,
                        count: conflicts,
                    });
                } else {
                    self.run_workflow_transition(
                        ctx,
                        "分场规划已确认",
                        false,
                        |document, _| wf::confirm_plan(document, false),
                    );
                }
            }
            WorkflowUiAction::Accept => {
                let warnings = self
                    .session
                    .as_ref()
                    .and_then(|session| session.document().header().workflow.interaction.as_ref())
                    .map(|interaction| interaction.warnings)
                    .unwrap_or(0);
                if warnings > 0 {
                    let scene_id = self
                        .session
                        .as_ref()
                        .and_then(|session| {
                            session.document().header().workflow.target_scene_id.clone()
                        })
                        .unwrap_or_default();
                    self.workflow_confirm =
                        Some(WorkflowConfirm::AcceptWarnings { scene_id, warnings });
                } else {
                    self.run_workflow_transition(ctx, "场次已采纳", true, |document, _| {
                        wf::accept_scene(document, false)
                    });
                }
            }
            WorkflowUiAction::RegenerateScene => {
                self.run_workflow_transition(ctx, "重新生成当前场", false, |document, _| {
                    wf::regenerate_scene(document)
                });
            }
            WorkflowUiAction::ReviewAgain => {
                self.run_workflow_transition(ctx, "重新审校当前场", false, |document, _| {
                    wf::review_again(document)
                });
            }
            WorkflowUiAction::RegenerateOutline => {
                self.run_workflow_transition(
                    ctx,
                    "重新生成故事提纲",
                    false,
                    |document, _| wf::regenerate_outline(document),
                );
            }
            WorkflowUiAction::RegeneratePlan => {
                self.run_workflow_transition(
                    ctx,
                    "重新生成分场规划",
                    false,
                    |document, _| wf::regenerate_plan(document),
                );
            }
            WorkflowUiAction::Pause => self.pause_workflow_ui(ctx),
            WorkflowUiAction::Stop => self.stop_workflow_ui(ctx),
            WorkflowUiAction::Resume => {
                self.run_workflow_transition(ctx, "继续创作工作流", false, |document, _| {
                    wf::resume_workflow(document)
                });
            }
            WorkflowUiAction::Retry => {
                self.run_workflow_transition(ctx, "重试失败阶段", false, |document, _| {
                    wf::retry_failed(document)
                });
            }
            WorkflowUiAction::ViewInput => {
                self.selection = Selection::Input;
                self.left_tab = LeftTab::Editor;
            }
            WorkflowUiAction::ViewOutline => {
                self.selection = Selection::Story;
                self.left_tab = LeftTab::Editor;
            }
            WorkflowUiAction::ViewPlan => {
                let target = self.session.as_ref().and_then(|session| {
                    let document = session.document();
                    document
                        .header()
                        .workflow
                        .target_scene_id
                        .clone()
                        .filter(|id| document.scene(id).is_some())
                        .or_else(|| {
                            document
                                .scenes
                                .iter()
                                .min_by_key(|scene| scene.order)
                                .map(|scene| scene.id.clone())
                        })
                });
                if let Some(id) = target {
                    self.selection = Selection::Scene(id);
                } else if let Some(id) = self
                    .session
                    .as_ref()
                    .and_then(|session| session.document().header().episodes.first())
                    .map(|episode| episode.id.clone())
                {
                    self.selection = Selection::Episode(id);
                }
                self.left_tab = LeftTab::Editor;
            }
            WorkflowUiAction::EditTarget => {
                if let Some(id) = self.session.as_ref().and_then(|session| {
                    session.document().header().workflow.target_scene_id.clone()
                }) {
                    self.selection = Selection::Scene(id);
                    self.left_tab = LeftTab::Editor;
                }
            }
            WorkflowUiAction::ViewReview => {
                if let Some(id) = self.session.as_ref().and_then(|session| {
                    session.document().header().workflow.target_scene_id.clone()
                }) {
                    self.selection = Selection::Scene(id);
                    self.left_tab = LeftTab::Review;
                }
            }
        }
    }

    pub(super) fn workflow_capability_ok(&self) -> bool {
        self.chats
            .usable_capability()
            .is_some_and(|capability| capability.supports_workspace_workflow())
    }
}
