use super::*;

impl ScreenplayApp {
    pub(super) fn current_document_key(&self) -> String {
        self.session
            .as_ref()
            .map(|session| session.document().header().id.clone())
            .unwrap_or_default()
    }

    pub(super) fn sync_chat_document(&mut self, ctx: &e::Context) {
        let key = self.current_document_key();
        if self.chats.current_key() == key {
            return;
        }
        self.chats.switch(&key, ctx);
        self.chat_send_requested = false;
        self.chat_retry = None;
        self.doc_epoch = self.doc_epoch.wrapping_add(1);
        self.clear_selected_text();
    }

    pub(super) fn refresh_chat(&mut self, ctx: &e::Context) {
        self.invalidate_chat_context(ctx);
        self.chats.poll();
        if self.chats.has_pending() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    fn invalidate_chat_context(&mut self, ctx: &e::Context) {
        let Some(active) = self.chats.active_info() else {
            return;
        };
        let stale = match active.pin.scope {
            ContextScope::None => false,
            ContextScope::Selection => active.doc_epoch != self.doc_epoch,
            ContextScope::CurrentScene => {
                let Some(session) = self.session.as_ref() else {
                    self.chats
                        .invalidate_active("输入已变化，已忽略该回复", ctx);
                    return;
                };
                let snapshot = context_snapshot(
                    Some(session.document()),
                    ContextScope::CurrentScene,
                    active.pin.scene_id.as_deref(),
                    None,
                );
                match snapshot {
                    Ok(snapshot) => snapshot.version != active.input_version,
                    Err(_) => true,
                }
            }
        };
        if stale {
            self.chats
                .invalidate_active("输入已变化，已忽略该回复", ctx);
        }
    }

    pub(super) fn handle_chat_send(&mut self, ctx: &e::Context) {
        let retry = self.chat_retry.take();
        if !self.chat_send_requested && retry.is_none() {
            return;
        }
        self.chat_send_requested = false;
        if self.chats.usable_capability().is_none() {
            self.chats.current_mut().notice =
                Some("Agent 当前不可用，请查看上方组件状态并重新加载".into());
            return;
        }
        let selected = self.selected_text.clone();
        let prepared = (|| -> Result<(screenplay_core::BuiltRequest, ContextPin), String> {
            let document = self.session.as_ref().map(|session| session.document());
            let has_scene = match &self.selection {
                Selection::Scene(id) => document.and_then(|doc| doc.scene(id)).is_some(),
                _ => false,
            };
            let scene_id = match &self.selection {
                Selection::Scene(id) if has_scene => Some(id.clone()),
                _ => None,
            };
            let preference = self.chats.current().preference;
            let scope = preference.resolve(has_scene, selected.is_some());
            let stage = self.chats.current().stage();
            let history = self.chats.current().completed_history();
            let question = if let Some(id) = retry {
                self.chats
                    .current()
                    .turns
                    .iter()
                    .find(|turn| turn.id == id)
                    .map(|turn| turn.question.clone())
                    .ok_or_else(|| "找不到要重试的回复".to_owned())?
            } else {
                self.chats.current().draft.trim().to_owned()
            };
            if question.is_empty() {
                return Err("请输入问题或需要参考的文本".into());
            }
            let request_id = chat::new_request_id();
            let built = screenplay_core::build_request(
                document,
                &request_id,
                stage,
                scope,
                scene_id.as_deref(),
                selected.as_deref(),
                &history,
                &question,
            )
            .map_err(|error| error.to_string())?;
            let pin = ContextPin {
                scope,
                scene_id: (scope == ContextScope::CurrentScene)
                    .then_some(scene_id)
                    .flatten(),
            };
            Ok((built, pin))
        })();
        let (built, pin) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                self.chats.current_mut().notice = Some(error);
                return;
            }
        };
        self.chats.current_mut().notice = None;
        if let Err(error) =
            self.chats
                .start_request(built.request, built.summary, pin, self.doc_epoch, retry)
        {
            self.chats.current_mut().notice = Some(error);
            return;
        }
        self.status = "已发送给 Agent".into();
        ctx.request_repaint();
    }

    pub(super) fn capture_text_selection(&mut self, ctx: &e::Context) {
        if self.agent_mode != AgentMode::Chat
            || self.session.is_none()
            || self.new_dialog.is_some()
            || self.confirm.is_some()
            || self.error.is_some()
            || self.chats.current_key() != self.current_document_key()
        {
            return;
        }
        if ctx.memory(|memory| memory.focused()) == Some(agent_input_id()) {
            return;
        }
        let (settled, cleared) = ctx.output(|output| {
            let settled = output
                .commands
                .iter()
                .rev()
                .find_map(|command| match command {
                    e::OutputCommand::TextSelectionSettled(text) => Some(text.clone()),
                    _ => None,
                });
            let cleared = output.events.iter().rev().any(|event| match event {
                e::output::OutputEvent::TextSelectionChanged(info) => info
                    .text_selection
                    .as_ref()
                    .is_some_and(|selection| selection.is_empty()),
                _ => false,
            });
            (settled, cleared)
        });
        if let Some(text) = settled {
            if text.is_empty() {
                return;
            }
            let chars = text.chars().count();
            let limit = aa_agent_api::MAX_SELECTION_CHARS;
            let truncated = chars > limit;
            let stored = if truncated {
                text.chars().take(limit + 1).collect()
            } else {
                text
            };
            self.selected_text = Some(stored);
            self.selected_text_chars = chars;
            self.selected_text_truncated = truncated;
        } else if cleared {
            self.clear_selected_text();
        }
    }

    pub(super) fn agent_panel(&mut self, ui: &mut Ui) {
        self.sync_chat_document(ui.ctx());
        self.agent_header(ui);
        self.agent_mode_bar(ui);
        ui.separator();
        match self.agent_mode {
            AgentMode::Chat => {
                self.agent_context_bar(ui);
                ui.separator();
                let bottom_height = 118.0;
                let messages_height = (ui.available_height() - bottom_height).max(96.0);
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), messages_height),
                    Layout::top_down(Align::Min),
                    |ui| self.agent_messages(ui),
                );
                ui.separator();
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), bottom_height),
                    Layout::top_down(Align::Min),
                    |ui| self.agent_composer(ui),
                );
            }
            AgentMode::Create => self.workflow_panel(ui),
        }
    }

    fn agent_mode_bar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.agent_mode, AgentMode::Chat, "对话");
            ui.selectable_value(&mut self.agent_mode, AgentMode::Create, "创作");
            if self.workflow.has_active() {
                ui.add(
                    e::Label::new(R::new("创作请求在后台运行").size(11.).color(theme::MUTED))
                        .truncate(),
                );
            }
        });
    }

    fn agent_header(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(R::new("剧本 Agent").strong().size(16.));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let probing = self.chats.probing();
                if ui
                    .add_enabled(!probing, e::Button::new("重新加载").small())
                    .on_hover_text("重新读取主程序的模型配置并检查 aa_agent.dll")
                    .clicked()
                {
                    self.chats.reload(ui.ctx());
                }
            });
        });
        let status = agent_status_view(&self.chats);
        let response =
            ui.add(e::Label::new(R::new(status.text).size(12.).color(status.color)).truncate());
        if let Some(tooltip) = status.tooltip {
            response.on_hover_text(tooltip);
        }
        let usage = match self.agent_mode {
            AgentMode::Chat => {
                format!("本会话用量：{}", self.chats.current().usage_total().label())
            }
            AgentMode::Create => self
                .session
                .as_ref()
                .map(|session| {
                    format!(
                        "本次工作流用量：{}",
                        session.document().header().workflow.usage.label()
                    )
                })
                .unwrap_or_else(|| "本次工作流用量：暂无".into()),
        };
        ui.add(
            e::Label::new(
                R::new(format!("{usage} · 配置只读，修改请到主程序 AI 设置"))
                    .size(11.)
                    .color(theme::MUTED),
            )
            .truncate(),
        )
        .on_hover_text(
            "工作台只读取主程序的模型配置；修改后点击重新加载。用量只统计服务端上报值。",
        );
    }

    fn agent_context_bar(&mut self, ui: &mut Ui) {
        let mut preference = self.chats.current().preference;
        let has_scene = matches!(&self.selection, Selection::Scene(id) if self.session.as_ref().is_some_and(|session| session.document().scene(id).is_some()));
        let has_selection = self.selected_text.is_some();
        let mut clear_selection = false;
        ui.horizontal(|ui| {
            ui.add(e::Label::new(
                R::new("上下文").size(11.).color(theme::MUTED),
            ))
            .on_hover_text(
                "默认只发送所选范围和有界对话历史，不会自动上传来源全文、文件路径或工程。",
            );
            e::ComboBox::from_id_salt("agent-context-preference")
                .selected_text(preference.label())
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut preference, ContextPreference::Auto, "自动");
                    ui.add_enabled_ui(has_scene, |ui| {
                        ui.selectable_value(&mut preference, ContextPreference::Scene, "当前场次");
                    });
                    ui.add_enabled_ui(has_selection, |ui| {
                        ui.selectable_value(
                            &mut preference,
                            ContextPreference::Selection,
                            "选中文本",
                        );
                    });
                    ui.selectable_value(&mut preference, ContextPreference::None, "仅问题");
                });
            if has_selection && ui.add(e::Button::new("清除选区").small()).clicked() {
                clear_selection = true;
            }
        });
        if clear_selection {
            self.selected_text = None;
            self.selected_text_chars = 0;
            self.selected_text_truncated = false;
            if preference == ContextPreference::Selection {
                preference = ContextPreference::Auto;
            }
        }
        self.chats.current_mut().preference = preference;
        let has_selection = self.selected_text.is_some();
        let scope = preference.resolve(has_scene, has_selection);
        let selected = self.selected_text.as_deref();
        let scene_id = match &self.selection {
            Selection::Scene(id) if has_scene => Some(id.as_str()),
            _ => None,
        };
        let document = self.session.as_ref().map(|session| session.document());
        let snapshot = context_snapshot(document, scope, scene_id, selected);
        let history_turns = self.chats.current().completed_history().len();
        match snapshot {
            Ok(snapshot) => {
                let unscoped = snapshot
                    .context
                    .scene
                    .as_ref()
                    .is_some_and(|scene| scene.char_count() > aa_agent_api::MAX_SCENE_CHARS);
                let selection_over = scope == ContextScope::Selection
                    && (self.selected_text_truncated
                        || self.selected_text_chars > aa_agent_api::MAX_SELECTION_CHARS);
                if unscoped {
                    ui.add(
                        e::Label::new(
                            R::new(format!(
                                "当前场次 {} 字，超过 {} 字上限",
                                snapshot.context_chars,
                                aa_agent_api::MAX_SCENE_CHARS
                            ))
                            .size(11.)
                            .color(theme::DANGER),
                        )
                        .wrap(),
                    );
                } else if selection_over {
                    ui.add(
                        e::Label::new(
                            R::new(format!(
                                "选中文本 {} 字，超过 {} 字上限",
                                self.selected_text_chars,
                                aa_agent_api::MAX_SELECTION_CHARS
                            ))
                            .size(11.)
                            .color(theme::DANGER),
                        )
                        .wrap(),
                    );
                } else {
                    let scope_text = match scope {
                        ContextScope::None => "仅问题".to_owned(),
                        ContextScope::CurrentScene => format!(
                            "当前场次《{}》",
                            snapshot.scene_title.as_deref().unwrap_or("未命名")
                        ),
                        ContextScope::Selection => "选中文本".to_owned(),
                    };
                    ui.add(
                        e::Label::new(
                            R::new(format!(
                                "下次发送：{scope_text}（{} 字）",
                                snapshot.context_chars
                            ))
                            .size(11.)
                            .color(theme::MUTED),
                        )
                        .wrap(),
                    );
                }
            }
            Err(error) => {
                ui.add(
                    e::Label::new(
                        R::new(format!("上下文不可用：{error}"))
                            .size(11.)
                            .color(theme::DANGER),
                    )
                    .wrap(),
                );
            }
        }
        ui.add(
            e::Label::new(
                R::new(format!(
                    "历史：已完成 {history_turns} 轮，发送时按预算保留最近轮次"
                ))
                .size(11.)
                .color(theme::MUTED),
            )
            .wrap(),
        );
        if let Some(notice) = self.chats.current().notice.as_deref() {
            ui.add(e::Label::new(R::new(notice).size(11.).color(theme::DANGER)).wrap());
        }
    }

    fn agent_messages(&mut self, ui: &mut Ui) {
        let mut retry = None;
        let busy = self.chats.active_info().is_some();
        {
            let key = self.chats.current_key();
            let session = self.chats.current();
            chat_messages(ui, key, session, busy, &mut retry);
        }
        if retry.is_some() {
            self.chat_retry = retry;
        }
    }

    fn agent_composer(&mut self, ui: &mut Ui) {
        let mut draft = std::mem::take(&mut self.chats.current_mut().draft);
        let busy = self.chats.active_info().is_some();
        let stopping = self.chats.stopping();
        let usable = self.chats.usable_capability().is_some();
        let mut stage = self.chats.current().stage();
        let mut ime_event = false;
        let mut preedit = None;
        let enter = ui.input(|input| {
            for event in &input.events {
                if let e::Event::Ime(ime) = event {
                    ime_event = true;
                    match ime {
                        e::ImeEvent::Preedit { text, .. } => preedit = Some(!text.is_empty()),
                        e::ImeEvent::Commit(_) => preedit = Some(false),
                        _ => {}
                    }
                }
            }
            input.key_pressed(e::Key::Enter) && !input.modifiers.shift
        });
        if let Some(state) = preedit {
            self.ime_composing = state;
        }
        let response = ui
            .add(
                e::TextEdit::multiline(&mut draft)
                    .id(agent_input_id())
                    .hint_text("输入问题或需要参考的文本…")
                    .desired_rows(3)
                    .desired_width(f32::INFINITY),
            )
            .on_hover_text("Enter 发送 · Shift+Enter 换行");
        let draft_nonempty = !draft.trim().is_empty();
        if chat_send_on_enter(
            response.has_focus(),
            enter,
            ui.input(|input| input.modifiers.shift),
            ime_event,
            self.ime_composing,
            usable,
            busy,
            draft_nonempty,
        ) {
            self.chat_send_requested = true;
        }
        ui.horizontal(|ui| {
            ui.selectable_value(&mut stage, GenerationStage::Qa, "问答");
            ui.selectable_value(&mut stage, GenerationStage::Suggestion, "建议");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if busy {
                    let stop = ui.add_enabled(
                        !stopping,
                        e::Button::new(if stopping { "停止中…" } else { "停止" }),
                    );
                    if stop.clicked() {
                        self.chats.request_stop(ui.ctx());
                    }
                } else {
                    let send = ui.add_enabled(usable && draft_nonempty, e::Button::new("发送"));
                    let send = if !usable {
                        send.on_disabled_hover_text("Agent 组件不可用，请查看上方状态")
                    } else if !draft_nonempty {
                        send.on_disabled_hover_text("请输入问题或需要参考的文本")
                    } else {
                        send
                    };
                    if send.clicked() {
                        self.chat_send_requested = true;
                    }
                }
            });
        });
        self.chats.current_mut().stage = Some(stage);
        self.chats.current_mut().draft = draft;
    }
}

