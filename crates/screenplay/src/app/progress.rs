use super::*;

impl ScreenplayApp {
    pub(super) fn workflow_progress_panel(&self, ui: &mut Ui) -> Option<WorkflowUiAction> {
        let session = self.session.as_ref()?;
        let doc = session.document();
        let workflow = &doc.header().workflow;
        let capable = self.workflow_capability_ok();
        let active = self.workflow.has_active();
        let stopping = self.workflow.stopping();
        let read_only = session.is_read_only();
        let effective = match workflow.phase {
            WorkflowPhase::Paused => workflow.pause_phase.unwrap_or(workflow.phase),
            WorkflowPhase::Failed => workflow.failure_phase.unwrap_or(workflow.phase),
            phase => phase,
        };
        let plan_generated = !doc.scenes.is_empty();
        let completed_scenes = doc
            .scenes
            .iter()
            .filter(|scene| scene.status.is_accepted() && !scene.stale)
            .count();
        let total_scenes = doc.scenes.len();
        let target = workflow
            .target_scene_id
            .as_deref()
            .and_then(|id| doc.scene(id));
        let target_label = target.map(|scene| {
            let episode = doc
                .episode(&scene.episode_id)
                .map(|episode| format!("第 {} 集", episode.number))
                .unwrap_or_else(|| scene.episode_id.clone());
            format!("{episode} · 第 {} 场 · {}", scene.order, scene.title)
        });
        let mut action = None;
        ScrollArea::vertical()
            .id_salt("sp03-workflow-progress")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(2.);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        R::new(format!("当前阶段：{}", workflow.phase.label()))
                            .strong()
                            .size(14.),
                    );
                    if let Some(checkpoint) = &workflow.last_checkpoint {
                        ui.add(
                            e::Label::new(
                                R::new(format!("检查点：{}", checkpoint.reason))
                                    .size(11.)
                                    .color(theme::MUTED),
                            )
                            .truncate(),
                        )
                        .on_hover_text(format!(
                            "工作流版本 {} · 账本版本 {}",
                            checkpoint.revision, checkpoint.ledger_revision
                        ));
                    }
                });
                if read_only {
                    ui.add(
                        e::Label::new(
                            R::new("当前文档只读：可以查看工作流和产物，但不能继续、暂停或修改。")
                                .size(11.)
                                .color(theme::DANGER),
                        )
                        .wrap(),
                    );
                }
                if !capable {
                    ui.add(
                        e::Label::new(
                            R::new("当前 Agent 未配置模型，或 aa_agent.dll 未声明支持全部 SP03 结构化阶段；状态可查看，新的模型请求已禁用。")
                                .size(11.)
                                .color(theme::DANGER),
                        )
                        .wrap(),
                    );
                }
                if let Some(label) = &target_label {
                    ui.add(
                        e::Label::new(R::new(format!("当前场：{label}")).size(12.).color(theme::ACCENT))
                            .wrap(),
                    );
                }
                ui.add(
                    e::Label::new(
                        R::new(format!(
                            "当前进度：已完成 {completed_scenes} / {total_scenes} 场{}",
                            target
                                .map(|scene| format!(" · 当前第 {} 场", scene.order))
                                .unwrap_or_default()
                        ))
                        .size(12.)
                        .color(theme::MUTED),
                    )
                    .wrap(),
                );
                ui.add_space(4.);
                workflow_step(
                    ui,
                    workflow.analysis.is_some(),
                    effective == WorkflowPhase::Preparing,
                    "分析创作需求",
                );
                let outline_done = !doc.bible.outline.trim().is_empty()
                    && !doc.entities.characters.is_empty()
                    && !doc.header().episodes.is_empty();
                workflow_step(
                    ui,
                    outline_done,
                    effective == WorkflowPhase::GeneratingOutline,
                    "生成故事提纲",
                );
                workflow_step(
                    ui,
                    outline_done,
                    effective == WorkflowPhase::GeneratingOutline,
                    "建立人物与关系设定",
                );
                workflow_step(
                    ui,
                    plan_generated,
                    effective == WorkflowPhase::GeneratingPlan,
                    "规划分集与场次",
                );
                if plan_generated {
                    let writing_active = matches!(
                        effective,
                        WorkflowPhase::WritingScene | WorkflowPhase::ValidatingScene
                    );
                    let writing_done = matches!(
                        effective,
                        WorkflowPhase::ReviewingScene
                            | WorkflowPhase::RevisingScene
                            | WorkflowPhase::ExtractingLedger
                            | WorkflowPhase::AwaitingSceneAcceptance
                    ) || workflow.phase == WorkflowPhase::Completed;
                    workflow_step(
                        ui,
                        writing_done,
                        writing_active,
                        "逐场编写与本地结构校验",
                    );
                    let review_active = matches!(
                        effective,
                        WorkflowPhase::ValidatingScene
                            | WorkflowPhase::ReviewingScene
                            | WorkflowPhase::RevisingScene
                            | WorkflowPhase::ExtractingLedger
                    );
                    let review_done = workflow.phase == WorkflowPhase::Completed
                        || (effective == WorkflowPhase::AwaitingSceneAcceptance
                            && !workflow.is_blocking_wait());
                    workflow_step(
                        ui,
                        review_done,
                        review_active,
                        "连续性审校与场记",
                    );
                    workflow_step(
                        ui,
                        workflow.phase == WorkflowPhase::Completed,
                        matches!(
                            effective,
                            WorkflowPhase::AwaitingSceneAcceptance
                        ),
                        "等待采纳",
                    );
                }
                ui.add_space(5.);
                if active {
                    if stopping {
                        ui.add(
                            e::Label::new(
                                R::new("正在取消旧请求；当前阶段将在旧请求退出后继续。")
                                    .size(12.)
                                    .color(theme::MUTED),
                            )
                            .wrap(),
                        );
                    } else {
                        ui.add(
                            e::Label::new(
                                R::new("正在等待模型返回；阶段完成前不会生成下一项或虚假进度。")
                                    .size(12.)
                                    .color(theme::ACCENT),
                            )
                            .wrap(),
                        );
                    }
                }
                let can_model = capable && !active && !read_only;
                let can_control = !active && !read_only;
                match workflow.phase {
                    WorkflowPhase::AwaitingOutlineApproval => {
                        ui.label(R::new("故事提纲已生成").strong().size(14.));
                        ui.add(
                            e::Label::new(
                                R::new(format!(
                                    "共 {} 个主要人物，预计 {} 集，规划事件 {} 个、伏笔 {} 条。",
                                    doc.entities.characters.len(),
                                    doc.header().episodes.len(),
                                    doc.plot.events.len(),
                                    doc.plot.threads.len()
                                ))
                                .size(12.),
                            )
                            .wrap(),
                        );
                        render_workflow_conflicts(ui, workflow);
                        ui.add_space(4.);
                        ui.horizontal_wrapped(|ui| {
                            if ui.add(e::Button::new("查看提纲").small()).clicked() {
                                action = Some(WorkflowUiAction::ViewOutline);
                            }
                            let regen = ui.add_enabled(
                                can_model,
                                e::Button::new("重新生成").small(),
                            );
                            if regen.clicked() {
                                action = Some(WorkflowUiAction::RegenerateOutline);
                            }
                            let confirm = ui.add_enabled(
                                can_model,
                                e::Button::new(if workflow.conflicts.is_empty() {
                                    "确认并继续"
                                } else {
                                    "确认冲突并继续"
                                })
                                .small(),
                            );
                            if confirm.clicked() {
                                action = Some(WorkflowUiAction::ConfirmOutline);
                            }
                        });
                    }
                    WorkflowPhase::AwaitingPlanApproval => {
                        ui.label(R::new("分集与分场规划已生成").strong().size(14.));
                        ui.add(
                            e::Label::new(
                                R::new(format!(
                                    "共 {} 集、{} 场、{} 个节拍。可先查看或修改，再确认继续；尚未生成任何场次正文。",
                                    doc.header().episodes.len(),
                                    doc.scenes.len(),
                                    doc.scenes.iter().map(|scene| scene.plan.beats.len()).sum::<usize>()
                                ))
                                .size(12.),
                            )
                            .wrap(),
                        );
                        render_workflow_conflicts(ui, workflow);
                        ui.add_space(4.);
                        ui.horizontal_wrapped(|ui| {
                            if ui.add(e::Button::new("查看分场规划").small()).clicked() {
                                action = Some(WorkflowUiAction::ViewPlan);
                            }
                            let regen = ui.add_enabled(
                                can_model,
                                e::Button::new("重新生成").small(),
                            );
                            if regen.clicked() {
                                action = Some(WorkflowUiAction::RegeneratePlan);
                            }
                            let confirm = ui.add_enabled(
                                can_model,
                                e::Button::new(if workflow.conflicts.is_empty() {
                                    "确认并继续"
                                } else {
                                    "确认冲突并继续"
                                })
                                .small(),
                            );
                            if confirm.clicked() {
                                action = Some(WorkflowUiAction::ConfirmPlan);
                            }
                        });
                    }
                    WorkflowPhase::AwaitingSceneAcceptance => {
                        if let Some(scene) = target {
                            let interaction = workflow.interaction.as_ref();
                            let blocking = interaction.map(|value| value.blocking).unwrap_or(0);
                            let warnings = interaction.map(|value| value.warnings).unwrap_or(0);
                            if blocking > 0 {
                                ui.label(
                                    R::new("当前场自动修订已达到上限，仍有阻断问题")
                                        .strong()
                                        .size(14.)
                                        .color(theme::DANGER),
                                );
                            } else {
                                ui.label(R::new("等待用户采纳当前场").strong().size(14.));
                            }
                            ui.add(
                                e::Label::new(
                                    R::new(format!(
                                        "结构校验：{} · 连续性审校：{} · 阻断 {} 项 · 警告 {} 项",
                                        if blocking > 0 { "存在阻断" } else { "通过" },
                                        if scene.audit.status == AuditStatus::Passed {
                                            "通过"
                                        } else {
                                            "未通过"
                                        },
                                        blocking,
                                        warnings
                                    ))
                                    .size(12.)
                                    .color(if blocking > 0 { theme::DANGER } else { theme::MUTED }),
                                )
                                .wrap(),
                            );
                            if let Some(detail) = interaction.map(|value| value.detail.as_str())
                                && !detail.trim().is_empty()
                            {
                                ui.add(
                                    e::Label::new(R::new(detail).size(11.).color(theme::MUTED))
                                        .wrap(),
                                );
                            }
                            ui.add_space(4.);
                            ui.horizontal_wrapped(|ui| {
                                if ui.add(e::Button::new("查看差异").small()).clicked()
                                    || ui.add(e::Button::new("查看审校").small()).clicked()
                                {
                                    action = Some(WorkflowUiAction::ViewReview);
                                }
                                if blocking == 0 {
                                    let regen = ui.add_enabled(
                                        can_model,
                                        e::Button::new("重新生成").small(),
                                    );
                                    if regen.clicked() {
                                        action = Some(WorkflowUiAction::RegenerateScene);
                                    }
                                    let accept = ui.add_enabled(
                                        can_model,
                                        e::Button::new(if warnings > 0 {
                                            "确认并采纳"
                                        } else {
                                            "采纳并继续"
                                        })
                                        .small(),
                                    );
                                    if accept.clicked() {
                                        action = Some(WorkflowUiAction::Accept);
                                    }
                                    if !can_model {
                                        accept.on_disabled_hover_text(
                                            "当前无可用模型/旧请求尚未结束",
                                        );
                                    }
                                } else {
                                    if ui.add(e::Button::new("手动修改").small()).clicked() {
                                        action = Some(WorkflowUiAction::EditTarget);
                                    }
                                    let regen = ui.add_enabled(
                                        can_model,
                                        e::Button::new("重新生成当前场").small(),
                                    );
                                    if regen.clicked() {
                                        action = Some(WorkflowUiAction::RegenerateScene);
                                    }
                                    let review = ui.add_enabled(
                                        can_model,
                                        e::Button::new("再次审校").small(),
                                    );
                                    if review.clicked() {
                                        action = Some(WorkflowUiAction::ReviewAgain);
                                    }
                                    let pause = ui.add_enabled(
                                        can_model || active,
                                        e::Button::new("暂停任务").small(),
                                    );
                                    if pause.clicked() {
                                        action = Some(WorkflowUiAction::Pause);
                                    }
                                    let disabled = ui.add_enabled(false, e::Button::new("采纳并继续").small());
                                    disabled.on_disabled_hover_text("仍有阻断问题，不能直接采纳");
                                }
                            });
                        } else {
                            ui.weak("当前没有待采纳场次。");
                        }
                    }
                    WorkflowPhase::Paused => {
                        if let Some(interaction) = &workflow.interaction {
                            ui.label(R::new(interaction.title.as_str()).strong().size(14.));
                            if !interaction.detail.trim().is_empty() {
                                ui.add(
                                    e::Label::new(
                                        R::new(interaction.detail.as_str())
                                            .size(12.)
                                            .color(theme::MUTED),
                                    )
                                    .wrap(),
                                );
                            }
                        }
                        ui.add_space(4.);
                        ui.horizontal_wrapped(|ui| {
                            let resume = ui.add_enabled(
                                can_model,
                                e::Button::new("继续").small(),
                            );
                            if resume.clicked() {
                                action = Some(WorkflowUiAction::Resume);
                            }
                            if active {
                                resume.on_disabled_hover_text("旧请求正在取消，请稍候");
                            }
                            let stop = ui.add_enabled(can_control, e::Button::new("停止").small());
                            if stop.clicked() {
                                action = Some(WorkflowUiAction::Stop);
                            }
                        });
                    }
                    WorkflowPhase::Failed => {
                        ui.label(R::new("当前阶段失败").strong().size(14.).color(theme::DANGER));
                        if let Some(error) = workflow.last_error.as_deref() {
                            ui.add(
                                e::Label::new(R::new(error).size(12.).color(theme::DANGER)).wrap(),
                            );
                        }
                        ui.add_space(4.);
                        ui.horizontal_wrapped(|ui| {
                            let retry = ui.add_enabled(
                                can_model,
                                e::Button::new("重试当前阶段").small(),
                            );
                            if retry.clicked() {
                                action = Some(WorkflowUiAction::Retry);
                            }
                            let stop = ui.add_enabled(can_control, e::Button::new("停止").small());
                            if stop.clicked() {
                                action = Some(WorkflowUiAction::Stop);
                            }
                        });
                    }
                    WorkflowPhase::Completed => {
                        ui.label(
                            R::new("创作已完成，全部场次均已采纳并写入连续性账本。")
                                .strong()
                                .size(14.),
                        );
                        ui.add(
                            e::Label::new(
                                R::new("可在左侧编辑、审校与差异中查看已采纳版本和连续性变化。")
                                    .size(12.)
                                    .color(theme::MUTED),
                            )
                            .wrap(),
                        );
                    }
                    WorkflowPhase::Cancelled => {
                        ui.label(R::new("创作已停止").strong().size(14.));
                        ui.add(
                            e::Label::new(
                                R::new("当前网络请求已取消；已采纳内容与已有检查点保留。")
                                    .size(12.)
                                    .color(theme::MUTED),
                            )
                            .wrap(),
                        );
                    }
                    _ => {
                        if workflow.phase.is_model_phase() || workflow.phase == WorkflowPhase::ValidatingScene {
                            ui.horizontal_wrapped(|ui| {
                                let pause = ui.add_enabled(
                                    !stopping && !read_only,
                                    e::Button::new(if stopping { "暂停中…" } else { "暂停" }).small(),
                                );
                                if pause.clicked() {
                                    action = Some(WorkflowUiAction::Pause);
                                }
                                let stop = ui.add_enabled(
                                    !stopping && !read_only,
                                    e::Button::new(if stopping { "停止中…" } else { "停止" }).small(),
                                );
                                if stop.clicked() {
                                    action = Some(WorkflowUiAction::Stop);
                                }
                            });
                        }
                    }
                }
                if matches!(
                    workflow.phase,
                    WorkflowPhase::AwaitingOutlineApproval
                        | WorkflowPhase::AwaitingPlanApproval
                        | WorkflowPhase::AwaitingSceneAcceptance
                ) {
                    ui.add_space(4.);
                    workflow_pause_stop(ui, stopping, read_only, &mut action);
                }
                ui.add_space(6.);
                ui.separator();
                e::CollapsingHeader::new("用量与上下文")
                    .id_salt(("sp03-workflow-usage", doc.header().id.clone()))
                    .default_open(true)
                    .show(ui, |ui| {
                        let usage = workflow.usage;
                        ui.add(
                            e::Label::new(R::new(format!("本次工作流累计：{}", usage.label())).size(12.))
                                .wrap(),
                        )
                        .on_hover_text(usage.detail_label());
                        if !workflow.last_stage_label.is_empty() {
                            ui.add(
                                e::Label::new(
                                    R::new(format!(
                                        "最近阶段（{}）：{}",
                                        workflow.last_stage_label,
                                        workflow.last_stage_usage.label()
                                    ))
                                    .size(12.)
                                    .color(theme::MUTED),
                                )
                                .wrap(),
                            )
                            .on_hover_text(workflow.last_stage_usage.detail_label());
                        }
                        if !workflow.usage.requests().eq(&0) {
                            ui.add(
                                e::Label::new(
                                    R::new(format!(
                                        "输入 {} · 输出 {} · 缓存命中 {}（仅服务端上报，未上报 {} 次）",
                                        workflow.usage.input,
                                        workflow.usage.output,
                                        workflow.usage.cached,
                                        workflow.usage.unknown
                                    ))
                                    .size(11.)
                                    .color(theme::MUTED),
                                )
                                .wrap(),
                            );
                        }
                        if let Some(context) = &workflow.last_context {
                            ui.add(
                                e::Label::new(
                                    R::new(format!("最近上下文：{}", context.label()))
                                        .size(11.)
                                        .color(theme::MUTED),
                                )
                                .wrap(),
                            );
                        }
                        ui.weak("只统计服务端实际返回的 usage；不按字符估算费用。");
                    });
                ui.add_space(8.);
            });
        action
    }
}

