use super::*;

impl ScreenplayApp {
    pub(super) fn show_dialogs(&mut self, ctx: &e::Context) {
        self.show_new_dialog(ctx);
        self.show_confirm_dialog(ctx);
        self.show_workflow_confirm_dialog(ctx);
        self.show_material_consent(ctx);
        self.show_error_dialog(ctx);
        self.show_about_dialog(ctx);
        self.show_shortcuts_dialog(ctx);
        self.show_handoff_dialog(ctx);
    }

    fn show_new_dialog(&mut self, ctx: &e::Context) {
        let Some(mut form) = self.new_dialog.take() else {
            return;
        };
        let mut window_open = true;
        let mut keep_form = true;
        let mut create = false;
        e::Window::new("新建剧本")
            .anchor(Align2::CENTER_CENTER, e::Vec2::ZERO)
            .collapsible(false)
            .resizable(false)
            .default_width(560.)
            .open(&mut window_open)
            .show(ctx, |ui| {
                ui.set_width(560.);
                ui.label("剧本文档独立保存为 .aascript，不要求先创建动画工程。");
                ui.add_space(6.);
                ui.label(R::new("剧本标题").size(12.).color(theme::MUTED));
                text_edit(ui, &mut form.title, false, true, None);
                ui.add_space(4.);
                ui.label(R::new("输入类型").size(12.).color(theme::MUTED));
                for kind in [InputKind::Idea, InputKind::Description, InputKind::Novel] {
                    ui.radio_value(&mut form.kind, kind, kind.label());
                }
                ui.label(R::new(form.kind.contract()).size(11.).color(theme::MUTED));
                ui.add_space(4.);
                if form.kind == InputKind::Novel {
                    ui.label(R::new("小说来源文件").size(12.).color(theme::MUTED));
                    ui.horizontal(|ui| {
                        if ui.button("选择来源文件…").clicked() {
                            if let Some(path) = rfd::FileDialog::new().pick_file() {
                                match fingerprint_file(&path) {
                                    Ok(fingerprint) => {
                                        form.source_path = Some(path);
                                        form.source_fingerprint = Some(fingerprint);
                                        form.error = None;
                                    }
                                    Err(error) => {
                                        form.error = Some(format!("无法读取来源文件：{error:#}"));
                                    }
                                }
                            }
                        }
                        if let Some(path) = &form.source_path {
                            ui.add(
                                e::Label::new(
                                    path.file_name()
                                        .map(|name| name.to_string_lossy().into_owned())
                                        .unwrap_or_default(),
                                )
                                .truncate(),
                            )
                            .on_hover_text(path.display().to_string());
                        }
                    });
                    if let Some(path) = &form.source_path {
                        if let Some(fingerprint) = &form.source_fingerprint {
                            ui.add(
                                e::Label::new(
                                    R::new(format!(
                                        "{} 字节 · SHA-256 {}",
                                        fingerprint.size, fingerprint.sha256
                                    ))
                                    .size(11.),
                                )
                                .truncate(),
                            );
                        }
                        ui.add(
                            e::Label::new(R::new(path.display().to_string()).size(11.)).truncate(),
                        );
                        ui.weak("默认只保存路径与指纹，不把整本小说嵌入文档。");
                    }
                    ui.add_space(4.);
                    ui.label(R::new("改编备注（可选）").size(12.).color(theme::MUTED));
                    text_edit(ui, &mut form.brief, true, true, Some(2));
                } else {
                    ui.label(
                        R::new(if form.kind == InputKind::Idea {
                            "原始创意"
                        } else {
                            "故事描述"
                        })
                        .size(12.)
                        .color(theme::MUTED),
                    );
                    text_edit(ui, &mut form.brief, true, true, Some(4));
                }
                ui.add_space(6.);
                ui.label(R::new("目标设置").size(12.).color(theme::MUTED));
                ui.horizontal(|ui| {
                    ui.label("目标集数");
                    ui.add(e::DragValue::new(&mut form.target_episodes).range(0..=9999));
                    ui.label("目标场数");
                    ui.add(e::DragValue::new(&mut form.target_scenes).range(0..=9999));
                    ui.weak("0 表示未设置");
                });
                ui.horizontal(|ui| {
                    ui.label("目标受众");
                    text_edit(ui, &mut form.audience, false, true, None);
                });
                ui.add_space(4.);
                ui.label(R::new("创作约束（每行一条）").size(12.).color(theme::MUTED));
                text_edit(ui, &mut form.constraints, true, true, Some(3));
                ui.add_space(4.);
                ui.label(R::new("风格要求（每行一条）").size(12.).color(theme::MUTED));
                text_edit(ui, &mut form.style, true, true, Some(3));
                if let Some(error) = &form.error {
                    ui.add_space(4.);
                    ui.colored_label(theme::DANGER, error);
                }
                ui.add_space(10.);
                ui.horizontal(|ui| {
                    if ui
                        .add(e::Button::new("创建剧本").min_size(vec2(110., 30.)))
                        .clicked()
                    {
                        create = true;
                    }
                    if ui.button("取消").clicked() {
                        keep_form = false;
                    }
                });
            });
        if create {
            match self.create_from_form(&form) {
                Ok(()) => {
                    if form.kind == InputKind::Novel && form.source_path.is_some() {
                        self.request_local_index(ctx);
                    }
                }
                Err(error) => {
                    form.error = Some(format!("{error:#}"));
                    self.new_dialog = Some(form);
                }
            }
        } else if keep_form && window_open {
            self.new_dialog = Some(form);
        }
    }