struct AgentStatusView {
    text: String,
    color: C,
    tooltip: Option<String>,
}

fn agent_status_view(store: &ChatStore) -> AgentStatusView {
    if store.probing() {
        return AgentStatusView {
            text: "正在检查 Agent 组件…".into(),
            color: theme::MUTED,
            tooltip: None,
        };
    }
    match store.capability() {
        None => AgentStatusView {
            text: "Agent 状态未知".into(),
            color: theme::MUTED,
            tooltip: None,
        },
        Some(Ok(capability)) if capability.configured => AgentStatusView {
            text: format!("● 本地组件已就绪 · {}", capability.model),
            color: C::from_rgb(120, 190, 140),
            tooltip: Some("能力探测不会发送模型请求；当前显示的是主程序保存的模型。".into()),
        },
        Some(Ok(capability)) => {
            let mut text = "● 未配置模型".to_owned();
            if !capability.model.trim().is_empty() {
                text.push_str(&format!(" · {}", capability.model));
            }
            AgentStatusView {
                text,
                color: theme::DANGER,
                tooltip: Some(format!(
                    "{}\n请在主程序「编辑 → AI 设置」保存配置后点击重新加载。",
                    capability.error.as_deref().unwrap_or("模型配置不完整")
                )),
            }
        }
        Some(Err(ClientError::MissingDll(path))) => AgentStatusView {
            text: "离线：未找到 aa_agent.dll".into(),
            color: theme::DANGER,
            tooltip: Some(format!(
                "离线编辑仍可用。将同版本 aa_agent.dll 放到 {} 后点击重新加载。",
                path.display()
            )),
        },
        Some(Err(ClientError::Unsupported)) => AgentStatusView {
            text: "离线：aa_agent.dll 版本不支持".into(),
            color: theme::DANGER,
            tooltip: Some(
                "当前 aa_agent.dll 不支持剧本对话。请退出工作台和动画编辑器，更新同版本组件后重启。"
                    .into(),
            ),
        },
        Some(Err(error)) => AgentStatusView {
            text: "离线：Agent 组件不可用".into(),
            color: theme::DANGER,
            tooltip: Some(error.to_string()),
        },
    }
}

