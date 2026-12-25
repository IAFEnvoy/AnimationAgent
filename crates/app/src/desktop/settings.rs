mod interface;
#[cfg(test)]
use super::commands::Command;
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    General,
    Appearance,
    Storage,
    Backup,
    Agent,
    Models,
    Runtime,
    Api,
    Keys,
}
#[derive(Default)]
pub(super) struct Preferences {
    page: Option<Page>,
    query: String,
    filter: String,
    collapsed: [bool; 3],
    options: Option<interface::Options>,
    warning: String,
    backup_draft: Option<recovery::Policy>,
    backup_status: String,
}
impl Preferences {
    pub(super) fn open(&mut self, page: Page) {
        self.page = Some(page);
        self.query.clear();
        self.filter.clear();
        self.collapsed = [false; 3];
    }
}
impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::General => "常规",
            Self::Appearance => "外观",
            Self::Storage => "性能与存储",
            Self::Backup => "备份与恢复",
            Self::Agent => "AI 助手",
            Self::Keys => "键盘快捷键",
            Self::Models => "本地模型",
            Self::Runtime => "推理运行时",
            Self::Api => "API 服务",
        }
    }
    fn group(self) -> (usize, &'static str) {
        match self {
            Self::General | Self::Appearance | Self::Storage | Self::Backup => (0, "应用程序"),
            Self::Keys | Self::Agent => (1, "操作与助手"),
            _ => (2, "模型与服务"),
        }
    }
    fn matches(self, filter: &str) -> bool {
        let hints = match self {
            Self::General | Self::Appearance | Self::Storage => {
                return (0..2).any(|i| self.section(filter, i));
            }
            Self::Agent => "agent 对话 密钥",
            Self::Backup => "自动保存 待恢复 检查点 快照 空间 上限 保存前 版本 完整性 校验",
            Self::Keys => "快捷键 keymap 导入 导出 恢复默认 组合键",
            Self::Models => "下载 配音 转写 抠图",
            Self::Runtime => "runtime cpu",
            Self::Api => "云端 tts asr",
        };
        self.matches_text(filter, hints)
    }
    fn section(self, filter: &str, index: usize) -> bool {
        self.matches_text(
            filter,
            match (self, index) {
                (Self::Storage, 0) => "自动保存间隔 空闲延迟 保留数 版本 恢复中心 autosave",
                (Self::Storage, 1) => "性能诊断 视频代理缓存 内存 帧耗时",
                (Self::General, 0) => "通知记录 错误提示 报错 趣味图标",
                (Self::General, 1) => "悬停提示 显示延迟 鼠标静止",
                (Self::Appearance, 0) => "界面缩放 字体 文字 控件大小 比例 dpi",
                (Self::Appearance, 1) => "界面过渡动画 动效 快速 标准 舒缓",
                _ => unreachable!(),
            },
        )
    }
    fn matches_text(self, filter: &str, hints: &str) -> bool {
        let text = format!("{} {} {hints}", self.group().1, self.title()).to_lowercase();
        filter
            .split_whitespace()
            .all(|q| text.contains(&q.to_lowercase()))
    }
}
impl Preferences {
    fn navigation(&mut self, ui: &mut Ui, page: &mut Page, count: usize) {
        let _search = ui.add(
            e::TextEdit::singleline(&mut self.filter)
                .hint_text("搜索设置")
                .desired_width(f32::INFINITY),
        );
        #[cfg(test)]
        let mut last_row = _search.rect;
        ui.add_space(10.);
        let searching = !self.filter.trim().is_empty();
        e::ScrollArea::vertical()
            .id_salt("categories")
            .show(ui, |ui| {
                let mut group = None;
                let mut found = false;
                for item in [
                    Page::General,
                    Page::Appearance,
                    Page::Storage,
                    Page::Backup,
                    Page::Keys,
                    Page::Agent,
                    Page::Models,
                    Page::Runtime,
                    Page::Api,
                ] {
                    if !item.matches(&self.filter) {
                        continue;
                    }
                    if !found && searching && (_search.changed() || !page.matches(&self.filter)) {
                        *page = item;
                    }
                    found = true;
                    let (index, title) = item.group();
                    if group != Some(index) {
                        group = Some(index);
                        let sense = if searching {
                            e::Sense::hover()
                        } else {
                            e::Sense::click()
                        };
                        let (row, response) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 31.), sense);
                        if response.clicked() {
                            self.collapsed[index] = !self.collapsed[index];
                        }
                        let expanded = searching || !self.collapsed[index];
                        response.widget_info(|| {
                            e::WidgetInfo::labeled(e::Role::Button, !searching, title)
                        });
                        let color = if !searching && (response.hovered() || response.has_focus()) {
                            appearance::ACCENT
                        } else {
                            ui.visuals().text_color()
                        };
                        let center = row.left_center() + vec2(9., 0.);
                        let points = if expanded {
                            [vec2(-4., -2.), vec2(0., 2.), vec2(4., -2.)]
                        } else {
                            [vec2(-2., -4.), vec2(2., 0.), vec2(-2., 4.)]
                        };
                        ui.painter().add(e::Shape::line(
                            points.map(|offset| center + offset).to_vec(),
                            e::Stroke::new(1.6, color),
                        ));
                        ui.painter().text(
                            row.left_center() + vec2(19., 0.),
                            e::Align2::LEFT_CENTER,
                            title,
                            e::FontId::proportional(14.),
                            color,
                        );
                    }
                    if self.collapsed[index] && !searching {
                        continue;
                    }
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 31.), e::Sense::click());
                    #[cfg(test)]
                    {
                        assert!(
                            rect.top() >= last_row.bottom(),
                            "categories must stack vertically: {last_row:?} -> {rect:?}"
                        );
                        assert!(rect.width() > 100., "collapsed category: {rect:?}");
                        last_row = rect;
                    }
                    if response.clicked() {
                        *page = item;
                    }
                    let selected = *page == item;
                    response.widget_info(|| {
                        e::WidgetInfo::selected(e::Role::Tab, true, selected, item.title())
                    });
                    if selected || response.hovered() || response.has_focus() {
                        ui.painter().rect_filled(
                            rect,
                            4.,
                            if selected {
                                ui.visuals().selection.bg_fill
                            } else {
                                ui.visuals().widgets.hovered.bg_fill
                            },
                        );
                    }
                    let x = 32.;
                    ui.painter().text(
                        rect.left_center() + vec2(x, 0.),
                        e::Align2::LEFT_CENTER,
                        item.title(),
                        e::FontId::proportional(14.),
                        if selected {
                            appearance::ACCENT
                        } else {
                            ui.visuals().text_color()
                        },
                    );
                    if item == Page::Api {
                        ui.painter().text(
                            rect.right_center() - vec2(9., 0.),
                            e::Align2::RIGHT_CENTER,
                            count.to_string(),
                            e::FontId::proportional(12.),
                            appearance::MUTED,
                        );
                    }
                }
                if !found {
                    ui.weak("没有匹配的设置");
                }
            });
    }
}
impl Studio {
    pub(super) fn settings_active(&self) -> bool {
        self.preferences.page.is_some() || self.models.open || self.chat.settings_open()
    }
    pub(super) fn settings_dialog(&mut self, ui: &Ui) -> bool {
        self.init_options(ui.ctx());
        // Contextual entry points in the voice panel and Agent use this same modal.
        if self.models.open {
            self.models.open = false;
            self.preferences.open(self.models.requested_page());
        }
        if self.preferences.page.is_none() && self.chat.settings_open() && !self.chat.busy() {
            self.preferences.open(Page::Agent);
        }
        let Some(mut page) = self.preferences.page else {
            return false;
        };
        if page == Page::Keys {
            self.keymap.capture(ui);
        }
        let mut close = false;
        let modal = e::Modal::new(e::Id::unique("studio-preferences"))
            .frame(
                e::Frame::window(&ui.ctx().global_style())
                    .fill(appearance::SURFACE)
                    .inner_margin(18.),
            )
            .show(ui.ctx(), |ui| {
                let screen = ui.ctx().content_rect();
                let w = (screen.width() - 68.).clamp(560., 1090.);
                let h = (screen.height() - 158.).clamp(240., 590.);
                let nav = (w * 0.19).clamp(150., 205.);
                ui.set_width(w);
                ui.horizontal(|ui| {
                    ui.heading("设置");
                    ui.with_layout(e::Layout::right_to_left(e::Align::Center), |ui| {
                        close = ui.button("关闭").clicked();
                    });
                });
                ui.add_space(6.);
                ui.separator();
                ui.add_space(6.);
                ui.horizontal_top(|ui| {
                    e::Frame::new()
                        .fill(e::Color32::from_rgb(30, 33, 39))
                        .inner_margin(10.)
                        .corner_radius(5.)
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.set_width(nav - 20.);
                                ui.set_height(h + 16.);
                                self.preferences.navigation(
                                    ui,
                                    &mut page,
                                    self.models.profile_count(),
                                );
                            });
                        });
                    ui.add_space(6.);
                    ui.vertical(|ui| {
                        let w = ui.available_width();
                        ui.set_width(w);
                        if !page.matches(&self.preferences.filter) {
                            ui.weak("试试其他关键词，或清空搜索查看全部设置。");
                            return;
                        }
                        ui.horizontal(|ui| {
                            ui.weak(format!("{}  ›", page.group().1));
                            ui.heading(page.title());
                        });
                        ui.add_space(8.);
                        ui.push_id(page as u8, |ui| match page {
                            Page::Models | Page::Runtime | Page::Api => {
                                self.models.settings_page(ui, h, page)
                            }
                            Page::Agent => {
                                if !self.chat.settings_open() {
                                    self.chat.settings();
                                }
                                e::ScrollArea::vertical().max_height(h).show(ui, |ui| {
                                    ui.set_max_width(w.min(680.));
                                    self.chat.configure(ui);
                                });
                                close |= !self.chat.settings_open();
                            }
                            Page::Keys => self.keymap.editor(ui, &mut self.preferences.query, h),
                            Page::Backup => self.backup_preferences(ui, h, &mut close),
                            Page::General | Page::Appearance | Page::Storage => {
                                self.interface_page(ui, page, h, &mut close)
                            }
                        });
                    });
                });
            });
        if page != Page::Keys {
            self.keymap.cancel();
        }
        if close || modal.should_close() {
            self.keymap.cancel();
            self.chat.cancel_settings();
            self.preferences.page = None;
            self.preferences.backup_draft = None;
            self.preferences.backup_status.clear();
        } else {
            self.preferences.page = Some(page);
        }
        true
    }

    fn backup_preferences(&mut self, ui: &mut Ui, height: f32, close: &mut bool) {
        let applied = self.recovery.backup_policy();
        let draft = self.preferences.backup_draft.get_or_insert(applied);
        e::ScrollArea::vertical().max_height(height).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("连续编辑时的待恢复检查点间隔");
                ui.add(e::DragValue::new(&mut draft.checkpoint_secs).range(1..=60).suffix(" 秒"));
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("保存前备份");
                for (secs, label) in [(0, "关闭"), (30, "30 秒"), (180, "3 分钟"), (600, "10 分钟")] {
                    ui.selectable_value(&mut draft.before_save_secs, secs, label);
                }
            });
            ui.weak("保存前备份保留原磁盘版本。Agent 和 MCP 写入前仍会备份。");
            ui.horizontal_wrapped(|ui| {
                ui.label("全部工程自动快照空间上限");
                ui.add(e::DragValue::new(&mut draft.history_mib).range(64..=16384).suffix(" MiB"));
            });
            ui.weak("应用后，超限时从最旧的保存前和保存时版本开始清理。待恢复、手动及接管前快照独立保留。");
            ui.horizontal_wrapped(|ui| {
                if ui.button("应用并清理超限版本").clicked() {
                    self.preferences.backup_status = match self.recovery.apply_backup_policy(*draft) {
                        Ok(()) => "备份策略已保存".into(),
                        Err(err) => format!("{err:#}"),
                    };
                }
                if ui.button("恢复默认值").clicked() {
                    *draft = recovery::Policy::default();
                }
                if ui.button("打开恢复中心…").clicked() {
                    self.notices.recovery_requested = true;
                    *close = true;
                }
            });
            if !self.preferences.backup_status.is_empty() {
                ui.label(&self.preferences.backup_status);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn category_search() {
        assert!(Page::Api.matches(" api "));
        assert!(Page::Runtime.matches("模型与服务"));
        assert!(Page::General.matches("通知"));
        assert!(Page::Storage.matches("自动保存 保留数"));
        assert!(Page::Backup.matches("快照 空间"));
        assert!(Page::Appearance.matches("外观 DPI"));
        assert!(!Page::Appearance.section("缩放", 1));
        assert!(Page::Keys.matches("快捷键 导入"));
        assert!(!Page::Keys.matches("下载"));
    }
    #[test]
    fn unified_settings_without_project() {
        let ctx = e::Context::default();
        let mut app = Studio::default();
        for (cmd, page) in [
            (Command::Settings, Page::General),
            (Command::AiSettings, Page::Agent),
            (Command::Models, Page::Models),
            (Command::Shortcuts, Page::Keys),
        ] {
            cmd.run(&mut app).unwrap();
            assert!(!app.can_run_commands());
            for dismiss in [false, true] {
                let mut input = e::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 640.))),
                    ..Default::default()
                };
                if dismiss {
                    input.events.push(e::Event::Key {
                        key: e::Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: e::Modifiers::NONE,
                    });
                }
                ctx.run_ui(input, |ui| {
                    assert!(app.settings_dialog(ui));
                })
                .drop_without_applying_deltas();
                if !dismiss {
                    assert!(app.preferences.page == Some(page));
                }
            }
            assert!(app.can_run_commands());
        }
    }
}