    fn show_confirm_dialog(&mut self, ctx: &e::Context) {
        let Some(confirm) = self.confirm.take() else {
            return;
        };
        let action_label = match &confirm.action {
            PendingAction::Close => "关闭窗口",
            PendingAction::New => "新建剧本",
            PendingAction::Open(_) => "打开另一个剧本",
        };
        let closing = matches!(confirm.action, PendingAction::Close);
        let mut choice = 0u8;
        e::Window::new("未保存的更改")
            .anchor(Align2::CENTER_CENTER, e::Vec2::ZERO)
            .collapsible(false)
            .resizable(false)
            .default_width(430.)
            .show(ctx, |ui| {
                ui.label(format!(
                    "当前剧本有未保存的更改。要在{}前保存吗？",
                    action_label
                ));
                ui.add_space(10.);
                ui.horizontal(|ui| {
                    if ui.button("保存").clicked() {
                        choice = 1;
                    }
                    if ui.button("不保存").clicked() {
                        choice = 2;
                    }
                    if ui.button("取消").clicked() {
                        choice = 3;
                    }
                });
            });
        match choice {
            1 => match self.save_current() {
                Ok(true) => {
                    self.after_unsaved(confirm.action);
                    if closing {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                }
                Ok(false) => {
                    self.confirm = Some(confirm);
                }
                Err(error) => {
                    self.error = Some(format!("保存失败：{error:#}"));
                    self.confirm = Some(confirm);
                }
            },
            2 => {
                self.after_unsaved(confirm.action);
                if closing {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
            _ => {
                self.confirm = Some(confirm);
            }
        }
    }

    fn show_error_dialog(&mut self, ctx: &e::Context) {
        let Some(message) = self.error.clone() else {
            return;
        };
        let mut close = false;
        e::Window::new("无法完成操作")
            .anchor(Align2::CENTER_CENTER, e::Vec2::ZERO)
            .collapsible(false)
            .resizable(false)
            .default_width(460.)
            .show(ctx, |ui| {
                ui.label(R::new(message).color(theme::DANGER));
                ui.add_space(8.);
                if ui.button("确定").clicked() {
                    close = true;
                }
            });
        if close {
            self.error = None;
        }
    }

    fn show_about_dialog(&mut self, ctx: &e::Context) {
        if !self.about_open {
            return;
        }
        let response = e::Modal::new(e::Id::unique("screenplay-about"))
            .frame(e::Frame::window(&ctx.global_style()))
            .show(ctx, |ui| {
                ui.set_width(654.);
                ui.horizontal(|ui| {
                    ui.strong("关于剧本工作台");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("关闭").clicked() { ui.close(); }
                    });
                });
                ui.separator();
                ui.add_space(10.);
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(238.);
                        let key = e::Id::unique("screenplay-about-logo");
                        let logo = ctx.data(|d| d.get_temp::<e::TextureHandle>(key)).or_else(|| {
                            let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../assets/logo.png")).ok()?;
                            let image = e::ColorImage::from_rgba_unmultiplied([icon.width as usize,icon.height as usize], &icon.rgba);
                            let texture = ctx.load_texture("screenplay-logo", image, e::TextureOptions::LINEAR);
                            ctx.data_mut(|d|d.insert_temp(key,texture.clone()));
                            Some(texture)
                        });
                        if let Some(logo)=logo {ui.image((logo.id(),e::Vec2::splat(64.)));}
                        ui.add_space(8.);
                        ui.heading(R::new("AnimationAgent").size(24.));
                        ui.label(R::new("剧本工作台").size(18.));
                        ui.colored_label(C::from_rgb(132,194,255),concat!("版本 ",env!("CARGO_PKG_VERSION")));
                        ui.add_space(22.);
                        ui.weak(concat!("许可证：",env!("CARGO_PKG_LICENSE")));
                        ui.hyperlink_to("项目主页", "https://github.com/IAFEnvoy/AnimationAgent");
                    });
                    ui.allocate_ui(e::vec2(16.,275.),|ui|{ui.add(e::Separator::default().vertical());});
                    ui.vertical(|ui| {
                        ui.set_width(370.);
                        for (title,detail) in [
                            ("剧本创作", "从灵感、故事描述或小说章节开始，整理人物关系、分集和场次。剧本可离线编辑，独立保存为 .aascript 文件。"),
                            ("剧本 Agent", "生成提纲与分场草稿，审校剧情连续性。对比修订前后的内容，再决定是否采纳。"),
                            ("与动画编辑器协作", "将已保存的剧本发送到动画编辑器，在导入前确认人物和场景的对应关系。")
                        ] {ui.strong(title);ui.weak(detail);ui.add_space(8.);}
                        ui.separator();ui.strong("主要开源依赖");
                        for (name,license,repo) in [("egui / eframe","MIT 或 Apache-2.0","emilk/egui"),("egui_commonmark","MIT 或 Apache-2.0","lampsitter/egui_commonmark"),("egui-elegance","MIT 或 Apache-2.0","matrix-research-inc/egui-elegance"),("rusqlite","MIT","rusqlite/rusqlite")] {
                            ui.horizontal(|ui| {ui.hyperlink_to(name,format!("https://github.com/{repo}"));ui.with_layout(Layout::right_to_left(Align::Center),|ui|{ui.weak(license);});});
                        }
                    });
                });
                ui.add_space(6.);
            });
        self.about_open = !response.should_close();
    }

    fn show_shortcuts_dialog(&mut self, ctx: &e::Context) {
        let mut open = self.shortcuts_open;
        if !open {
            return;
        }
        e::Window::new("键盘快捷键")
            .open(&mut open)
            .anchor(Align2::CENTER_CENTER, e::Vec2::ZERO)
            .collapsible(false)
            .resizable(false)
            .default_width(330.)
            .show(ctx, |ui| {
                for (key, action) in [
                    ("Ctrl+N", "新建剧本"),
                    ("Ctrl+O", "打开剧本"),
                    ("Ctrl+S", "保存"),
                    ("Ctrl+Shift+S", "另存为"),
                ] {
                    ui.horizontal(|ui| {
                        ui.add_sized([100., 20.], e::Label::new(R::new(key).monospace()));
                        ui.label(action);
                    });
                }
                ui.add_space(4.);
                ui.weak("文本框获得焦点时，全局快捷键不会抢占输入。");
            });
        self.shortcuts_open = open;
    }
}

pub(super) fn document_format() -> &'static str {
    screenplay_core::FORMAT
}

pub(super) fn document_version() -> u32 {
    screenplay_core::VERSION
}
