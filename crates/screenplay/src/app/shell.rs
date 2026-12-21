use super::*;

impl ScreenplayApp {
    pub(super) fn handle_close(&mut self, ctx: &e::Context) {
        if self.force_close {
            return;
        }
        if ctx.input(|input| input.viewport().close_requested())
            && self.dirty
            && self.session.is_some()
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if self.confirm.is_none() {
                self.confirm = Some(Confirm {
                    action: PendingAction::Close,
                });
            }
        }
    }

    pub(super) fn handle_shortcuts(&mut self, ctx: &e::Context) {
        if ctx.egui_wants_keyboard_input()
            || self.new_dialog.is_some()
            || self.confirm.is_some()
            || self.error.is_some()
            || self.handoff_open()
        {
            return;
        }
        let save_as = KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::S);
        let save = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
        let new = KeyboardShortcut::new(Modifiers::COMMAND, Key::N);
        let open = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
        if ctx.input_mut(|input| input.consume_shortcut(&new)) {
            self.request_new();
        } else if ctx.input_mut(|input| input.consume_shortcut(&open)) {
            self.pick_open();
        } else if ctx.input_mut(|input| input.consume_shortcut(&save_as)) {
            if let Err(error) = self.save_as_dialog() {
                self.error = Some(format!("另存为失败：{error:#}"));
            }
        } else if ctx.input_mut(|input| input.consume_shortcut(&save)) {
            if let Err(error) = self.save_current() {
                self.error = Some(format!("保存失败：{error:#}"));
            }
        }
    }

    pub(super) fn update_window_title(&mut self, ctx: &e::Context) {
        let title = match &self.session {
            Some(session) => {
                let title = session.document().title();
                let title = if title.trim().is_empty() {
                    "未命名剧本"
                } else {
                    title
                };
                format!(
                    "{}{} - AnimationAgent 剧本工作台",
                    title,
                    if self.dirty { "*" } else { "" }
                )
            }
            None => "未命名剧本 - AnimationAgent 剧本工作台".into(),
        };
        if self.window_title != title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }
    }

    pub(super) fn menu_bar(&mut self, ui: &mut Ui) {
        e::MenuBar::new()
            .style(|style: &mut e::Style| {
                e::menu::menu_style(style);
                style.spacing.button_padding = vec2(7., 3.);
                style.spacing.item_spacing.x = 3.;
            })
            .ui(ui, |ui| {
                ui.menu_button("文件", |ui| {
                    ui.set_min_width(220.);
                    if menu_item(ui, "新建剧本", Some("Ctrl+N"), true) {
                        self.request_new();
                    }
                    if menu_item(ui, "打开剧本…", Some("Ctrl+O"), true) {
                        self.pick_open();
                    }
                    ui.separator();
                    let can_save = self.session.as_ref().is_some_and(|s| !s.is_read_only());
                    if menu_item(ui, "保存", Some("Ctrl+S"), can_save)
                        && let Err(error) = self.save_current()
                    {
                        self.error = Some(format!("保存失败：{error:#}"));
                    }
                    if menu_item(ui, "另存为…", Some("Ctrl+Shift+S"), self.session.is_some())
                        && let Err(error) = self.save_as_dialog()
                    {
                        self.error = Some(format!("另存为失败：{error:#}"));
                    }
                    ui.separator();
                    if menu_item(ui, "退出", None, true) {
                        self.request_close(ui.ctx());
                    }
                });
                ui.menu_button("编辑", |ui| {
                    ui.set_min_width(190.);
                    menu_item(ui, "撤销（暂未实现）", None, false);
                    menu_item(ui, "重做（暂未实现）", None, false);
                });
                ui.menu_button("视图", |ui| {
                    ui.checkbox(&mut self.show_nav, "显示结构导航");
                    ui.separator();
                    ui.selectable_value(&mut self.left_tab, LeftTab::Editor, "编辑剧本");
                    ui.selectable_value(&mut self.left_tab, LeftTab::Properties, "属性面板");
                    ui.selectable_value(&mut self.left_tab, LeftTab::Review, "审校与差异");
                });
                ui.menu_button("工具", |ui| {
                    ui.set_min_width(260.);
                    if menu_item(ui, "校验文档", None, self.session.is_some()) {
                        self.validate_document();
                    }
                    ui.separator();
                    if menu_item(
                        ui,
                        "发送到动画编辑器…",
                        None,
                        self.session.is_some()
                            && self.new_dialog.is_none()
                            && self.confirm.is_none()
                            && self.error.is_none()
                            && !self.handoff_open(),
                    ) {
                        self.request_handoff();
                    }
                });
                ui.menu_button("帮助", |ui| {
                    if menu_item(ui, "键盘快捷键", None, true) {
                        self.shortcuts_open = true;
                    }
                    if menu_item(ui, "关于", None, true) {
                        self.about_open = true;
                    }
                });
            });
    }

    pub(super) fn workspace(&mut self, ui: &mut Ui) {
        let full_height = ui.available_height();
        let full_width = ui.available_width();
        ui.horizontal(|ui| {
            if self.show_nav {
                let nav_width = 208.0_f32.min((full_width * 0.35).max(160.0));
                ui.push_id("screenplay-nav-pane", |ui| {
                    ui.allocate_ui_with_layout(
                        vec2(nav_width, full_height),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(nav_width);
                            ui.set_max_width(nav_width);
                            self.nav_panel(ui);
                        },
                    );
                });
                ui.separator();
            }
            ui.push_id("screenplay-editor-pane", |ui| {
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), full_height),
                    Layout::top_down(Align::Min),
                    |ui| self.editor_area(ui),
                );
            });
        });
    }

    fn editor_area(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let label = if self.show_nav {
                "‹ 导航"
            } else {
                "› 导航"
            };
            if ui
                .add(e::Button::new(label).small())
                .on_hover_text("展开或折叠左侧结构导航")
                .clicked()
            {
                self.show_nav = !self.show_nav;
            }
            ui.separator();
            ui.selectable_value(&mut self.left_tab, LeftTab::Editor, "编辑");
            ui.selectable_value(&mut self.left_tab, LeftTab::Properties, "属性");
            ui.selectable_value(&mut self.left_tab, LeftTab::Review, "审校 · 差异");
            ui.selectable_value(&mut self.left_tab, LeftTab::Library, "小说取材");
            if let Some(session) = self.session.as_ref()
                && session.is_read_only()
            {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.colored_label(theme::DANGER, "只读");
                });
            }
        });
        ui.separator();
        match self.left_tab {
            LeftTab::Editor => self.central_panel(ui),
            LeftTab::Properties => self.property_panel(ui),
            LeftTab::Review => self.review_panel(ui),
            LeftTab::Library => self.source_library_panel(ui),
        }
    }

    pub(super) fn status_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if let Some(session) = self.session.as_ref() {
                if session.is_read_only() {
                    ui.colored_label(theme::DANGER, "只读");
                } else if self.dirty {
                    ui.colored_label(theme::ACCENT, "未保存");
                } else {
                    ui.colored_label(C::from_rgb(120, 190, 140), "已保存");
                }
                if let Some(path) = session.path() {
                    ui.separator();
                    let name = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    ui.add(e::Label::new(name).truncate())
                        .on_hover_text(path.display().to_string());
                }
                let document = session.document();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(format!(
                        "阶段：{}",
                        document.header().workflow_stage.label()
                    ));
                    ui.separator();
                    ui.label(format!("字数 {}", document.word_count()));
                    if !self.status.is_empty() {
                        ui.separator();
                        ui.add(e::Label::new(&self.status).truncate())
                            .on_hover_text(&self.status);
                    }
                });
            } else {
                ui.weak("未打开剧本");
            }
        });
    }

    fn central_panel(&mut self, ui: &mut Ui) {
        if self.session.is_none() {
            self.welcome(ui);
            return;
        }
        let selection = self.selection.clone();
        let scene_before = match (&selection, self.session.as_ref()) {
            (Selection::Scene(id), Some(session)) => session
                .document()
                .scene(id)
                .map(|scene| (id.clone(), scene.plan.clone(), scene.draft.clone())),
            _ => None,
        };
        let mut edited = false;
        let mut next_selection = None;
        let mut notice = None;
        if let Some(session) = self.session.as_mut() {
            let editable = !session.is_read_only();
            let doc = session.document_mut();
            central_header(ui, doc, editable, &mut edited);
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| match &selection {
                    Selection::Input => input_view(ui, doc, editable, &mut edited, &mut notice),
                    Selection::Story => story_view(ui, doc, editable, &mut edited),
                    Selection::World => world_view(ui, doc, editable, &mut edited, &mut notice),
                    Selection::Character(id) => character_view(
                        ui,
                        doc,
                        id,
                        editable,
                        &mut edited,
                        &mut next_selection,
                        &mut notice,
                    ),
                    Selection::Relation(id) => relation_view(
                        ui,
                        doc,
                        id,
                        editable,
                        &mut edited,
                        &mut next_selection,
                        &mut notice,
                    ),
                    Selection::Source(id) => source_view(ui, doc, id),
                    Selection::Episode(id) => episode_view(
                        ui,
                        doc,
                        id,
                        editable,
                        &mut edited,
                        &mut next_selection,
                        &mut notice,
                    ),
                    Selection::Scene(id) => scene_view(
                        ui,
                        doc,
                        id,
                        editable,
                        &mut edited,
                        &mut next_selection,
                        &mut notice,
                    ),
                });
        }
        if edited {
            let mut plan_changed = false;
            let mut draft_changed = false;
            if let Some((id, old_plan, old_draft)) = &scene_before
                && let Some(session) = self.session.as_mut()
                && let Some(scene) = session.document_mut().scene_mut(id)
            {
                plan_changed = scene.plan != *old_plan;
                if plan_changed {
                    scene.plan.revision = scene.plan.revision.saturating_add(1);
                }
                draft_changed = scene.draft != *old_draft;
                if draft_changed && let Some(draft) = &mut scene.draft {
                    draft.revision = draft.revision.saturating_add(1);
                }
            }
            self.mark_edited();
            self.workflow_after_edit(
                ui.ctx(),
                scene_before.as_ref().map(|(id, _, _)| id.clone()),
                draft_changed,
                plan_changed,
            );
        }
        if let Some(selection) = next_selection {
            self.selection = selection;
        }
        if let Some(notice) = notice {
            self.status = notice;
        }
    }

    fn welcome(&mut self, ui: &mut Ui) {
        ui.add_space(18.);
        ui.label(R::new("AnimationAgent 剧本工作台").strong().size(22.));
        ui.add_space(4.);
        ui.label("独立设计故事纲、人物、分集、场次、对白和连续性。");
        ui.label("不需要动画工程，也不会写入 .aaproj。");
        ui.add_space(12.);
        ui.horizontal(|ui| {
            if ui
                .add(e::Button::new("新建剧本").min_size(vec2(112., 30.)))
                .clicked()
            {
                self.new_dialog = Some(NewScript::default());
            }
            if ui
                .add(e::Button::new("打开剧本…").min_size(vec2(112., 30.)))
                .clicked()
            {
                self.pick_open();
            }
        });
        if let Some(error) = &self.startup_error {
            ui.add_space(10.);
            ui.colored_label(theme::DANGER, format!("无法打开脚本：{error}"));
        }
        ui.add_space(12.);
        ui.separator();
        ui.label(
            R::new("离线编辑可用；右侧 Agent 可问答和提供文本建议，不会自动改稿。导入动画工程请使用 工具 → 发送到动画编辑器…；由动画编辑器完成映射和确认。")
                .size(12.)
                .color(theme::MUTED),
        );
        if let Some(project) = &self.project_hint {
            ui.add_space(4.);
            ui.add(e::Label::new(format!("目标工程提示：{}", project.display())).truncate())
                .on_hover_text(project.display().to_string());
        }
    }
}

fn menu_item(ui: &mut Ui, label: &str, shortcut: Option<&str>, enabled: bool) -> bool {
    let mut button = e::Button::new(label);
    if let Some(shortcut) = shortcut {
        button = button.shortcut_text(shortcut);
    }
    let clicked = ui.add_enabled(enabled, button).clicked();
    if clicked {
        ui.close();
    }
    clicked
}
