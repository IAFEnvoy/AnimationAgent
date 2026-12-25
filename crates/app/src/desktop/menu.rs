#[path = "final_cut.rs"]
mod final_cut;
#[path = "postflight.rs"]
mod postflight;
use super::{commands::Command, tool_icons::ToolIcon as I, *};

// Project name, license at the referenced revision, GitHub owner/repository.
type Credit = (&'static str, &'static str, &'static str);
const CREDITS: &[(&str, &[Credit])] = &[
    (
        "上游项目 · 直接引用与改编",
        &[
            (
                "Funny Animation Assistant",
                "Apache-2.0",
                "wormsun/FunnyAnimationAssitant",
            ),
            ("AniCraft", "MIT 或 Apache-2.0", "storytold/anicraft"),
            ("langchain_rs", "MIT", "gyroflaw/langchain_rs"),
        ],
    ),
    (
        "主要依赖",
        &[
            ("egui / eframe", "MIT 或 Apache-2.0", "emilk/egui"),
            (
                "egui_commonmark",
                "MIT 或 Apache-2.0",
                "lampsitter/egui_commonmark",
            ),
            (
                "egui-elegance",
                "MIT 或 Apache-2.0",
                "matrix-research-inc/egui-elegance",
            ),
            (
                "RasterLottie",
                "MIT 或 Apache-2.0",
                "neodyland/rasterlottie",
            ),
            ("egui_dock", "MIT", "anhosh/egui_dock"),
            ("wgpu", "MIT 或 Apache-2.0", "gfx-rs/wgpu"),
            ("tiny-skia", "BSD-3-Clause", "RazrFalcon/tiny-skia"),
        ],
    ),
    (
        "参考项目",
        &[
            ("Clipwright · 客户端", "MPL-2.0", "Zam233/Clipweight_Client"),
            ("Clipwright · 引擎", "MPL-2.0", "Zam233/Clipwright_Enigine"),
            ("fla-viewer", "ISC", "lifeart/fla-viewer"),
            ("PixiJS Filters · 辉光与运动模糊", "MIT", "pixijs/filters"),
        ],
    ),
];

// Reserve the same leading column for commands, toggles and submenu titles.
pub(super) fn mark(checked: bool) -> e::Atom<'static> {
    e::Atom::paint(vec2(15., 15.), move |ui, args| {
        if checked {
            let c = args.rect.center();
            ui.painter().add(e::Shape::line(
                vec![c + vec2(-5., 0.), c + vec2(-1.5, 3.5), c + vec2(5., -4.)],
                Stroke::new(1.8, appearance::ACCENT),
            ));
        }
    })
}
pub(super) fn check_item(ui: &mut Ui, label: &str, checked: bool) -> bool {
    ui.add(
        e::Button::new((mark(checked), label))
            .selected(checked)
            .frame_when_inactive(false),
    )
    .clicked()
}
pub(super) fn toggle(ui: &mut Ui, label: &str, value: &mut bool) {
    if check_item(ui, label, *value) {
        *value = !*value;
    }
}

fn aligned_action(ui: &mut Ui, label: &str) -> bool {
    let clicked = ui.button((mark(false), label)).clicked();
    if clicked {
        ui.close();
    }
    clicked
}

fn action(ui: &mut Ui, enabled: bool, label: &str, shortcut: &str) -> bool {
    let mut item = e::Button::new(label);
    if !shortcut.is_empty() {
        item = item.shortcut_text(shortcut);
    }
    let clicked = ui.add_enabled(enabled, item).clicked();
    if clicked {
        ui.close();
    }
    clicked
}

fn dropdown(
    ui: &mut Ui,
    smoke: Option<&str>,
    title: &str,
    show: impl FnOnce(&mut Ui) -> Result<()>,
) -> Result<()> {
    let response = ui.menu_button(title, |ui| {
        ui.set_min_width(202.);
        ui.spacing_mut().interact_size.y = 25.;
        ui.spacing_mut().item_spacing.y = 3.;
        show(ui)
    });
    if smoke == Some(title) {
        if ui.ctx().cumulative_frame_nr() >= 3 {
            assert!(response.inner.is_some(), "菜单未打开 {title}");
        }
        e::Popup::open_id(ui.ctx(), e::Popup::default_response_id(&response.response));
    }
    response.inner.transpose()?;
    Ok(())
}

