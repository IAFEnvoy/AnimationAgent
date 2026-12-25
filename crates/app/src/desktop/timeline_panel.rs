use super::*;
mod edits;
mod video;
mod viewport;
use viewport::ViewState;
impl Studio {
    pub(super) fn timeline(&mut self, ui: &mut Ui) -> Result<()> {
        self.timeline_tools(ui)?;
        if self.chat.busy() {
            ui.disable();
        }
        if self.timeline_script {
            if e::ScrollArea::vertical()
                .id_salt("script-workspace")
                .show(ui, |ui| {
                    inspector::script_panel(
                        ui,
                        &mut self.doc,
                        &mut self.models,
                        &mut self.voice,
                        &mut self.endpoint,
                    )
                })
                .inner?
            {
                self.synth(false)?;
            }
            return Ok(());
        }
        let id = ui.scope_id().with((
            "timeline-view",
            self.doc.root(),
            self.doc.ep,
            st(self.doc.scene(), "id"),
        ));
        let mut view = ui.data(|d| d.get_temp::<ViewState>(id)).unwrap_or_default();
        let mut videos = video::tracks(&self.doc);
        let old_zoom = view.zoom;
        if ui.rect_contains_pointer(ui.available_rect_before_wrap()) {
            let delta = ui.input(|i| i.zoom_delta());
            if delta != 1. {
                view.zoom = (view.zoom * delta).clamp(1., 64.);
            }
        }
        view.controls(ui, self, &videos);
        videos.retain(|&i| !view.hidden.contains(st(&self.doc.objs()[i], "id")));
        let mut scroll = e::ScrollArea::both()
            .id_salt(id)
            .auto_shrink([false, false]);
        if old_zoom != view.zoom || (view.follow && self.playing.is_some() && view.zoom > 1.) {
            scroll = scroll.horizontal_scroll_offset(
                view.center_offset(ui.available_width(), self.time / length(self.doc.scene())),
            );
        }
        let result = scroll
            .show(ui, |ui| self.timeline_body(ui, &videos, &view))
            .inner;
        ui.data_mut(|d| d.insert_temp(id, view));
        result
    }
    fn timeline_body(&mut self, ui: &mut Ui, videos: &[usize], view: &ViewState) -> Result<()> {
        let height = |o: &V| {
            if o["videoClip"]["audioEnabled"] == true {
                45.0
            } else {
                28.0
            }
        };
        let offset: f32 = videos.iter().map(|&i| height(&self.doc.objs()[i])).sum();
        let total = length(self.doc.scene());
        self.time = self.time.clamp(0., total);
        let lips = arr(self.doc.scene(), "script")
            .iter()
            .any(|b| b["type"] == "dialogue" && !arr(&b["ttsConfig"], "aaLipKeys").is_empty());
        let rows = view.rows(lips, self.doc.scene()["aaSubtitles"]["enabled"] != false);
        let size = vec2(
            72. + (ui.available_width() - 72.).max(1.) * view.zoom,
            ui.available_height()
                .max(offset + 22. + rows.iter().flatten().count() as f32 * 28.),
        );
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect(
            rect,
            7.,
            INK,
            Stroke::new(1., appearance::LINE),
            e::StrokeKind::Inside,
        );
        for row in rows.iter().flatten().step_by(2) {
            let row = row - 1.;
            let lane = Rect::from_min_max(
                pos2(rect.left() + 1., rect.top() + offset + row),
                pos2(rect.right() - 1., rect.top() + offset + row + 27.),
            );
            painter.rect_filled(lane, 0., appearance::SURFACE);
        }
        let left = rect.left() + 65.;
        let w = (rect.width() - 72.).max(1.);
        if self.smoke && stage_smoke::enabled() {
            stage_smoke::ruler(ui.ctx(), pos2(left, rect.top() + 9.), w, resp.dragged());
        }
        let x = |ms: f32| left + ms / total * w;
        let y = rect.top();
        let ticks = (w / 90.).round().clamp(2., 2048.) as usize;
        let clip = ui.clip_rect();
        if self.timeline_grid {
            for i in visible_ticks(left, w, ticks * 4, clip, 1.) {
                if i % 4 == 0 {
                    continue;
                }
                let px = left + w * i as f32 / (ticks * 4) as f32;
                painter.line_segment(
                    [pos2(px, y + 17.), pos2(px, rect.bottom())],
                    Stroke::new(1., PANEL.gamma_multiply(0.55)),
                );
            }
        }
        // Labels can extend across the clip edge even when the tick is outside.
        for i in visible_ticks(left, w, ticks, clip, 80.) {
            let px = left + w * i as f32 / ticks as f32;
            painter.line_segment(
                [pos2(px, y + 17.), pos2(px, rect.bottom())],
                Stroke::new(1., PANEL),
            );
            painter.text(
                pos2(px, y + 2.),
                if i == ticks {
                    e::Align2::RIGHT_TOP
                } else {
                    e::Align2::LEFT_TOP
                },
                format!("{:.1}", total * i as f32 / ticks as f32 / 1000.),
                e::FontId::monospace(10.),
                appearance::MUTED,
            );
        }
        let ruler_y = y;
        let mut top = y + 20.;
        for &index in videos {
            let lane = Rect::from_min_size(pos2(left, top), vec2(w, 25.));
            top += height(&self.doc.objs()[index]);
            self.video_track(ui, index, lane, total)?;
        }
        let y = y + offset;
        for (label, row) in viewport::LABELS.iter().zip(rows) {
            if let Some(row) = row {
                painter.text(
                    pos2(rect.left() + 12., y + row + 12.),
                    e::Align2::LEFT_CENTER,
                    *label,
                    e::FontId::proportional(13.),
                    appearance::MUTED,
                );
            }
        }
        let [script, actions, audio, lip, subtitle] = rows;
        if (resp.clicked() || resp.dragged())
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let resume = if self.scrub.enabled && resp.dragged() {
                self.playing_mode().or(self.scrub.resume)
            } else {
                None
            };
            self.stop();
            self.scrub.resume = resume;
            self.setup = false;
            let mut target = ((pos.x - left) / w).clamp(0., 1.) * total;
            if self.timeline_snap {
                let boundaries =
                    arr(self.doc.scene(), "script")
                        .iter()
                        .scan(0., |position, block| {
                            *position += duration(block);
                            Some(*position)
                        });
                let candidates = std::iter::once(0.)
                    .chain(boundaries)
                    .chain(edits::markers(self.doc.scene(), total))
                    .chain(beats::markers(self.doc.scene(), total))
                    .chain(videos.iter().flat_map(|&i| {
                        let object = &self.doc.objs()[i];
                        let clip = VideoClip::read(object, asset(&self.doc.p, object));
                        [clip.start_ms, clip.start_ms + clip.duration_ms()]
                    }));
                target = snap_time(target, total, w, candidates);
            }
            self.time = target;
            if resp.dragged() && self.scrub.enabled {
                self.scrub_to(target);
            }
            if resp.clicked() && pos.y >= y + 20. {
                if self
                    .doc
                    .selected()
                    .is_some_and(|i| video::is_video(&self.doc, i))
                {
                    self.doc.object.clear();
                }
                self.workspace.request(PanelId::Script);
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
            if (resp.clicked() || resp.dragged())
                && self.time >= start
                && (self.time < start + d || start + d >= total)
            {
                self.doc.block = i;
            }
            if x(start + d) < clip.left() || x(start) > clip.right() {
                start += d;
                continue;
            }
            if let Some(row) = script {
                let clip =
                    Rect::from_min_max(pos2(x(start), y + row), pos2(x(start + d), y + row + 25.));
                painter.rect_filled(
                    clip.shrink(1.),
                    4.,
                    if self.doc.block == i {
                        appearance::ACCENT
                    } else {
                        C::from_rgb(67, 57, 110)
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
            }
            if let Some(row) = actions {
                for a in arr(b, "actions") {
                    let (a0, a1) = action_times(b, a);
                    let px = x(start + a0);
                    let end = if a["category"] == "duration" {
                        x(start + a1)
                    } else {
                        px + 4.
                    };
                    painter.rect_filled(
                        Rect::from_min_max(pos2(px, y + row + 3.), pos2(end, y + row + 18.)),
                        3.,
                        MINT,
                    );
                }
            }
            if let Some(row) = audio
                && b["ttsConfig"]["audioPath"].is_string()
            {
                painter.rect_filled(
                    Rect::from_min_max(
                        pos2(x(start), y + row + 2.),
                        pos2(x(start + d), y + row + 20.),
                    ),
                    3.,
                    C::from_rgb(48, 83, 121),
                );
                waveform::paint(
                    ui,
                    Rect::from_min_max(
                        pos2(x(start), y + row + 2.),
                        pos2(x(start + d), y + row + 20.),
                    ),
                    self.doc.root(),
                    b,
                    d / 1000.,
                );
            }
            if let Some(row) = subtitle
                && b["type"] != "action"
            {
                let subtitle_y = y + row;
                let id = ui.scope_id().with((
                    "subtitle-track",
                    self.doc.root(),
                    st(&b["ttsConfig"], "audioPath"),
                    crate::editor::version(&b["ttsConfig"]["aaAlignedCues"]),
                    st(b, "text"),
                    d.to_bits(),
                ));
                let auto;
                let cues = if let Some(manual) = b["aaSubtitleCues"].as_array() {
                    manual.as_slice()
                } else {
                    auto = ui
                        .data(|m| m.get_temp::<std::sync::Arc<Vec<V>>>(id))
                        .unwrap_or_else(|| {
                            let timing = crate::timeline::speech_timing(self.doc.root(), b);
                            let items = std::sync::Arc::new(crate::timeline::subtitles::cues(
                                b,
                                timing.as_deref().unwrap_or(&V::Null),
                            ));
                            ui.data_mut(|m| m.insert_temp(id, items.clone()));
                            items
                        });
                    auto.as_slice()
                };
                for c in cues {
                    let a = n(c, "startMs", 0.).max(0.);
                    let z = n(c, "endMs", 0.).min(d);
                    if z <= a {
                        continue;
                    }
                    let span = Rect::from_min_max(
                        pos2(x(start + a), subtitle_y),
                        pos2(x(start + z), subtitle_y + 17.),
                    );
                    painter.rect_filled(span, 2., C::from_rgb(49, 95, 94));
                    if span.width() > 12. {
                        painter
                            .with_clip_rect(span.shrink(1.).intersect(rect))
                            .text(
                                span.left_center() + vec2(4., 0.),
                                e::Align2::LEFT_CENTER,
                                st(c, "text"),
                                e::FontId::proportional(11.),
                                C::WHITE,
                            );
                    }
                }
            }
            if let Some(row) = lip
                && b["type"] == "dialogue"
            {
                let keys = arr(&b["ttsConfig"], "aaLipKeys");
                let mut last = f32::NEG_INFINITY;
                for (index, key) in keys.iter().enumerate() {
                    let ms = key[0].as_u64().unwrap_or(0) as f32;
                    let px = x(start + ms);
                    if ms >= d || px - last < 1. {
                        continue;
                    }
                    last = px;
                    let end = keys
                        .get(index + 1)
                        .and_then(|v| v[0].as_u64())
                        .map_or(d, |v| v as f32)
                        .clamp(ms, d);
                    let (name, color) = match key[1].as_str() {
                        Some("open") => ("张嘴", C::from_rgb(96, 168, 236)),
                        Some("wide") => ("横嘴", C::from_rgb(99, 197, 177)),
                        Some("round") => ("圆嘴", C::from_rgb(179, 145, 232)),
                        Some("closed") => ("闭唇", C::from_rgb(239, 177, 117)),
                        _ => ("待机", C::from_rgb(87, 97, 111)),
                    };
                    let span =
                        Rect::from_min_max(pos2(px, y + row), pos2(x(start + end), y + row + 17.));
                    painter.rect_filled(span, 2., color);
                    if span.width() > 34. {
                        painter.text(
                            span.center(),
                            e::Align2::CENTER_CENTER,
                            name,
                            e::FontId::proportional(11.),
                            if name == "待机" { C::WHITE } else { INK },
                        );
                    }
                    if resp.hover_pos().is_some_and(|pos| span.contains(pos)) {
                        resp.clone()
                            .on_hover_text(format!("{name} · 台词内 {ms:.0} ms"));
                    }
                }
            }
            start += d;
        }
        if start == 0. && videos.is_empty() {
            painter.text(
                rect.center(),
                e::Align2::CENTER_CENTER,
                "点击上方「＋ 旁白」或「＋ 演出」开始编排",
                e::FontId::proportional(15.),
                appearance::MUTED,
            );
        }
        let range = &self.tools.range;
        let rate = n(&self.doc.p["meta"], "fps", 25.).clamp(1., 120.);
        if let Some((start, end)) = self.region() {
            painter.rect_filled(
                Rect::from_min_max(pos2(x(start), ruler_y + 16.), pos2(x(end), ruler_y + 20.)),
                0.,
                appearance::ACCENT,
            );
        }
        for (frame, label) in [(range.start, "I"), (range.end, "O")] {
            if let Some(index) = frame {
                let t = (index as f32 + if label == "O" { 1. } else { 0. }) * 1000. / rate;
                let px = x(t.min(total));
                let color = if range.enabled {
                    appearance::ACCENT
                } else {
                    appearance::MUTED
                };
                painter.vline(px, ruler_y + 16.0..=rect.bottom(), Stroke::new(1., color));
                painter.text(
                    pos2(px, ruler_y + 20.),
                    if label == "I" {
                        e::Align2::LEFT_TOP
                    } else {
                        e::Align2::RIGHT_TOP
                    },
                    label,
                    e::FontId::monospace(12.),
                    color,
                );
            }
        }
        for ms in beats::markers(self.doc.scene(), total) {
            let px = x(ms);
            if px < clip.left() - 3. || px > clip.right() + 3. {
                continue;
            }
            painter.vline(
                px,
                ruler_y + 16.0..=rect.bottom(),
                Stroke::new(1., MINT.gamma_multiply(0.4)),
            );
            painter.circle_filled(pos2(px, ruler_y + 16.0), 2.5, MINT);
        }
        for ms in edits::markers(self.doc.scene(), total) {
            let px = x(ms);
            if px < clip.left() - 6. || px > clip.right() + 6. {
                continue;
            }
            let gold = C::from_rgb(250, 190, 65);
            painter.vline(
                px,
                ruler_y + 12.0..=rect.bottom(),
                Stroke::new(1., gold.gamma_multiply(0.5)),
            );
            painter.add(e::Shape::convex_polygon(
                vec![
                    pos2(px - 5., ruler_y + 10.),
                    pos2(px + 5., ruler_y + 10.),
                    pos2(px, ruler_y + 17.),
                ],
                gold,
                Stroke::NONE,
            ));
        }
        let px = x(self.time);
        let playhead = C::from_rgb(248, 92, 106);
        painter.line_segment(
            [pos2(px, ruler_y + 15.), pos2(px, rect.bottom())],
            Stroke::new(1.5, playhead),
        );
        painter.add(e::Shape::convex_polygon(
            vec![
                pos2(px - 4., ruler_y + 15.),
                pos2(px + 4., ruler_y + 15.),
                pos2(px, ruler_y + 21.),
            ],
            playhead,
            Stroke::NONE,
        ));
        Ok(())
    }

    fn timeline_tools(&mut self, ui: &mut Ui) -> Result<()> {
        use transport::{Icon, icon};
        ui.scope(|ui| -> Result<()> {
            ui.spacing_mut().item_spacing = vec2(4., 2.);
            ui.horizontal(|ui| -> Result<()> {
                ui.selectable_value(&mut self.timeline_script, false, "时间轴");
                if !self.timeline_script {
                    ui.checkbox(&mut self.scrub.enabled, "拖动试听")
                        .on_hover_text("拖动播放头试听当前场景，松开停止");
                    let quick = self.playing_mode() == Some(playback::PreviewMode::Quick);
                    if ui
                        .add_enabled(
                            !self.doc.scene().is_null() && !self.chat.busy(),
                            e::Button::selectable(quick, "快速预览"),
                        )
                        .on_hover_text("从播放头立即开始静音预览，点击同一按钮暂停")
                        .clicked()
                    {
                        self.quick_preview()?;
                        ui.ctx().request_repaint();
                    }
                }
                if ui
                    .selectable_value(&mut self.timeline_script, true, "剧本工作台")
                    .clicked()
                {
                    self.stop();
                }
                ui.with_layout(e::Layout::right_to_left(e::Align::Center), |ui| {
                    if ui
                        .add(e::Button::new("×").frame(false))
                        .on_hover_text("收起时间轴 · 从窗口菜单恢复")
                        .clicked()
                    {
                        self.hide_timeline();
                    }
                });
                Ok(())
            })
            .inner?;
            ui.separator();
            if self.chat.busy() {
                ui.disable();
            }
            if self.timeline_script {
                return Ok(());
            }
            ui.horizontal(|ui| -> Result<()> {
                appearance::eyebrow(ui, "时间轴");
                if icon(ui, Icon::Cursor, "选择片段 / 定位播放头", true, false).clicked() {
                    self.inspector_hidden = false;
                    self.workspace.request(PanelId::Script);
                }
                if icon(ui, Icon::Snap, "吸附到片段边界", self.timeline_snap, false).clicked()
                {
                    self.timeline_snap = !self.timeline_snap;
                }
                if icon(ui, Icon::Grid, "显示细分网格", self.timeline_grid, false).clicked() {
                    self.timeline_grid = !self.timeline_grid;
                }
                ui.separator();
                let selected_video = self
                    .doc
                    .selected()
                    .filter(|&i| video::is_video(&self.doc, i));
                if let Some(index) = selected_video {
                    let enabled = self.video_cut(index).is_some();
                    let audio_only = self.doc.objs()[index]["aaVideoAudioOnly"] == true;
                    if ui
                        .add_enabled(
                            enabled,
                            e::Button::new(if audio_only {
                                "分割原声"
                            } else {
                                "分割视频"
                            }),
                        )
                        .on_hover_text("在播放头处分割选中的视频")
                        .clicked()
                    {
                        self.split_video(index)?;
                    }
                }
                let index = self.doc.block;
                let blocks = arr(self.doc.scene(), "script");
                let split_at = self.time - blocks.iter().take(index).map(duration).sum::<f32>();
                let can_split = blocks.get(index).is_some_and(|block| {
                    block["type"] == "action"
                        && arr(block, "actions").is_empty()
                        && split_at >= 1.
                        && duration(block) - split_at >= 1.
                });
                if selected_video.is_none()
                    && ui
                        .add_enabled_ui(can_split, |ui| {
                            icon(
                                ui,
                                Icon::Scissors,
                                "在播放头处切分无动作的演出片段",
                                false,
                                false,
                            )
                        })
                        .inner
                        .clicked()
                {
                    self.stop();
                    if let Some(blocks) = self.doc.scene_mut()["script"].as_array_mut() {
                        let current = &mut blocks[index];
                        let mut tail = current.clone();
                        tail["id"] = json!(uid());
                        tail["duration"] = json!(duration(current) - split_at);
                        current["duration"] = json!(split_at);
                        blocks.insert(index + 1, tail);
                        self.doc.block = index + 1;
                    }
                }
                if let Some(video_index) = selected_video {
                    if icon(ui, Icon::Trash, "删除选中的视频或原声片段", false, false).clicked()
                    {
                        self.stop();
                        self.doc.save()?;
                        self.doc.remove_object(video_index)?;
                    }
                } else if ui
                    .add_enabled_ui(index < blocks_len(&self.doc), |ui| {
                        icon(ui, Icon::Trash, "删除所选剧本片段", false, false)
                    })
                    .inner
                    .clicked()
                {
                    self.stop();
                    if let Some(blocks) = self.doc.scene_mut()["script"].as_array_mut() {
                        blocks.remove(index);
                    }
                    self.doc.normalize();
                }
                if icon(
                    ui,
                    Icon::Layers,
                    "打开图层列表",
                    self.workspace.visible(PanelId::Layers),
                    false,
                )
                .clicked()
                {
                    self.workspace.request(PanelId::Layers);
                }
                ui.menu_button("＋", |ui| {
                    for (kind, label) in [
                        ("narration", "旁白"),
                        ("dialogue", "对白"),
                        ("action", "演出"),
                    ] {
                        if ui.button(label).clicked() {
                            self.stop();
                            let previous_end = arr(self.doc.scene(), "script")
                                .iter()
                                .map(duration)
                                .sum::<f32>();
                            let mut block = json!({"type": kind, "id": uid(), "actions": []});
                            if kind == "action" {
                                block["duration"] = json!(2000);
                            } else {
                                block["text"] = json!("新台词");
                            }
                            if kind == "dialogue" {
                                block["instanceId"] = json!(self.doc.object);
                            }
                            push(self.doc.scene_mut(), "script", block);
                            self.doc.block = blocks_len(&self.doc) - 1;
                            self.time = previous_end;
                            self.workspace.request(PanelId::Script);
                            self.inspector_hidden = false;
                            self.setup = false;
                            ui.close();
                        }
                    }
                })
                .response
                .on_hover_text("添加剧本片段");
                ui.separator();
                if icon(ui, Icon::Settings, "打开场景属性", false, false).clicked() {
                    self.inspector_hidden = false;
                    self.workspace.request(PanelId::Properties);
                }
                for (glyph, label, command) in [
                    (Icon::Undo, "撤销", commands::Command::Undo),
                    (Icon::Redo, "重做", commands::Command::Redo),
                ] {
                    if ui
                        .add_enabled_ui(command.available(self), |ui| {
                            icon(ui, glyph, label, false, false)
                        })
                        .inner
                        .clicked()
                    {
                        command.run(self)?;
                    }
                }
                ui.with_layout(e::Layout::right_to_left(e::Align::Center), |ui| {
                    if ui.selectable_label(!self.setup, "演出").clicked() {
                        self.setup = false;
                    }
                    if ui.selectable_label(self.setup, "布景").clicked() {
                        self.stop();
                        self.setup = true;
                    }
                });
                Ok(())
            })
            .inner
        })
        .inner
    }
}

fn blocks_len(doc: &Document) -> usize {
    arr(doc.scene(), "script").len()
}

fn visible_ticks(
    left: f32,
    width: f32,
    ticks: usize,
    clip: Rect,
    margin: f32,
) -> std::ops::Range<usize> {
    let index = |x: f32| (x - left) / width * ticks as f32;
    let first = index(clip.left() - margin).floor().max(0.) as usize;
    let last = index(clip.right() + margin).ceil();
    let end = (last + 1.).clamp(0., (ticks + 1) as f32) as usize;
    first.min(end)..end
}

fn snap_time(target: f32, total: f32, width: f32, candidates: impl Iterator<Item = f32>) -> f32 {
    candidates
        .min_by(|a, b| (*a - target).abs().total_cmp(&(*b - target).abs()))
        .filter(|boundary| (*boundary - target).abs() / total * width <= 7.)
        .unwrap_or(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_ruler_limits_ticks_to_scrolled_view_with_label_margin() {
        let left = -122_000.;
        let width = 184_320.;
        let ticks = 2048;
        let clip = Rect::from_min_max(pos2(0., 0.), pos2(800., 200.));
        for (count, margin) in [(ticks, 80.), (ticks * 4, 1.)] {
            let visible = visible_ticks(left, width, count, clip, margin);
            assert!(visible.clone().count() < 40);
            for i in 0..=count {
                let x = left + width * i as f32 / count as f32;
                if (clip.left() - margin..=clip.right() + margin).contains(&x) {
                    assert!(visible.contains(&i), "missing tick {i} at {x}");
                }
            }
        }
        assert_eq!(visible_ticks(1000., width, ticks, clip, 80.).count(), 0);
        assert_eq!(
            visible_ticks(-2. * width, width, ticks, clip, 80.).count(),
            0
        );
    }

    #[test]
    fn beat_snap_uses_logical_points_and_preserves_tie_order() {
        let scene = json!({"aaBeatMarkersMs": [100_000, 100_400, -5, 4_000_000]});
        let total = 3_600_000.;
        let width = 64_000.;
        let snap = |target, width| {
            snap_time(
                target,
                total,
                width,
                std::iter::once(99_800.).chain(beats::markers(&scene, total)),
            )
        };
        assert_eq!(snap(99_900., width), 99_800.);
        assert_eq!(snap(100_250., width), 100_400.);
        assert_eq!(snap(100_800., width), 100_800.);
        assert_eq!(snap(100_800., width / 2.), 100_400.);
    }
}
