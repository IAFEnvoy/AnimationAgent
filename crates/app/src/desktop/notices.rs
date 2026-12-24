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
struct Card {
    id: u64,
    text: String,
    expires: Option<Instant>,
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
    cards: Vec<Card>,
    next_id: u64,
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
        if error
            && self
                .cards
                .iter()
                .any(|c| c.expires.is_none() && c.text == text)
        {
            return;
        }
        self.entries.push_front((error, text.to_owned()));
        self.entries.truncate(24);
        self.next_id += 1;
        self.cards.push(Card {
            id: self.next_id,
            text: text.to_owned(),
            expires: (!error).then(|| Instant::now() + Duration::from_secs(3)),
        });
    }
    pub fn error(&mut self, text: &str) {
        self.explicit_error = true;
        self.push(true, text);
    }
    fn expire(&mut self, now: Instant) {
        self.cards
            .retain(|c| c.expires.is_none_or(|deadline| deadline > now));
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
        let now = Instant::now();
        self.expire(now);
        if let Some(deadline) = self.cards.iter().filter_map(|c| c.expires).min() {
            ctx.request_repaint_after(deadline.saturating_duration_since(now));
        }
        if !self.cards.is_empty() {
            let mut dismissed = None;
            e::Area::new(e::Id::unique("editor-notice"))
                .order(e::Order::Foreground)
                .movable(false)
                .anchor(e::Align2::RIGHT_BOTTOM, [-14., -38.])
                .show(ctx, |ui| {
                    e::ScrollArea::vertical()
                        .id_salt("notice-stack")
                        .stick_to_bottom(true)
                        .max_height((ctx.content_rect().height() - 90.).max(80.) * 0.7)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 8.;
                            for card in &self.cards {
                                ui.push_id(card.id, |ui| {
                                    let error = card.expires.is_none();
                                    let text = &card.text;
                                    let accent = if error {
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
                                                if error {
                                                    error_icon(ui, 46.);
                                                } else {
                                                    ui.colored_label(accent, "✓");
                                                }
                                                ui.label(
                                                    R::new(if error {
                                                        "操作未完成"
                                                    } else {
                                                        "通知"
                                                    })
                                                    .color(accent)
                                                    .strong(),
                                                );
                                                ui.with_layout(
                                                    e::Layout::right_to_left(e::Align::Center),
                                                    |ui| {
                                                        if ui.small_button("×").clicked() {
                                                            dismissed = Some(card.id);
                                                        }
                                                        if ui.small_button("详情").clicked() {
                                                            self.details =
                                                                Some((error, text.clone()));
                                                            dismissed = Some(card.id);
                                                        }
                                                    },
                                                );
                                            });
                                            ui.add(
                                                e::Label::new(text.lines().next().unwrap_or(""))
                                                    .truncate(),
                                            )
                                            .on_hover_text("点击详情查看完整内容");
                                        });
                                });
                            }
                        });
                });
            if let Some(id) = dismissed {
                self.cards.retain(|c| c.id != id);
                ctx.request_repaint();
            }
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
    fn errors_survive_time_and_other_notices() {
        let mut n = Notices::default();
        n.error("A");
        n.push(false, "已保存");
        n.error("B");
        n.error("A");
        assert_eq!(n.cards.len(), 3);
        n.expire(Instant::now() + Duration::from_secs(600));
        assert_eq!(
            n.cards.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(),
            ["A", "B"]
        );
        n.cards.remove(0);
        n.error("A");
        assert_eq!(n.cards[1].text, "A");
    }
    #[test]
    fn capped_and_deduplicated() {
        let mut n = Notices::default();
        for i in 0..35 {
            n.error(&format!("error {i}"));
        }
        n.error("error 34");
        assert_eq!(n.entries.len(), 24);
        assert_eq!(n.cards.len(), 35);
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