fn submenu(
    ui: &mut Ui,
    title: &str,
    enabled: bool,
    show: impl FnOnce(&mut Ui) -> Result<()>,
) -> Result<()> {
    ui.add_enabled_ui(enabled, |ui| {
        ui.menu_button(title, |ui| {
            ui.set_min_width(206.);
            show(ui)
        })
        .inner
    })
    .inner
    .transpose()?;
    Ok(())
}

impl Studio {
    pub(super) fn top(&mut self, ui: &mut Ui) -> Result<()> {
        final_cut::show(ui);
        postflight::show(ui);
        let mode = self
            .smoke
            .then(|| std::env::var("ANIMATION_AGENT_SMOKE").unwrap_or_default());
        let smoke = mode.as_deref().and_then(|s| s.strip_prefix("menu-"));
        ui.spacing_mut().interact_size.y = 28.;
        e::MenuBar::new()
            .style(|style: &mut e::Style| {
                e::menu::menu_style(style);
                style.spacing.button_padding = vec2(7., 3.);
                style.spacing.item_spacing.x = 3.;
            })
            .ui(ui, |ui| -> Result<()> {
                if ui.available_width() > 810. {
                    appearance::logo(ui, 23.);
                    ui.add_space(5.);
                    ui.separator();
                }
                if self.chat.busy() {
                    // Keep layout operations available without opening editor popups.
                    for title in ["文件", "编辑", "视图", "插入", "修改", "命令", "控制"]
                    {
                        ui.add_enabled(false, e::Button::new(title).frame(false));
                    }
                    dropdown(ui, smoke, "窗口", |ui| {
                        self.window_menu(ui);
                        Ok(())
                    })?;
                    ui.add_enabled(false, e::Button::new("帮助").frame(false));
                } else {
                    self.menu_groups(ui, smoke)?;
                }
                if !self.doc.p.is_null() {
                    self.workspace_selector(ui);
                }
                Ok(())
            })
            .inner
    }
    fn file_menu(&mut self, ui: &mut Ui, opened: bool, has_scene: bool, dirty: bool) -> Result<()> {
        Command::New.menu(self, ui)?;
        Command::Open.menu(self, ui)?;
        if action(ui, opened, "工程素材管理…", "") {
            self.production = Some(production::Tool::Assets);
        }
        if action(ui, true, "版本时间线与崩溃恢复中心", "") {
            self.recovery.present();
        }
        submenu(
            ui,
            "最近打开",
            !self.recent.is_empty() && self.can_run_commands(),
            |ui| {
                for path in self.recent.clone() {
                    let label = path.file_name().unwrap_or_default().to_string_lossy();
                    if ui
                        .add_enabled(path.is_file(), e::Button::new(label.as_ref()).truncate())
                        .on_hover_text(path.display().to_string())
                        .clicked()
                    {
                        ui.close();
                        self.open(&path, false)?;
                        break;
                    }
                }
                ui.separator();
                if action(ui, true, "清空记录", "") {
                    self.recent.clear();
                    self.save_recent();
                }
                Ok(())
            },
        )?;
        if action(ui, opened, "工程统计与素材检查…", "") {
            self.tools.scan(&self.doc);
        }
        if action(ui, self.can_run_commands(), "打开示例工程", "") {
            self.open_example()?;
        }
        ui.separator();
        let workbench = Self::workbench_available();
        if action(ui, self.can_run_commands() && workbench, "新建剧本设计", "")
            && let Err(error) = self.start_workbench(None)
        {
            self.status = format!("{error:#}");
        }
        if action(
            ui,
            self.can_run_commands() && workbench,
            "打开剧本设计…",
            "",
        ) && let Some(path) = rfd::FileDialog::new()
            .add_filter("剧本设计", &["aascript"])
            .pick_file()
            && let Err(error) = self.start_workbench(Some(path))
        {
            self.status = format!("{error:#}");
        }
        if action(
            ui,
            self.can_run_commands() && !self.doc.p.is_null(),
            "从剧本设计导入…",
            "",
        ) && let Err(error) = self.pick_screenplay_import()
        {
            self.status = format!("{error:#}");
        }
        if !workbench && self.can_run_commands() {
            ui.weak("未找到 screenplay.exe；剧本设计导入仍可使用");
        }
        ui.separator();
        if action(
            ui,
            self.can_run_commands(),
            "编辑 FLA / XFL / AniCraft…",
            "",
        ) {
            self.pick_source(false)?;
        }
        if action(ui, self.can_run_commands(), "编辑 XFL 文件夹…", "") {
            self.pick_source(true)?;
        }
        ui.separator();
        Command::Save.menu(self, ui)?;
        if action(ui, opened, "另存为副本…", "")
            && let Some(path) = save_dialog()
                .set_directory(self.doc.path.parent().unwrap())
                .set_file_name("副本.aaproj")
                .save_file()
        {
            self.doc.save_copy(&path)?;
            self.remember_project(&path);
            self.status = "已切换到副本".into();
        }
        ui.separator();
        if action(ui, opened && !dirty, "从磁盘重新加载", "") {
            self.stop();
            self.doc.reload()?;
            if let Some(view) = &mut self.view {
                view.stage.clear();
            }
        }
        ui.separator();
        submenu(ui, "导入", has_scene, |ui| self.import_controls(ui, true))?;
        submenu(ui, "导出", has_scene, |ui| {
            Command::Export.menu(self, ui)?;
            if action(ui, true, "检测已导出视频…", "") {
                postflight::open(ui)?;
            }
            if action(ui, has_scene, "成片检查（当前场景）…", "") {
                final_cut::open(ui, self)?;
            }
            if action(ui, has_scene, "视频叠加层…", "") {
                self.video_overlay_draft = Some(self.doc.p["meta"]["aaVideo"].clone());
            }
            if action(ui, has_scene, "保存当前帧 (.png)…", "") {
                self.save_frame()?;
            }
            Ok(())
        })?;
        submenu(ui, "打包与分享", opened, |ui| {
            for (label, delta) in [
                ("完整打包 .aapack", false),
                ("差量打包 · 选择双方共同基准", true),
            ] {
                if ui.button(label).clicked() {
                    ui.close();
                    self.share(delta)?;
                }
            }
            ui.separator();
            if ui.button("合并差量包到当前工程…").clicked() {
                ui.close();
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("差量包", &["aapack"])
                    .pick_file()
                {
                    self.merge_pack(&path)?;
                }
            }
            if ui.button("核对并更新素材指纹").clicked() {
                ui.close();
                self.verify_assets()?;
            }
            Ok(())
        })?;
        ui.separator();
        Command::Settings.menu(self, ui)?;
        ui.separator();
        if action(
            ui,
            opened && self.can_run_commands(),
            "关闭工程并返回欢迎页",
            "",
        ) {
            self.closing.request = Some(closing::Target::Project);
        }
        if action(ui, self.can_run_commands(), "退出", "") {
            self.closing.request = Some(closing::Target::Exit);
        }
        Ok(())
    }
    fn items(&mut self, ui: &mut Ui, items: &[Command]) -> Result<()> {
        for &cmd in items {
            cmd.menu(self, ui)?;
        }
        Ok(())
    }
    fn menu_groups(&mut self, ui: &mut Ui, smoke: Option<&str>) -> Result<()> {
        use Command::*;
        let opened = !self.doc.p.is_null();
        let has_scene = opened && !self.doc.scene().is_null();
        let dirty = opened && self.doc.dirty();
        dropdown(ui, smoke, "文件", |ui| {
            self.file_menu(ui, opened, has_scene, dirty)
        })?;
        dropdown(ui, smoke, "编辑", |ui| {
            Command::Undo.menu(self, ui)?;
            Command::Redo.menu(self, ui)?;
            ui.separator();
            self.items(ui, &[Cut, Copy, Paste, PasteHere, Duplicate, Remove])?;
            ui.separator();
            submenu(ui, "勾选对象", has_scene, |ui| {
                self.items(ui, &[All, NoneSelected, Invert])
            })?;
            Ok(())
        })?;
        dropdown(ui, smoke, "视图", |ui| {
            if !has_scene {
                ui.disable();
            }
            self.tool_items(ui, &[I::ZoomIn, I::ZoomOut])?;
            Command::Fit.menu(self, ui)?;
            ui.menu_button((mark(false), "缩放比例"), |ui| {
                for pct in [25, 50, 75, 100, 150, 200, 400, 600] {
                    let zoom = pct as f32 / 100.;
                    if check_item(ui, &format!("{pct}%"), (self.zoom - zoom).abs() < 0.001) {
                        self.zoom = zoom;
                        self.pan = e::Vec2::ZERO;
                        ui.close();
                    }
                }
            });
            if ui.button((mark(false), "画布居中")).clicked() {
                self.pan = e::Vec2::ZERO;
                ui.close();
            }
            ui.separator();
            for (label, setup) in [("布景模式", true), ("演出预览", false)] {
                if check_item(ui, label, self.setup == setup) {
                    self.stop();
                    self.setup = setup;
                    ui.close();
                }
            }
            toggle(ui, "手形平移工具", &mut self.workspace.hand);
            ui.separator();
            toggle(ui, "舞台独占视图", &mut self.edit.focus);
            toggle(ui, "构图网格", &mut self.workspace.grid);
            self.safe_area_menu(ui);
            let full = ui.input(|i| i.viewport().fullscreen.unwrap_or(false));
            if check_item(ui, "全屏", full) {
                ui.ctx()
                    .send_viewport_cmd(e::ViewportCommand::Fullscreen(!full));
                ui.close();
            }
            Ok(())
        })?;
        dropdown(ui, smoke, "插入", |ui| {
            self.items(ui, &[NewEpisode, NewScene, CloneScene])?;
            ui.separator();
            submenu(ui, "灯光预设", has_scene, |ui| {
                for label in inspector::action_controls::LIGHT_NAMES {
                    if ui.button(label).clicked() {
                        let mut o = self.doc.make("light", label);
                        inspector::action_controls::apply_preset(&mut o, label);
                        self.stop();
                        self.doc.insert(o);
                        self.setup = true;
                        self.workspace.request(PanelId::Properties);
                        ui.close();
                    }
                }
                Ok(())
            })?;
            self.tool_items(ui, &[I::Text, I::Rectangle, I::Ellipse, I::Mask])
        })?;
        dropdown(ui, smoke, "修改", |ui| {
            let selected = self.doc.selected().is_some();
            submenu(ui, "选择与穿透", has_scene, |ui| {
                self.selection_menu(ui)
            })?;
            submenu(ui, "变换", selected, |ui| {
                self.items(
                    ui,
                    &[
                        Clockwise,
                        CounterClockwise,
                        HalfTurn,
                        FlipH,
                        FlipV,
                        ResetTransform,
                    ],
                )
            })?;
            submenu(ui, "排列", selected, |ui| {
                self.items(ui, &[Front, Forward, Backward, Back])
            })?;
            submenu(ui, "对齐与分布", has_scene, |ui| {
                ui.weak("在对象栏勾选多个对象");
                for (axis, labels) in [
                    ["左对齐", "水平居中", "右对齐", "水平分布"],
                    ["顶对齐", "垂直居中", "底对齐", "垂直分布"],
                ]
                .into_iter()
                .enumerate()
                {
                    ui.separator();
                    for (mode, label) in labels.into_iter().enumerate() {
                        if action(
                            ui,
                            self.group.len() >= if mode == 3 { 3 } else { 2 },
                            label,
                            "",
                        ) {
                            self.stop();
                            crate::workbench::arrange(&mut self.doc, &self.group, axis, mode)?;
                            self.setup = true;
                        }
                    }
                }
                Ok(())
            })?;
            ui.separator();
            self.tool_items(ui, &[I::Group, I::Ungroup])?;
            self.items(ui, &[Detach, Visibility, ShowAll])?;
            ui.separator();
            if action(ui, has_scene, "镜头与场景设置", "") {
                self.run_tool(I::Camera)?;
            }
            Ok(())
        })?;
        dropdown(ui, smoke, "命令", |ui| {
            self.palette_button(ui, false);
            ui.separator();
            Command::Agent.menu(self, ui)?;
            submenu(ui, "制作工具", opened, |ui| {
                for tool in [
                    production::Tool::Record,
                    production::Tool::Beats,
                    production::Tool::Camera,
                    production::Tool::Frames,
                ] {
                    if action(ui, !self.doc.scene().is_null(), tool.title(), "") {
                        self.production = Some(tool);
                    }
                }
                ui.separator();
                for (label, p) in [
                    ("编辑剧本", PanelId::Script),
                    ("设定人物模型", PanelId::Actors),
                    ("配音", PanelId::Voice),
                    ("编辑运动", PanelId::Motion),
                    ("特效", PanelId::Effects),
                    ("素材库", PanelId::Library),
                ] {
                    if action(ui, true, label, "") {
                        self.workspace.request(p);
                    }
                }
                Ok(())
            })?;
            submenu(ui, "特效插件", !self.safeguards.safe, |ui| {
                self.plugin_menu(ui)
            })
        })?;
        dropdown(ui, smoke, "控制", |ui| self.control_menu(ui))?;
        dropdown(ui, smoke, "窗口", |ui| {
            self.window_menu(ui);
            Ok(())
        })?;
        dropdown(ui, smoke, "帮助", |ui| {
            Command::Help.menu(self, ui)?;
            self.palette_button(ui, true);
            ui.separator();
            if aligned_action(ui, "性能诊断与视频代理缓存…") {
                self.performance.open();
            }
            if aligned_action(ui, "打开 Markdown 文档…")
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Markdown", &["md", "markdown"])
                    .pick_file()
            {
                self.markdown = Some(
                    aa_markdown_ui::Reader::open(&path)
                        .context("无法打开 Markdown 文档，请使用 UTF-8 文本")?,
                );
            }
            if aligned_action(ui, "复制系统诊断信息") {
                ui.ctx().copy_text(self.tools.diagnostics.clone());
                self.status = "已复制系统诊断信息（不含工程路径和凭据）".into();
            }
            ui.separator();
            if aligned_action(ui, "关于 AnimationAgent…") {
                self.about_open = true;
            }
            Ok(())
        })?;
        Ok(())
    }
    pub(super) fn markdown_dialog(&mut self, ui: &Ui) -> bool {
        if let Some(help) = &mut self.help {
            if help.dialog(ui.ctx()) {
                self.help = None;
            }
            return true;
        }
        let Some(reader) = &mut self.markdown else {
            return false;
        };
        if reader.dialog(ui.ctx()) {
            self.markdown = None;
        }
        true
    }
    pub(super) fn about_dialog(&mut self, ui: &Ui) -> bool {
        if !self.about_open {
            return false;
        }
        let response = e::Modal::new(e::Id::unique("about-animation-agent"))
            .frame(egui::Frame::window(&ui.ctx().global_style()))
            .show(ui.ctx(), |ui| {
                let height = (ui.ctx().content_rect().height() - 130.).clamp(220., 440.);
                ui.set_width(702.);
                ui.add_space(8.);
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        vec2(250., height),
                        e::Layout::top_down(e::Align::Min),
                        |ui| {
                            ui.add_space(12.);
                            appearance::logo(ui, 58.);
                            ui.add_space(10.);
                            ui.heading(R::new("AnimationAgent").size(24.));
                            ui.colored_label(
                                appearance::ACCENT,
                                concat!("版本 ", env!("CARGO_PKG_VERSION")),
                            );
                            ui.add_space(14.);
                            ui.label("动画创作与剪辑工作台");
                            ui.weak("剧本编排、角色动画、配音与视频导出");
                            ui.add_space(18.);
                            ui.label(concat!("许可证：", env!("CARGO_PKG_LICENSE")));
                            ui.hyperlink_to(
                                "项目主页",
                                "https://github.com/IAFEnvoy/AnimationAgent",
                            );
                        },
                    );
                    ui.allocate_ui(vec2(16., height), |ui| {
                        ui.add(e::Separator::default().vertical());
                    });
                    let credits_width = ui.available_width();
                    ui.vertical(|ui| {
                        ui.set_width(credits_width);
                        let scroll = &mut ui.spacing_mut().scroll;
                        scroll.floating = false;
                        scroll.bar_width = 7.;
                        scroll.bar_inner_margin = 12.;
                        scroll.bar_outer_margin = 0.;
                        e::ScrollArea::vertical()
                            .max_height(height)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 2.;
                                for &(title, projects) in CREDITS {
                                    ui.add_space(4.);
                                    ui.strong(title);
                                    ui.separator();
                                    for &(name, license, repo) in projects {
                                        ui.horizontal(|ui| {
                                            ui.hyperlink_to(
                                                name,
                                                format!("https://github.com/{repo}"),
                                            );
                                            ui.with_layout(
                                                e::Layout::right_to_left(e::Align::Center),
                                                |ui| {
                                                    ui.weak(license);
                                                },
                                            );
                                        });
                                    }
                                }
                            });
                    });
                });
                ui.separator();
                ui.horizontal(|ui| {
                    ui.weak("点击项目名称可打开对应的 GitHub 仓库。");
                    ui.with_layout(e::Layout::right_to_left(e::Align::Center), |ui| {
                        if ui.button("关闭").clicked() {
                            ui.close();
                        }
                    });
                });
            });
        self.about_open = !response.should_close();
        true
    }
    fn tool_items(&mut self, ui: &mut Ui, icons: &[I]) -> Result<()> {
        for &icon in icons {
            let button = if matches!(icon, I::ZoomIn | I::ZoomOut) {
                e::Button::new((mark(false), icon.label()))
            } else {
                e::Button::new(icon.label())
            };
            if ui.add_enabled(self.tool_enabled(icon), button).clicked() {
                ui.close();
                self.run_tool(icon)?;
            }
        }
        Ok(())
    }
    pub(super) fn save_frame(&mut self) -> Result<()> {
        if let Some(dest) = rfd::FileDialog::new()
            .add_filter("PNG", &["png"])
            .set_file_name("画帧.png")
            .save_file()
        {
            ensure!(!dest.exists(), "文件已存在");
            let res = &self.doc.p["meta"]["resolution"];
            let w = n(res, "w", 1920.).clamp(2., 7680.) as u32;
            let h = n(res, "h", 1080.).clamp(2., 4320.) as u32;

            let mut gpu = Renderer::headless(w, h)?;
            gpu.sequential_export();
            gpu.draw_scene(
                self.doc.root(),
                &self.doc.p,
                self.doc.scene(),
                self.time,
                self.setup,
            );
            ensure!(gpu.warning.is_empty(), "{}", gpu.warning);
            let mut file = std::io::BufWriter::new(std::fs::File::create_new(dest)?);
            use image::ImageEncoder;
            image::codecs::png::PngEncoder::new(&mut file).write_image(
                &gpu.pixels()?,
                w,
                h,
                image::ExtendedColorType::Rgba8,
            )?;
            std::io::Write::flush(&mut file)?;
            self.status = "已保存 PNG".into();
        }

        Ok(())
    }
    pub(super) fn pick_layered_import(&mut self) {
        if let Some(paths) = rfd::FileDialog::new()
            .add_filter(
                "素材包与动画",
                &[
                    "zip", "fla", "xfl", "xml", "swf", "psd", "png", "apng", "gif", "webp", "jpg",
                    "jpeg", "svg", "json", "lottie", "mp4", "mov", "webm", "mkv", "m4v",
                ],
            )
            .pick_files()
        {
            self.begin_import(paths, false);
        }
    }
    pub(super) fn import_controls(&mut self, ui: &mut Ui, menu: bool) -> Result<()> {
        let pick = |ui: &mut Ui, label: &str| {
            if menu {
                action(ui, true, &format!("{label}…"), "")
            } else if label.contains('/') {
                button(ui, label)
            } else {
                ui.button(label).clicked()
            }
        };
        if menu {
            Command::Import.menu(self, ui)?;
        } else if pick(ui, "导入动画 / 视频 / 分层素材") {
            Command::Import.run(self)?;
        }
        if pick(ui, "FLA 元件库 / 帧选择器（含 ZIP）")
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("动画或图片包", &["fla", "zip"])
                .pick_file()
        {
            self.pick_media(path);
        }
        if pick(ui, "导入 PNG 序列")
            && let Some(paths) = rfd::FileDialog::new()
                .add_filter("PNG 多选", &["png"])
                .pick_files()
        {
            self.begin_import(paths, true);
        }
        if pick(ui, "导入 XFL 目录")
            && let Some(path) = rfd::FileDialog::new().pick_folder()
        {
            self.begin_import(vec![path], false);
        }
        if pick(ui, "导入图片 / 音频")
            && let Some(paths) = rfd::FileDialog::new()
                .add_filter(
                    "媒体",
                    &[
                        "png", "jpg", "jpeg", "webp", "gif", "apng", "mp3", "wav", "flac", "ogg",
                        "m4a",
                    ],
                )
                .pick_files()
        {
            let mut imports = vec![];
            for path in paths {
                if import::advanced(&path) {
                    imports.push(path);
                    continue;
                }
                self.doc
                    .import(&path, ["prop", "background", "expression"][self.source])?;
            }
            if !imports.is_empty() {
                self.begin_import(imports, false);
            }
            self.setup = true;
            self.workspace.request(PanelId::Properties);
        }

        Ok(())
    }
}
