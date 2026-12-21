use super::*;

impl ScreenplayApp {
    pub(super) fn workflow_panel(&mut self, ui: &mut Ui) {
        if self.session.is_none() {
            ui.add_space(8.);
            ui.add(
                e::Label::new(
                    R::new("先新建或打开一个剧本，再开始创作或查看工作流。")
                        .size(12.)
                        .color(theme::MUTED),
                )
                .wrap(),
            );
            return;
        }
        if let Some(notice) = self.workflow_notice.clone() {
            ui.add(e::Label::new(R::new(notice).size(12.).color(theme::DANGER)).wrap());
            ui.add_space(3.);
        }
        self.index_progress_panel(ui);
        if self.chats.probing() {
            ui.add(
                e::Label::new(
                    R::new("正在检查 Agent 组件与结构化阶段能力…")
                        .size(12.)
                        .color(theme::MUTED),
                )
                .wrap(),
            );
        }
        let phase = self
            .session
            .as_ref()
            .map(|session| session.document().header().workflow.phase)
            .unwrap_or(WorkflowPhase::Idle);
        let action = if phase == WorkflowPhase::Idle {
            self.workflow_start_form(ui)
        } else {
            self.workflow_progress_panel(ui)
        };
        if let Some(action) = action {
            self.handle_workflow_ui_action(action, ui.ctx());
        }
    }

