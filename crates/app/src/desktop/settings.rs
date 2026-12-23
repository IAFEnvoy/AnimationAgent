#[cfg(test)]
use super::commands::Command;
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    General,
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
    collapsed: bool,
}
impl Preferences {
    pub(super) fn open(&mut self, page: Page) {
        self.page = Some(page);
        self.query.clear();
        self.filter.clear();
        self.collapsed = false;
    }
}
impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::General => "常规",
            Self::Agent => "AI 助手",
            Self::Keys => "键盘快捷键",
            Self::Models => "本地模型",
            Self::Runtime => "推理运行时",
            Self::Api => "API 服务",
        }
    }
    fn model_group(self) -> bool {
        matches!(self, Self::Models | Self::Runtime | Self::Api)
    }
    fn matches(self, filter: &str) -> bool {
        let hints = match self {
            Self::General => "通知 错误 性能 缓存",
            Self::Agent => "agent 对话 密钥",
            Self::Keys => "快捷键 keymap",
            Self::Models => "下载 配音 转写 抠图",
            Self::Runtime => "runtime cpu",
            Self::Api => "云端 tts asr",
        };
        let key = filter.trim().to_lowercase();
        (self.model_group() && "模型与服务".contains(&key))
            || format!("{} {hints}", self.title())
                .to_lowercase()
                .contains(&key)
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
                let mut group = false;
                let mut found = false;
                for item in [
                    Page::General,
                    Page::Keys,
                    Page::Agent,
                    Page::Models,
                    Page::Runtime,
                    Page::Api,
                ] {
                    if !item.matches(&self.filter) {
                        continue;
                    }
                    found = true;
                    if item.model_group() && !group {
                        group = true;
                        let sense = if searching {
                            e::Sense::hover()
                        } else {
                            e::Sense::click()
                        };
                        let (row, response) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 31.), sense);
                        if response.clicked() {
                            self.collapsed = !self.collapsed;
                        }
                        let expanded = searching || !self.collapsed;
                        response.widget_info(|| {
                            e::WidgetInfo::labeled(e::Role::Button, !searching, "模型与服务")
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
                            "模型与服务",
                            e::FontId::proportional(14.),
                            color,
                        );
                    }
                    if item.model_group() && self.collapsed && !searching {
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
                    let x = if item.model_group() { 35. } else { 19. };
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
                        ui.horizontal(|ui| {
                            if page.model_group() {
                                ui.weak("模型与服务  ›");
                            }
                            ui.heading(page.title());
                        });
                        ui.add_space(8.);
                        ui.push_id(page as u8, |ui| match page {
                            Page::Models | Page::Runtime | Page::Api => {
                                self.models.settings_page(ui, &mut self.doc, h, page)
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
                            Page::General => {
                                ui.strong("通知与错误提示");
                                ui.add_space(6.);
                                let mut mascot = self.notices.mascot;
                                if ui.checkbox(&mut mascot, "报错时显示趣味图标").changed()
                                {
                                    self.notices.toggle(ui.ctx());
                                }
                                if ui.button("查看通知记录…").clicked() {
                                    self.notices.history = true;
                                    close = true;
                                }
                                ui.add_space(15.);
                                ui.separator();
                                ui.add_space(8.);
                                ui.strong("性能与存储");
                                ui.weak("查看内存、帧耗时，管理视频代理缓存。");
                                if ui.button("性能诊断与视频代理缓存…").clicked() {
                                    self.performance.open();
                                    close = true;
                                }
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
        } else {
            self.preferences.page = Some(page);
        }
        true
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
