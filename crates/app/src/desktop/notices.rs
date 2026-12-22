use super::*;
use std::collections::VecDeque;
const MASCOT: &str = "error-art-enabled";
pub(super) fn error_icon(ui: &mut Ui, size: f32) {
    if ui
        .data(|d| d.get_temp::<bool>(e::Id::unique(MASCOT)))
        .unwrap_or(true)
    {
        let id = e::Id::unique("error-art");
        let tex = ui.data(|d| d.get_temp::<e::TextureHandle>(id)).or_else(|| {
            let image = image::load_from_memory(include_bytes!("../../data/error-mascot.jpg"))
                .ok()?
                .to_rgba8();
            let tex = ui.ctx().load_texture(
                "error-art",
                e::ColorImage::from_rgba_unmultiplied(
                    [image.width() as usize, image.height() as usize],
                    image.as_raw(),
                ),
                e::TextureOptions::LINEAR,
            );
            ui.data_mut(|d| d.insert_temp(id, tex.clone()));
            Some(tex)
        });
        if let Some(tex) = tex {
            ui.add(e::Image::new((tex.id(), vec2(size, size * 0.864))).corner_radius(8.));
            return;
        }
    }
    ui.label(R::new("!").strong().size(size * 0.65).color(C::LIGHT_RED));
}
#[derive(Default)]
pub(super) struct Notices {
    pub history: bool,
    pub recovery_requested: bool,
    pub mascot: bool,
    initialized: bool,
    previous: String,
    explicit_error: bool,
    entries: VecDeque<(bool, String)>,
    until: Option<Instant>,
    details: Option<(bool, String)>,
}
impl Notices {
    pub fn init(&mut self, ctx: &e::Context) {
        if !self.initialized {
            self.initialized = true;
            self.mascot = std::env::var("AA_ERROR_MASCOT").as_deref() != Ok("0");
            ctx.data_mut(|d| d.insert_temp(e::Id::unique(MASCOT), self.mascot));
        }
    }
    pub fn toggle(&mut self, ctx: &e::Context) {
        self.mascot = !self.mascot;
        ctx.data_mut(|d| d.insert_temp(e::Id::unique(MASCOT), self.mascot));
    }
    fn push(&mut self, error: bool, text: &str) {
        self.entries.push_front((error, text.to_owned()));
        self.entries.truncate(24);
        self.until = Some(Instant::now() + Duration::from_secs(if error { 8 } else { 3 }));
    }
    pub fn error(&mut self, text: &str) {
        self.explicit_error = true;
        if self
            .entries
            .front()
            .is_none_or(|(err, msg)| !err || msg != text)
            || self.until.is_none_or(|end| end <= Instant::now())
        {
            self.push(true, text);
        }
    }
    pub fn show(&mut self, ctx: &e::Context, status: &str) {
        if std::mem::take(&mut self.explicit_error) {
            self.previous = status.into();
        } else if self.previous != status {
            self.previous = status.into();
            if ["失败", "异常", "无法", "不可用", "冲突"]
                .iter()
                .any(|word| status.contains(word))
            {
                self.push(true, status);
            } else if [
                "已导出",
                "已打包",
                "已复制",
                "已设置",
                "已更新",
                "批量导出",
                "请确认",
                "已关闭",
                "已保存",
                "已移除",
                "区间已",
            ]
            .iter()
            .any(|word| status.starts_with(word))
            {
                self.push(false, status);
            }
        }
        let width = (ctx.content_rect().width() - 60.).clamp(120., 330.);
        if let Some(remaining) = self
            .until
            .and_then(|end| end.checked_duration_since(Instant::now()))
            && let Some((error, text)) = self.entries.front()
        {
            ctx.request_repaint_after(remaining);
            e::Area::new(e::Id::unique("editor-notice"))
                .order(e::Order::Foreground)
                .movable(false)
                .anchor(e::Align2::RIGHT_BOTTOM, [-14., -38.])
                .show(ctx, |ui| {
                    let accent = if *error {
                        C::from_rgb(255, 147, 131)
                    } else {
                        appearance::ACCENT
                    };
                    e::Frame::new()
                        .fill(C::from_rgb(39, 43, 51))
                        .stroke(Stroke::new(1., accent.gamma_multiply(0.65)))
                        .corner_radius(10.)
                        .inner_margin(12.)
                        .show(ui, |ui| {
                            ui.set_width(width);
                            ui.horizontal(|ui| {
                                if *error {
                                    error_icon(ui, 46.);
                                } else {
                                    ui.colored_label(accent, "✓");
                                }
                                ui.label(
                                    R::new(if *error { "操作未完成" } else { "通知" })
                                        .color(accent)
                                        .strong(),
                                );
                                ui.with_layout(e::Layout::right_to_left(e::Align::Center), |ui| {
                                    if ui.small_button("×").clicked() {
                                        self.until = None;
                                    }
                                    if ui.small_button("详情").clicked() {
                                        self.details = Some((*error, text.clone()));
                                        self.until = None;
                                    }
                                });
                            });
                            ui.add(e::Label::new(text.lines().next().unwrap_or("")).truncate())
                                .on_hover_text("点击详情查看完整内容");
                        });
                });
        }
        if self.history {
            e::Window::new("通知记录")
                .open(&mut self.history)
                .default_width(390.)
                .show(ctx, |ui| {
                    if self.entries.is_empty() {
                        ui.weak("本次运行暂无通知");
                        return;
                    }
                    if ui.small_button("清空记录").clicked() {
                        self.entries.clear();
                        self.until = None;
                    }
                    e::ScrollArea::vertical().max_height(360.).show(ui, |ui| {
                        for (error, text) in &self.entries {
                            ui.separator();
                            ui.horizontal(|ui| {
                                if ui.small_button("查看").clicked() {
                                    self.details = Some((*error, text.clone()));
                                }
                                ui.add(
                                    e::Label::new(R::new(text.lines().next().unwrap_or("")).color(
                                        if *error {
                                            C::LIGHT_RED
                                        } else {
                                            appearance::ACCENT
                                        },
                                    ))
                                    .truncate(),
                                );
                            });
                        }
                    });
                });
        }
        if let Some((error, text)) = &self.details {
            let mut open = true;
            let mut done = false;
            e::Window::new("通知详情")
                .open(&mut open)
                .collapsible(false)
                .default_width(440.)
                .show(ctx, |ui| {
                    if *error {
                        ui.horizontal(|ui| {
                            error_icon(ui, 88.);
                            ui.vertical(|ui| {
                                ui.heading("操作未完成");
                                ui.weak("请根据以下信息检查后重试。");
                            });
                        });
                    }
                    ui.add_space(8.);
                    e::Frame::new()
                        .inner_margin(12.)
                        .fill(C::from_rgb(26, 29, 35))
                        .corner_radius(6.)
                        .show(ui, |ui| {
                            e::ScrollArea::vertical().max_height(270.).show(ui, |ui| {
                                ui.add(e::Label::new(text.as_str()).wrap().selectable(true));
                            });
                        });
                    ui.add_space(8.);
                    ui.horizontal(|ui| {
                        if ui.button("复制详情").clicked() {
                            ctx.copy_text(text.clone());
                        }
                        if *error && ui.button("恢复中心").clicked() {
                            self.recovery_requested = true;
                            done = true;
                        }
                        done |= ui.button("关闭").clicked();
                    });
                });
            if done || !open {
                self.details = None;
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capped_and_deduplicated() {
        let mut n = Notices::default();
        for i in 0..35 {
            n.error(&format!("error {i}"));
        }
        n.error("error 34");
        assert_eq!(n.entries.len(), 24);
        assert_eq!(n.entries[1].1, "error 33");
    }

    #[test]
    fn explicit_error_survives_previous_status() {
        let mut n = Notices::default();
        let ctx = e::Context::default();
        let _ = ctx.run_ui(Default::default(), |_| {
            n.init(&ctx);
            n.show(&ctx, "已保存");
        });
        n.error("Agent 请求失败");
        for _ in 0..2 {
            let _ = ctx.run_ui(Default::default(), |_| n.show(&ctx, "已保存"));
        }
        assert_eq!(n.entries.len(), 2);
        assert_eq!(n.entries[0], (true, "Agent 请求失败".into()));
    }
}