fn workflow_pause_stop(
    ui: &mut Ui,
    stopping: bool,
    read_only: bool,
    action: &mut Option<WorkflowUiAction>,
) {
    ui.horizontal_wrapped(|ui| {
        let pause = ui.add_enabled(
            !stopping && !read_only,
            e::Button::new(if stopping { "暂停中…" } else { "暂停" }).small(),
        );
        if pause.clicked() {
            *action = Some(WorkflowUiAction::Pause);
        }
        let stop = ui.add_enabled(
            !stopping && !read_only,
            e::Button::new(if stopping { "停止中…" } else { "停止" }).small(),
        );
        if stop.clicked() {
            *action = Some(WorkflowUiAction::Stop);
        }
    });
}

fn workflow_step(ui: &mut Ui, done: bool, active: bool, text: &str) {
    let (marker, color) = if done {
        ("完成", C::from_rgb(120, 190, 140))
    } else if active {
        ("进行", theme::ACCENT)
    } else {
        ("等待", theme::MUTED)
    };
    ui.horizontal_wrapped(|ui| {
        ui.add(e::Label::new(
            R::new(format!("[{marker}]")).size(11.).color(color),
        ));
        ui.add(
            e::Label::new(R::new(text).size(12.).color(if done || active {
                C::from_rgb(216, 219, 225)
            } else {
                theme::MUTED
            }))
            .wrap(),
        );
    });
}

fn render_workflow_conflicts(ui: &mut Ui, workflow: &WorkflowState) {
    if workflow.conflicts.is_empty() {
        return;
    }
    ui.add_space(4.);
    ui.label(
        R::new(format!(
            "需要处理的创作冲突（{}）",
            workflow.conflicts.len()
        ))
        .strong()
        .size(12.)
        .color(theme::DANGER),
    );
    for conflict in &workflow.conflicts {
        e::Frame::new()
            .fill(C::from_rgb(30, 33, 39))
            .corner_radius(6)
            .inner_margin(e::Margin::symmetric(9, 6))
            .show(ui, |ui| {
                ui.add(e::Label::new(R::new(conflict.title.as_str()).strong().size(12.)).wrap());
                ui.add(
                    e::Label::new(
                        R::new(conflict.detail.as_str())
                            .size(12.)
                            .color(theme::MUTED),
                    )
                    .wrap(),
                );
            });
        ui.add_space(3.);
    }
}
