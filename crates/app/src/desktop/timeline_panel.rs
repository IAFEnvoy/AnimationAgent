use super::*;
impl Studio {
    pub(super) fn timeline(&mut self, ui: &mut Ui) -> Result<()> {
        let total = length(self.doc.scene());
        self.time = self.time.clamp(0., total);
        ui.horizontal(|ui| -> Result<()> {
            if button(
                ui,
                if self.playing.is_some() {
                    "暂停"
                } else {
                    "播放"
                },
            ) {
                self.playback()?
            }
            if ui.button("回到开头").clicked() {
                self.stop();
                self.time = 0.;
                self.setup = false;
            }
            if ui.selectable_label(self.setup, "布景").clicked() {
                self.stop();
                self.setup = true;
            }
            if ui.selectable_label(!self.setup, "演出").clicked() {
                self.setup = false;
            }
            ui.label(
                R::new(format!(
                    "{:06.2}  /  {:.2} s",
                    self.time / 1000.,
                    total / 1000.
                ))
                .monospace()
                .color(MINT),
            );
            ui.separator();
            for (k, label) in [
                ("narration", "＋ 旁白"),
                ("dialogue", "＋ 对白"),
                ("action", "＋ 演出"),
            ] {
                if ui.button(label).clicked() {
                    self.stop();
                    let mut b = json!({"type":k,"id":uid(),"actions":[]});
                    if k == "action" {
                        b["duration"] = json!(2000)
                    } else {
                        b["text"] = json!("新台词");
                    }
                    if k == "dialogue" {
                        b["instanceId"] = json!(self.doc.object);
                    }
                    push(self.doc.scene_mut(), "script", b);
                    self.doc.block = arr(self.doc.scene(), "script").len() - 1;
                    self.time = total.min(length(self.doc.scene()) - 1.);
                    self.right = 1;
                    self.setup = false;
                }
            }
            Ok(())
        })
        .inner?;
        let size = vec2(ui.available_width(), ui.available_height().max(76.));
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 5., INK);
        let left = rect.left() + 65.;
        let w = (rect.width() - 72.).max(1.);
        let x = |ms: f32| left + ms / total * w;
        let y = rect.top();
        for i in 0..=10 {
            let px = left + w * i as f32 / 10.;
            painter.line_segment(
                [pos2(px, y + 17.), pos2(px, rect.bottom())],
                Stroke::new(1., PANEL),
            );
            painter.text(
                pos2(px, y + 2.),
                e::Align2::LEFT_TOP,
                format!("{:.1}", total * i as f32 / 10000.),
                e::FontId::monospace(10.),
                C::GRAY,
            );
        }
        for (i, label) in ["剧本", "动作", "音频"].iter().enumerate() {
            painter.text(
                pos2(rect.left() + 12., y + 32. + i as f32 * 28.),
                e::Align2::LEFT_CENTER,
                label,
                e::FontId::proportional(13.),
                C::LIGHT_GRAY,
            );
        }
        if (resp.clicked() || resp.dragged())
            && let Some(pos) = resp.interact_pointer_pos()
        {
            self.stop();
            self.setup = false;
            self.time = ((pos.x - left) / w).clamp(0., 1.) * total;
            if resp.clicked() {
                self.right = 1;
            }
        }
        let mut start = 0.;
        for (i, b) in arr(
            &self.doc.p["episodes"][self.doc.ep]["scenes"][self.doc.sc],
            "script",
        )
        .iter()
        .enumerate()
        {
            let d = duration(b);
            if (resp.clicked() || resp.dragged() || self.playing.is_some())
                && self.time >= start
                && self.time < start + d
            {
                self.doc.block = i;
            }
            let clip = Rect::from_min_max(pos2(x(start), y + 20.), pos2(x(start + d), y + 45.));
            painter.rect_filled(
                clip.shrink(1.),
                4.,
                if self.doc.block == i {
                    MINT
                } else {
                    C::from_rgb(62, 96, 104)
                },
            );
            let label = if b["type"] == "action" {
                "演出"
            } else {
                st(b, "text")
            };
            painter.with_clip_rect(clip.intersect(rect)).text(
                clip.left_center() + vec2(6., 0.),
                e::Align2::LEFT_CENTER,
                label,
                e::FontId::proportional(13.),
                if self.doc.block == i { INK } else { C::WHITE },
            );
            for a in arr(b, "actions") {
                let (a0, a1) = action_times(b, a);
                let px = x(start + a0);
                let end = if a["category"] == "duration" {
                    x(start + a1)
                } else {
                    px + 4.
                };
                painter.rect_filled(
                    Rect::from_min_max(pos2(px, y + 51.), pos2(end, y + 66.)),
                    3.,
                    LILAC,
                );
            }
            if b["ttsConfig"]["audioPath"].is_string() {
                painter.rect_filled(
                    Rect::from_min_max(pos2(x(start), y + 78.), pos2(x(start + d), y + 96.)),
                    3.,
                    C::from_rgb(68, 123, 180),
                );
            }
            start += d;
        }
        if start == 0. {
            painter.text(
                rect.center(),
                e::Align2::CENTER_CENTER,
                "点击上方「＋ 旁白」或「＋ 演出」开始编排",
                e::FontId::proportional(15.),
                C::GRAY,
            );
        }
        let px = x(self.time);
        painter.line_segment(
            [pos2(px, y + 15.), pos2(px, rect.bottom())],
            Stroke::new(2., C::WHITE),
        );
        Ok(())
    }
}