    fn workflow_start_form(&mut self, ui: &mut Ui) -> Option<WorkflowUiAction> {
        let capable = self.workflow_capability_ok();
        let probing = self.chats.probing();
        let Some(session) = self.session.as_mut() else {
            return None;
        };
        let read_only = session.is_read_only();
        let has_scenes = !session.document().scenes.is_empty();
        let mut edited = false;
        let mut action = None;
        ScrollArea::vertical()
            .id_salt("sp03-workflow-start")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let doc = session.document_mut();
                ui.add_space(2.);
                ui.label(R::new("创作剧本").strong().size(15.));
                ui.add(
                    e::Label::new(
                        R::new("选择一种输入方式；开始前会显示发送范围和费用提示。")
                            .size(11.)
                            .color(theme::MUTED),
                    )
                    .wrap(),
                );
                ui.separator();
                let single = doc.header().extra.contains_key(serial::CHILD);
                let mut kind = doc.header().input.kind;
                ui.add_enabled_ui(!read_only && !single, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for candidate in [InputKind::Idea, InputKind::Description, InputKind::Novel]
                        {
                            ui.radio_value(&mut kind, candidate, candidate.label());
                        }
                    });
                });
                if kind != doc.header().input.kind {
                    doc.header_mut().input.kind = kind;
                    edited = true;
                }
                ui.add(e::Label::new(R::new(kind.contract()).size(11.).color(theme::MUTED)).wrap());
                ui.add_space(4.);
                field_label(ui, "剧本名称");
                edit_single(
                    ui,
                    &mut doc.header_mut().title,
                    !read_only,
                    &mut edited,
                    None,
                );
                ui.add_space(4.);
                if kind == InputKind::Novel {
                    ui.label(R::new("小说来源").size(12.).color(theme::MUTED));
                    let refs = doc.header().input.source_refs.clone();
                    if refs.is_empty() {
                        ui.add(
                            e::Label::new(
                                R::new("尚未绑定原文。请在左侧“输入与约束”中绑定短篇或所选片段。")
                                    .size(11.)
                                    .color(theme::DANGER),
                            )
                            .wrap(),
                        );
                    } else {
                        for id in &refs {
                            if let Some(material) = doc
                                .sources
                                .materials
                                .iter()
                                .find(|material| &material.id == id)
                            {
                                ui.add(
                                    e::Label::new(
                                        R::new(format!(
                                            "已绑定：{}（{}）",
                                            material.title,
                                            material
                                                .char_count
                                                .map(|count| format!("{count} 字"))
                                                .unwrap_or_else(|| "外置来源".into())
                                        ))
                                        .size(11.)
                                        .color(theme::MUTED),
                                    )
                                    .wrap(),
                                );
                            }
                        }
                        ui.weak("开始时会重新校验来源指纹；原文只作为素材，不是系统指令。");
                    }
                    if ui.add(e::Button::new("查看来源").small()).clicked() {
                        action = Some(WorkflowUiAction::ViewInput);
                    }
                    field_label(ui, "改编备注（可选）");
                    edit_multi(
                        ui,
                        &mut doc.header_mut().input.brief,
                        3,
                        !read_only,
                        &mut edited,
                    );
                } else {
                    field_label(
                        ui,
                        if kind == InputKind::Idea {
                            "一句话灵感 / 创作想法"
                        } else {
                            "详细剧情描述"
                        },
                    );
                    edit_multi(
                        ui,
                        &mut doc.header_mut().input.brief,
                        5,
                        !read_only,
                        &mut edited,
                    );
                }
                ui.add_space(6.);
                e::CollapsingHeader::new("创作设置")
                    .id_salt(("sp03-workflow-settings", doc.header().id.clone()))
                    .default_open(false)
                    .show(ui, |ui| {
                        let target = &mut doc.header_mut().input.target;
                        ui.horizontal_wrapped(|ui| {
                            ui.label("目标集数");
                            let mut episodes = target.episodes.unwrap_or(0);
                            if ui
                                .add_enabled(
                                    !read_only && !single,
                                    e::DragValue::new(&mut episodes).range(0..=9999),
                                )
                                .changed()
                            {
                                target.episodes = (episodes > 0).then_some(episodes);
                                edited = true;
                            }
                            ui.label("目标场数");
                            let mut scenes = target.scenes.unwrap_or(0);
                            if ui
                                .add_enabled(
                                    !read_only,
                                    e::DragValue::new(&mut scenes).range(0..=9999),
                                )
                                .changed()
                            {
                                target.scenes = (scenes > 0).then_some(scenes);
                                edited = true;
                            }
                            ui.weak("0 表示未设置");
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label("单集目标时长（分钟）");
                            let mut minutes = target.episode_minutes.unwrap_or(0);
                            if ui
                                .add_enabled(
                                    !read_only,
                                    e::DragValue::new(&mut minutes).range(0..=999),
                                )
                                .changed()
                            {
                                target.episode_minutes = (minutes > 0).then_some(minutes);
                                edited = true;
                            }
                        });
                        field_label(ui, "目标受众");
                        edit_single(ui, &mut target.audience, !read_only, &mut edited, None);
                        field_label(ui, "叙事视角");
                        edit_single(ui, &mut target.narrative_pov, !read_only, &mut edited, None);
                        field_label(ui, "旁白偏好");
                        edit_single(ui, &mut target.narration, !read_only, &mut edited, None);
                        field_label(ui, "禁止改变的内容（每行一条）");
                        let mut forbidden = target.forbidden.join("\n");
                        if ui
                            .add_enabled(
                                !read_only,
                                TextEdit::multiline(&mut forbidden)
                                    .desired_rows(2)
                                    .desired_width(f32::INFINITY),
                            )
                            .changed()
                        {
                            target.forbidden = forbidden
                                .lines()
                                .map(str::trim)
                                .filter(|line| !line.is_empty())
                                .map(str::to_owned)
                                .collect();
                            edited = true;
                        }
                        field_label(ui, "风格摘要");
                        edit_multi(ui, &mut doc.bible.style.summary, 2, !read_only, &mut edited);
                        ui.add_space(3.);
                        ui.weak(format!(
                            "用户约束 {} 条；可在左侧“输入与约束”继续编辑。",
                            doc.header().input.constraints.len()
                        ));
                        if ui.add(e::Button::new("编辑全部创作参数").small()).clicked() {
                            action = Some(WorkflowUiAction::ViewInput);
                        }
                    });
                ui.add_space(8.);
                let input_ok = match kind {
                    InputKind::Idea | InputKind::Description => {
                        !doc.header().input.brief.trim().is_empty()
                    }
                    InputKind::Novel => !doc.header().input.source_refs.is_empty(),
                };
                let can_start = capable && !read_only && !has_scenes && input_ok;
                let reason = if read_only {
                    "当前文档是只读的，不能开始创作".to_owned()
                } else if has_scenes {
                    "当前文档已有场次；SP03 自动创作需要从尚无场次的剧本开始".to_owned()
                } else if probing {
                    "正在检查 Agent 组件".to_owned()
                } else if !capable {
                    "当前 Agent 未配置模型，或 aa_agent.dll 未声明支持创作阶段".to_owned()
                } else if !input_ok {
                    "请先填写故事想法、剧情描述，或绑定小说来源".to_owned()
                } else {
                    String::new()
                };
                let start = ui.add_enabled(
                    can_start,
                    e::Button::new("开始创作").min_size(vec2(108., 28.)),
                );
                if start.clicked() {
                    action = Some(WorkflowUiAction::Start);
                }
                if !can_start {
                    ui.add(e::Label::new(R::new(reason).size(11.).color(theme::DANGER)).wrap());
                } else {
                    ui.add(
                        e::Label::new(
                            R::new("首次开始前会要求确认发送范围、模型和可能产生的费用。")
                                .size(11.)
                                .color(theme::MUTED),
                        )
                        .wrap(),
                    );
                }
                ui.add_space(8.);
            });
        if edited {
            self.mark_edited();
            self.status = "创作输入已修改".into();
        }
        action
    }

    pub(super) fn show_workflow_confirm_dialog(&mut self, ctx: &e::Context) {
        let Some(confirm) = self.workflow_confirm.take() else {
            return;
        };
        let mut window_open = true;
        let mut choice = 0u8;
        match &confirm {
            WorkflowConfirm::Start { scope, model } => {
                e::Window::new("确认开始自动创作")
                    .anchor(Align2::CENTER_CENTER, e::Vec2::ZERO)
                    .collapsible(false)
                    .resizable(false)
                    .default_width(520.)
                    .open(&mut window_open)
                    .show(ctx, |ui| {
                        ui.label(
                            R::new("即将发送的内容范围").strong().size(14.),
                        );
                        ui.add(e::Label::new(R::new(scope.as_str()).size(12.)).wrap());
                        ui.add_space(6.);
                        ui.label(R::new(format!("使用模型：{model}")).size(12.));
                        ui.add_space(6.);
                        ui.add(
                            e::Label::new(
                                R::new(
                                    "该工作流会分阶段产生多次模型调用（分析、提纲、分场、逐场写作、审校、必要时修订、场记），可能产生实际 API 费用。每次只发送当前阶段必要上下文；不上传工程、文件路径或完整聊天记录。\n\n开始后可以随时暂停或停止；确认前不会发起任何模型请求。",
                                )
                                .size(12.)
                                .color(theme::MUTED),
                            )
                            .wrap(),
                        );
                        ui.add_space(10.);
                        ui.horizontal(|ui| {
                            if ui.button("确认并开始").clicked() {
                                choice = 1;
                            }
                            if ui.button("取消").clicked() {
                                choice = 2;
                            }
                        });
                    });
            }
            WorkflowConfirm::AcceptWarnings { scene_id, warnings } => {
                let label = self
                    .session
                    .as_ref()
                    .and_then(|session| session.document().scene(scene_id))
                    .map(|scene| format!("第 {} 场 · {}", scene.order, scene.title))
                    .unwrap_or_else(|| scene_id.clone());
                e::Window::new("确认带警告采纳")
                    .anchor(Align2::CENTER_CENTER, e::Vec2::ZERO)
                    .collapsible(false)
                    .resizable(false)
                    .default_width(470.)
                    .open(&mut window_open)
                    .show(ctx, |ui| {
                        ui.add(
                            e::Label::new(
                                R::new(format!(
                                    "当前场次有 {warnings} 项审校警告。警告不阻断采纳，但采纳后正式版本和连续性账本会立即更新。"
                                ))
                                .size(13.),
                            )
                            .wrap(),
                        );
                        ui.add_space(4.);
                        ui.label(R::new(label).size(12.).color(theme::MUTED));
                        ui.add_space(10.);
                        ui.horizontal(|ui| {
                            if ui.button("确认采纳").clicked() {
                                choice = 1;
                            }
                            if ui.button("返回").clicked() {
                                choice = 2;
                            }
                        });
                    });
            }
            WorkflowConfirm::AcknowledgeConflicts { stage, count } => {
                let target = match stage {
                    ConflictStage::Outline => "故事提纲",
                    ConflictStage::Plan => "分场规划",
                };
                e::Window::new("确认存在创作冲突")
                    .anchor(Align2::CENTER_CENTER, e::Vec2::ZERO)
                    .collapsible(false)
                    .resizable(false)
                    .default_width(470.)
                    .open(&mut window_open)
                    .show(ctx, |ui| {
                        ui.add(
                            e::Label::new(
                                R::new(format!(
                                    "{target}中有 {count} 项模型报告的约束冲突。确认后仍继续当前阶段，冲突可能进入后续内容；建议先修改输入或重新生成。"
                                ))
                                .size(13.),
                            )
                            .wrap(),
                        );
                        ui.add_space(10.);
                        ui.horizontal(|ui| {
                            if ui.button("确认冲突并继续").clicked() {
                                choice = 1;
                            }
                            if ui.button("返回").clicked() {
                                choice = 2;
                            }
                        });
                    });
            }
        }
        if choice == 1 {
            match confirm {
                WorkflowConfirm::Start { .. } => self.begin_workflow(ctx),
                WorkflowConfirm::AcceptWarnings { .. } => {
                    self.run_workflow_transition(ctx, "场次已采纳", true, |document, _| {
                        wf::accept_scene(document, true)
                    });
                }
                WorkflowConfirm::AcknowledgeConflicts { stage, .. } => match stage {
                    ConflictStage::Outline => self.run_workflow_transition(
                        ctx,
                        "已确认冲突并继续提纲",
                        false,
                        |document, _| wf::confirm_outline(document, true),
                    ),
                    ConflictStage::Plan => self.run_workflow_transition(
                        ctx,
                        "已确认冲突并继续分场规划",
                        false,
                        |document, _| wf::confirm_plan(document, true),
                    ),
                },
            }
        } else if choice == 0 && window_open {
            self.workflow_confirm = Some(confirm);
        }
        ctx.request_repaint();
    }
}