fn agent_input_id() -> e::Id {
    e::Id::unique("screenplay-agent-input")
}

pub(super) fn chat_send_on_enter(
    focused: bool,
    enter: bool,
    shift: bool,
    ime_event: bool,
    ime_composing: bool,
    usable: bool,
    busy: bool,
    draft_nonempty: bool,
) -> bool {
    focused && enter && !shift && !ime_event && !ime_composing && usable && !busy && draft_nonempty
}

fn chat_messages(
    ui: &mut Ui,
    key: &str,
    session: &crate::chat::ChatSession,
    busy: bool,
    retry: &mut Option<u64>,
) {
    ScrollArea::vertical()
        .id_salt(("agent-messages", key))
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if session.turns.is_empty() {
                ui.add_space(10.);
                ui.add(
                    e::Label::new(
                        R::new("可以直接提问，或让 Agent 给出参考文本。")
                            .strong()
                            .size(14.),
                    )
                    .wrap(),
                );
                ui.add_space(4.);
                ui.add(
                    e::Label::new(
                        R::new(
                            "回复仅显示供复制，不会自动修改或保存剧本。Agent 没有工程和文件写入权限。",
                        )
                        .size(12.)
                        .color(theme::MUTED),
                    )
                    .wrap(),
                );
                ui.add_space(6.);
                ui.add(
                    e::Label::new(
                        R::new(
                            "默认只发送所选范围和有界对话历史；不会自动上传来源全文、文件路径或动画工程。",
                        )
                        .size(12.)
                        .color(theme::MUTED),
                    )
                    .wrap(),
                );
                return;
            }
            let count = session.turns.len();
            for (index, turn) in session.turns.iter().enumerate() {
                chat_turn(ui, turn, busy, index + 1 == count, retry);
                ui.add_space(8.);
            }
        });
}

fn chat_turn(ui: &mut Ui, turn: &ChatTurn, busy: bool, is_last: bool, retry: &mut Option<u64>) {
    chat_bubble(ui, "你", turn.question.as_str(), C::from_rgb(37, 52, 70));
    ui.add_space(4.);
    let width = ui.available_width();
    e::Frame::new()
        .fill(C::from_rgb(32, 35, 41))
        .corner_radius(8)
        .inner_margin(e::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width((width - 24.).max(80.));
            ui.horizontal(|ui| {
                ui.add(e::Label::new(R::new("Agent").size(11.).color(theme::MUTED)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if is_last
                        && !busy
                        && matches!(turn.status, TurnStatus::Failed | TurnStatus::Cancelled)
                        && ui.add(e::Button::new("重试").small()).clicked()
                    {
                        *retry = Some(turn.id);
                    }
                    if !turn.answer.is_empty() && ui.add(e::Button::new("复制").small()).clicked()
                    {
                        ui.ctx().copy_text(turn.answer.clone());
                    }
                });
            });
            if !turn.thinking.is_empty() {
                e::CollapsingHeader::new("思考过程")
                    .id_salt(("agent-thinking", turn.id))
                    .default_open(false)
                    .show(ui, |ui| {
                        ui.add(
                            e::Label::new(
                                R::new(turn.thinking.as_str()).size(12.).color(theme::MUTED),
                            )
                            .wrap(),
                        );
                    });
            }
            if !turn.answer.is_empty() {
                ui.add(e::Label::new(R::new(turn.answer.as_str()).size(14.)).wrap());
            }
            match turn.status {
                TurnStatus::Streaming => {
                    ui.add(
                        e::Label::new(
                            R::new(if turn.answer.is_empty() {
                                "正在等待模型返回…"
                            } else {
                                "生成中…"
                            })
                            .size(11.)
                            .color(theme::ACCENT),
                        )
                        .wrap(),
                    );
                }
                TurnStatus::Failed => {
                    ui.add(
                        e::Label::new(
                            R::new(format!(
                                "生成失败：{}",
                                turn.error.as_deref().unwrap_or("未知错误")
                            ))
                            .size(11.)
                            .color(theme::DANGER),
                        )
                        .wrap(),
                    );
                }
                TurnStatus::Cancelled => {
                    ui.add(
                        e::Label::new(
                            R::new(format!(
                                "已停止：{}",
                                turn.error.as_deref().unwrap_or("已停止生成")
                            ))
                            .size(11.)
                            .color(theme::MUTED),
                        )
                        .wrap(),
                    );
                }
                TurnStatus::Finished => {}
            }
            if let Some(summary) = &turn.summary {
                ui.add(
                    e::Label::new(
                        R::new(format!(
                            "本次发送：{} · 阶段：{}",
                            summary,
                            turn.stage.label()
                        ))
                        .size(11.)
                        .color(theme::MUTED),
                    )
                    .wrap(),
                );
            }
            ui.add(e::Label::new(R::new(turn.usage_label()).size(11.).color(theme::MUTED)).wrap());
        });
}

fn chat_bubble(ui: &mut Ui, title: &str, text: &str, fill: C) {
    let width = ui.available_width();
    e::Frame::new()
        .fill(fill)
        .corner_radius(8)
        .inner_margin(e::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width((width - 24.).max(80.));
            ui.add(e::Label::new(R::new(title).size(11.).color(theme::MUTED)).wrap());
            ui.add(e::Label::new(R::new(text).size(14.)).wrap());
        });
}
