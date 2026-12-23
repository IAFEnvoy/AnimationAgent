use super::*;
mod selection;
pub(super) use selection::Drag;
use selection::Selection;
impl Studio {
    pub(super) fn fit_canvas(&mut self) {
        self.zoom = 1.;
        self.pan = e::Vec2::ZERO;
    }
    pub(super) fn canvas(&mut self, ui: &mut Ui, state: &egui_wgpu::RenderState) -> Result<()> {
        if self.doc.scene().is_null() {
            ui.centered_and_justified(|ui| ui.label("在左侧工程面板中添加场景"));
            return Ok(());
        }
        ui.horizontal(|ui| -> Result<()> {
            ui.with_layout(
                e::Layout::right_to_left(e::Align::Center),
                |ui| -> Result<()> {
                    if self.edit.focus && ui.button("恢复面板").clicked() {
                        self.edit.focus = false;
                    }
                    if self.edit.record.is_some()
                        && ui
                            .button(R::new("● 结束录制").color(C::LIGHT_RED))
                            .clicked()
                    {
                        self.edit.record = None;
                    }
                    if ui
                        .selectable_label(!self.inspector_hidden, "检查器")
                        .on_hover_text("显示或隐藏右侧检查器")
                        .clicked()
                    {
                        commands::Command::Inspector.run(self)?;
                    }
                    if ui.button("＋").on_hover_text("放大").clicked() {
                        self.zoom = (self.zoom * 1.2).min(6.);
                    }
                    if ui
                        .button(format!("{:.0}%", self.zoom * 100.))
                        .on_hover_text("适配画布")
                        .clicked()
                    {
                        self.fit_canvas();
                    }
                    if ui.button("−").on_hover_text("缩小").clicked() {
                        self.zoom = (self.zoom / 1.2).max(0.25);
                    }
                    ui.checkbox(&mut self.player.safe_area, "安全框").on_hover_text("动作安全区 90% · 标题安全区 80%");
                    if self.group.len() >= 2 && self.setup && self.edit.record.is_none() && self.path_editor.is_none() {
                        let mut arrange = None;
                        ui.menu_button("对齐分布", |ui| {
                            for (axis, labels) in [["左对齐","水平居中","右对齐","水平分布"],["顶对齐","垂直居中","底对齐","垂直分布"]].into_iter().enumerate() {
                                for (mode,label) in labels.into_iter().enumerate() {
                                    if ui.add_enabled(mode != 3 || self.group.len() >= 3, e::Button::new(label)).clicked() {
                                        arrange = Some((axis,mode));
                                        ui.close();
                                    }
                                }
                            }
                        });
                        if let Some((axis,mode)) = arrange {
                            crate::workbench::arrange(&mut self.doc,&self.group,axis,mode)?;
                        }
                    }
                    ui.separator();
                    ui.add(e::Label::new(R::new("操作提示").small().weak()).sense(Sense::hover()))
                        .on_hover_text(
                            "滚轮缩放 · 中键平移 · Alt 拖中心或暂停吸附 · Shift 等比缩放或 15° 吸附\n边点单轴缩放 · Ctrl/Cmd 点击多选，拖成员联合变换",
                        );
                    ui.with_layout(e::Layout::left_to_right(e::Align::Center), |ui| {
                        appearance::eyebrow(ui, "画布");
                        ui.add(
                            e::Label::new(R::new(st(self.doc.scene(), "title")).strong())
                                .truncate(),
                        );
                    });
                    Ok(())
                },
            )
            .inner
        })
        .inner?;
        if self.playing.is_some()
            || !self.workspace.visible(PanelId::Motion)
            || self
                .path_editor
                .as_mut()
                .is_some_and(|p| !p.controls(ui, &self.doc))
        {
            self.path_editor = None;
        }
        e::Panel::bottom("player_tools")
            .exact_size(88.)
            .resizable(false)
            .show(ui, |ui| self.player_tools(ui))
            .inner?;
        let layout = Layout::for_project(&self.doc.p);
        let [w, h] = layout.pixels;
        if self.view.as_ref().is_none_or(|v| {
            let texture = v.stage.texture();
            [texture.width(), texture.height()] != layout.pixels
                || !std::sync::Arc::ptr_eq(&v.owner.renderer, &state.renderer)
        }) {
            self.view = None;
            let stage = Stage::new(
                &state.device,
                &state.queue,
                format!("{:?}", state.adapter.get_info()),
                layout,
            );
            let id = state.renderer.write().register_native_texture(
                &state.device,
                &stage.texture().create_view(&Default::default()),
                wgpu::FilterMode::Linear,
            );
            self.view = Some(View {
                stage,
                id,
                node_image: None,
                owner: state.clone(),
            });
        }
        let view = self.view.as_mut().unwrap();
        let draft = nodes::Preview::take(ui);
        if draft.is_none() {
            view.node_image = None;
        }
        let playing = self.playing.is_some();
        let vector_target = if self.setup
            && !playing
            && draft.is_none()
            && self.path_editor.is_none()
            && self.edit.record.is_none()
            && self.group.len() <= 1
            && let Some(i) = self.doc.selected()
            && self.doc.objs()[i]["aaVector"].is_object()
            && !self
                .edit
                .locked
                .iter()
                .any(|id| within(self.doc.objs(), &self.doc.objs()[i], id))
        {
            let id = ui
                .scope_id()
                .with(("vector", self.doc.ep, self.doc.sc, &self.doc.object));
            crate::inspector::vector::canvas_tools(
                ui,
                id,
                &mut self.doc.scene_mut()["setup"]["objects"][i]["aaVector"],
            )
            .map(|target| (i, target))
        } else {
            None
        };
        let request = StageRequest {
            root: self.doc.root(),
            project: &self.doc.p,
            scene: self.doc.scene(),
            time: self.time,
            setup: self.setup,
            playing,
        };
        let block_draft = self.edit.preview_block(self.doc.scene());
        let draft_key = block_draft
            .map(|idx| format!("actions:{idx}:{}", self.edit.draft))
            .or_else(|| draft.as_ref().map(nodes::Preview::key));
        let path_key = self.path_editor.as_ref().map(|p| format!("{p:?}"));
        let apply_draft = |s: &V| {
            if block_draft.is_some() {
                self.edit.preview_scene(s)
            } else {
                draft.as_ref().unwrap().scene(s)
            }
        };
        let apply_path = |f: &mut Frame| self.path_editor.as_ref().unwrap().preview(&self.doc, f);
        let status = view.stage.render_with(
            request,
            draft_key
                .as_deref()
                .map(|k| (k, &apply_draft as &dyn Fn(&V) -> V)),
            path_key
                .as_deref()
                .map(|k| (k, &apply_path as &dyn Fn(&mut Frame))),
        )?;
        if status.published {
            ui.ctx().request_repaint();
        }
        if self.smoke
            && let Some(elapsed) = status.draw_time
            && std::env::var("ANIMATION_AGENT_SMOKE").as_deref() == Ok("canvas")
        {
            eprintln!("canvas {w}x{h} total_us={}", elapsed.as_micros());
        }
        let pending = status.pending;
        if status.busy || pending {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(if pending {
                    16
                } else {
                    120
                }));
        }
        let (area, response) = ui.allocate_exact_size(
            ui.available_size().max(vec2(1., 1.)),
            Sense::click_and_drag(),
        );
        let paint = ui.painter_at(area);
        paint.rect(
            area,
            8.,
            INK,
            Stroke::new(1., appearance::LINE),
            e::StrokeKind::Inside,
        );
        if response.dragged_by(e::PointerButton::Middle)
            || (self.workspace.hand && response.dragged_by(e::PointerButton::Primary))
        {
            self.pan += response.drag_delta();
        }
        if response.hovered() {
            let dy = ui.input(|i| i.smooth_scroll_delta.y);
            self.zoom = (self.zoom * (dy * 0.002).exp()).clamp(0.25, 6.);
        }
        let viewport = layout.fit(
            area.center().into(),
            area.size().into(),
            self.pan.into(),
            self.zoom,
        );
        let size = e::Vec2::from(viewport.size);
        let rect = Rect::from_min_size(viewport.min.into(), size);
        let screen = |xy| Pos2::from(viewport.screen(xy));
        let normalized = |p: Pos2| e::Vec2::from(viewport.normalized(p.into()));
        if status.ready {
            self.timings.preview();
        }
        if view.stage.visible() {
            paint.image(
                view.id,
                rect,
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                C::WHITE,
            );
        }
        if view.stage.visible() && !self.setup {
            self.video_overlay
                .update(ui.ctx(), &self.doc, view.stage.renderer());
            let fps = n(&self.doc.p["meta"], "fps", 25.).clamp(1., 120.);
            let clock = crate::engine::video_overlay::Clock::preview(
                &self.doc.p["episodes"][self.doc.ep],
                self.doc.sc,
                self.time,
                fps,
            );
            self.video_overlay.paint(
                ui.ctx(),
                &paint.with_clip_rect(rect.intersect(area)),
                rect,
                &self.doc.p,
                &clock,
            );
            if !self.video_overlay.issue().is_empty() {
                paint.text(
                    area.left_top() + vec2(7., 7.),
                    e::Align2::LEFT_TOP,
                    self.video_overlay.issue(),
                    e::FontId::proportional(12.),
                    C::LIGHT_RED,
                );
            }
        }
        paint.rect_stroke(
            rect,
            0.,
            Stroke::new(1., C::from_rgb(70, 78, 89)),
            e::StrokeKind::Outside,
        );
        if self.workspace.grid {
            let grid = paint.with_clip_rect(rect.intersect(area));
            for i in 1..=15 {
                let x = rect.left() + size.x * i as f32 / 16.;
                grid.vline(x, rect.y_range(), Stroke::new(1., C::from_white_alpha(65)));
                if i < 9 {
                    let y = rect.top() + size.y * i as f32 / 9.;
                    grid.hline(rect.x_range(), y, Stroke::new(1., C::from_white_alpha(65)));
                }
            }
        }
        if self.player.safe_area {
            for guides in selection::safe_rects(rect) {
                paint.rect_stroke(
                    guides,
                    0.,
                    Stroke::new(1., C::WHITE.gamma_multiply(0.65)),
                    e::StrokeKind::Inside,
                );
            }
        }
        if !view.stage.warning().is_empty() {
            paint.text(
                area.left_bottom() + vec2(6., -5.),
                e::Align2::LEFT_BOTTOM,
                view.stage.warning(),
                e::FontId::proportional(13.),
                C::LIGHT_RED,
            );
        }
        let label = if status.quick {
            "草稿快览 · 暂未叠加历史"
        } else if block_draft.is_some() {
            "编排草稿 · 未应用"
        } else if draft.is_some() {
            "节点草稿 · 未应用"
        } else if pending {
            "正在更新预览"
        } else {
            ""
        };
        if !label.is_empty() || !status.message.is_empty() {
            paint.text(
                area.left_top() + vec2(8., 6.),
                e::Align2::LEFT_TOP,
                format!("{label}  {}", status.message),
                e::FontId::proportional(13.),
                MINT,
            );
        }
        if !status.error.is_empty() {
            paint.text(
                area.left_bottom() + vec2(6., -24.),
                e::Align2::LEFT_BOTTOM,
                &status.error,
                e::FontId::proportional(13.),
                C::LIGHT_RED,
            );
        }
        if self.motion_capture.armed {
            self.drag = None;
            if playing
                || self.workspace.hand
                || self.edit.record.is_some()
                || self.path_editor.is_some()
                || block_draft.is_some()
                || draft.is_some()
                || vector_target.is_some()
                || ui.input(|i| i.key_pressed(e::Key::Escape) || !i.focused)
            {
                self.motion_capture.cancel();
                return Ok(());
            }
            // A pending feedback frame must not swallow the release event.
            if self.motion_capture.active() {
                self.motion_capture.update(ui, &paint, &mut self.doc);
                return Ok(());
            }
            paint.text(
                area.left_top() + vec2(10., 32.),
                e::Align2::LEFT_TOP,
                "● 拖动对象录制位移 · Esc 取消",
                e::FontId::proportional(14.),
                MINT,
            );
        }
        if response.dnd_hover_payload::<import::SymbolDrag>().is_some()
            && let Some(pos) = ui.input(|i| i.pointer.hover_pos())
            && rect.contains(pos)
        {
            let stroke = Stroke::new(2., appearance::ACCENT);
            paint.rect_stroke(rect, 0., stroke, e::StrokeKind::Inside);
            paint.circle_stroke(pos, 8., stroke);
            paint.text(
                pos - vec2(0., 14.),
                e::Align2::CENTER_BOTTOM,
                "松开插入元件",
                e::FontId::proportional(14.),
                appearance::ACCENT,
            );
            if let Some(payload) = response.dnd_release_payload::<import::SymbolDrag>() {
                self.place_symbol(&payload, normalized(pos))?;
            }
            return Ok(());
        }
        if response
            .dnd_hover_payload::<assets::personal::placement::LibraryDrag>()
            .is_some()
            && let Some(pos) = ui.input(|i| i.pointer.hover_pos())
            && rect.contains(pos)
        {
            let stroke = Stroke::new(2., appearance::ACCENT);
            paint.rect_stroke(rect, 0., stroke, e::StrokeKind::Inside);
            paint.circle_stroke(pos, 8., stroke);
            paint.text(
                pos + vec2(0., -14.),
                e::Align2::CENTER_BOTTOM,
                "松开插入素材",
                e::FontId::proportional(14.),
                appearance::ACCENT,
            );
            if let Some(payload) =
                response.dnd_release_payload::<assets::personal::placement::LibraryDrag>()
            {
                self.drop_library(&payload, normalized(pos))?;
            }
            return Ok(());
        }
        if self.workspace.hand {
            response.on_hover_cursor(e::CursorIcon::Grab);
            return Ok(());
        }
        if let Some((i, target)) = vector_target
            && block_draft.is_none()
        {
            self.drag = None;
            if let Some(hit) = view.stage.hits().iter().find(|h| h.id == self.doc.object) {
                target.draw(
                    ui,
                    &mut self.doc.scene_mut()["setup"]["objects"][i]["aaVector"],
                    area,
                    rect,
                    hit.transform,
                );
            }
            return Ok(());
        }
        if !self.setup
            && !playing
            && block_draft.is_none()
            && draft.is_none()
            && self.path_editor.is_none()
            && drag_caption(
                ui,
                &response,
                &mut self.doc,
                self.time,
                rect,
                [w, h],
                !pending && view.stage.visible(),
            )
        {
            self.drag = None;
            return Ok(());
        }
        if !ui.input(|i| i.pointer.primary_down())
            || response.drag_started_by(e::PointerButton::Primary)
        {
            self.drag = None;
        }
        if playing || pending || block_draft.is_some() || draft.is_some() {
            return Ok(());
        }
        for hit in view.stage.hits() {
            if self.group.contains(&hit.id)
                || self.edit.locked.contains(&self.doc.object)
                    && self
                        .doc
                        .objs()
                        .iter()
                        .any(|o| o["id"] == hit.id && within(self.doc.objs(), o, &self.doc.object))
            {
                let pts = [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)]
                    .map(|(x, y)| screen(hit.transform.xy(x, y)));
                paint.add(e::Shape::closed_line(pts.to_vec(), Stroke::new(1., LILAC)));
            }
        }
        if let Some(path) = &mut self.path_editor {
            path.draw(ui, rect, area, &mut self.doc, view.stage.hits());
            return Ok(());
        }
        let mut handle = None;
        let origin = ui
            .input(|i| i.pointer.press_origin())
            .or(response.interact_pointer_pos());
        let joint = (self.setup
            && self.edit.record.is_none()
            && !self.edit.grouping
            && self.group.len() > 1
            && !self.doc.objs().iter().any(|o| {
                self.group.contains(st(o, "id"))
                    && self
                        .edit
                        .locked
                        .iter()
                        .any(|id| within(self.doc.objs(), o, id))
            }))
        .then(|| {
            Selection::capture(
                self.doc.objs(),
                &self.group,
                view.stage.hits(),
                rect,
                self.player.safe_area,
            )
        })
        .flatten();
        if let Some(selection) = &joint {
            handle = selection.handles(&paint, origin);
        } else if let Some(hit) = view.stage.hits().iter().find(|h| h.id == self.doc.object) {
            let pts = [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)]
                .map(|(x, y)| screen(hit.transform.xy(x, y)));
            if let Some(i) = self.doc.selected()
                && self.setup
            {
                let o = &self.doc.objs()[i];
                let anchor = screen(
                    hit.parent
                        .mul(crate::render::Aff::local(o))
                        .xy(n(o, "transformOriginX", 0.), n(o, "transformOriginY", 0.)),
                );
                paint.circle_stroke(anchor, 5., Stroke::new(1.5, C::YELLOW));
                if origin.is_some_and(|p| p.distance(anchor) < 8.) && ui.input(|i| i.modifiers.alt)
                {
                    handle = Some(3);
                }
            }
            let top = pts[0].lerp(pts[1], 0.5);
            let rotate = top + (top - screen(hit.transform.xy(0., 0.))).normalized() * 24.;
            paint.line_segment([top, rotate], Stroke::new(1., MINT));
            paint.circle_filled(rotate, 5., LILAC);
            for i in 0..4 {
                paint.line_segment([pts[i], pts[(i + 1) % 4]], Stroke::new(1.5, MINT));
                paint.circle_filled(pts[i], 4., MINT);
                let mid = pts[i].lerp(pts[(i + 1) % 4], 0.5);
                paint.circle_filled(mid, 3.5, MINT);
                if handle.is_none() && origin.is_some_and(|p| p.distance(mid) < 8.) {
                    handle = Some(if i % 2 == 0 { 5 } else { 4 });
                }
            }
            if let Some(pos) = origin
                && handle != Some(3)
            {
                if pos.distance(rotate) < 10. {
                    handle = Some(2)
                } else if pts.iter().any(|p| p.distance(pos) < 10.) {
                    handle = Some(1)
                }
            }
        }
        let objects = self.doc.objs();
        let pass = &self.edit.passthrough;
        let stack = |d: e::Vec2| {
            view.stage.hits().iter().rev().filter(move |hit| {
                let local = hit.transform.inv().xy(d.x, d.y);
                let Some(o) = objects.iter().find(|o| o["id"] == hit.id) else {
                    return false;
                };
                if pass.iter().any(|key| within(objects, o, key)) || !hit.covers(d.x, d.y) {
                    return false;
                }
                if o["shape"] == "ellipse" {
                    local[0] * local[0] + local[1] * local[1] <= 0.25
                } else {
                    local.iter().all(|v| v.abs() <= 0.5)
                }
            })
        };
        let cycle = response.clicked() && ui.input(|i| i.modifiers.alt);
        let mut picked = None;
        let key = response.id.with("pick-stack");
        if (response.secondary_clicked() || cycle)
            && let Some(pos) = response.interact_pointer_pos()
        {
            let mut ids = Vec::new();
            for h in stack(normalized(pos)) {
                let Some(o) = objects.iter().find(|o| o["id"] == h.id) else {
                    continue;
                };
                let id = self
                    .edit
                    .locked
                    .iter()
                    .find(|key| within(objects, o, key))
                    .unwrap_or(&h.id);
                if !ids.contains(id) {
                    ids.push(id.clone())
                }
            }
            if cycle {
                picked = next_hit(&ids, &self.doc.object).cloned();
            } else {
                ui.data_mut(|d| d.insert_temp(key, ids));
            }
        }
        response.context_menu(|ui| {
            let ids = ui
                .data(|d| d.get_temp::<Vec<String>>(key))
                .unwrap_or_default();
            ui.weak(if ids.is_empty() {
                "此处没有可选对象"
            } else {
                "选择重叠对象 · Alt + 单击循环"
            });
            e::ScrollArea::vertical().max_height(320.).show(ui, |ui| {
                for id in ids {
                    let Some(o) = objects.iter().find(|o| o["id"] == id) else {
                        continue;
                    };
                    let name = st(o, "name");
                    let label = if name.is_empty() { &id } else { name };
                    let lock = if self.edit.locked.contains(&id) {
                        "（锁定组）"
                    } else {
                        ""
                    };
                    if ui
                        .selectable_label(self.doc.object == id, format!("{label}{lock}"))
                        .on_hover_text(&id)
                        .clicked()
                    {
                        picked = Some(id);
                        ui.close();
                    }
                }
            });
        });
        if let Some(id) = picked {
            self.doc.object = id;
            self.group.clear();
            self.drag = None;
            self.workspace.request(PanelId::Properties);
            return Ok(());
        }
        if (response.clicked() || response.drag_started_by(e::PointerButton::Primary))
            && let Some(pos) = origin
        {
            let d = normalized(pos);
            if response.clicked() && ui.input(|i| i.modifiers.command) {
                handle = None;
            }
            let hit = if handle.is_some() && joint.is_some() {
                None
            } else if handle.is_some() {
                view.stage.hits().iter().find(|h| h.id == self.doc.object)
            } else {
                stack(d).next()
            };
            let locked = hit
                .and_then(|h| self.doc.objs().iter().find(|o| o["id"] == h.id))
                .and_then(|o| {
                    self.edit
                        .locked
                        .iter()
                        .find(|key| within(self.doc.objs(), o, key))
                });
            if self.motion_capture.armed && response.drag_started_by(e::PointerButton::Primary) {
                if handle.is_none()
                    && locked.is_none()
                    && self.group.len() <= 1
                    && let Some(hit) = hit
                {
                    self.doc.object = hit.id.clone();
                    self.motion_capture.begin(
                        &self.doc,
                        ui.input(|i| i.time),
                        pos,
                        size,
                        hit.parent,
                    );
                    self.motion_capture.update(ui, &paint, &mut self.doc);
                }
                return Ok(());
            }
            if !ui.input(|i| i.modifiers.shift)
                && let Some(key) = locked
            {
                self.doc.object = key.clone();
                self.workspace.request(PanelId::Properties);
                self.drag = None;
                return Ok(());
            }
            if (self.edit.grouping || ui.input(|i| i.modifiers.command))
                && response.clicked()
                && let Some(h) = hit
            {
                if !self.group.remove(&h.id) {
                    self.group.insert(h.id.clone());
                }
                self.workspace.request(PanelId::Layers);
                return Ok(());
            }
            if let Some(selection) = joint
                && (handle.is_some()
                    || hit.is_some_and(|h| {
                        self.doc.objs().iter().any(|o| {
                            o["id"] == h.id
                                && self.group.iter().any(|id| within(self.doc.objs(), o, id))
                        })
                    }))
            {
                if response.clicked() {
                    return Ok(());
                }
                self.drag = Some(Drag::Joint(selection, handle.unwrap_or(0), pos));
            } else {
                self.doc.object = hit.map(|h| h.id.clone()).unwrap_or_default();
                self.workspace.request(PanelId::Properties);
                if let Some(hit) = hit
                    && let Some(i) = self.doc.selected()
                {
                    let pose = self.edit.record.as_ref().map(|r| r.pose(&self.doc, i));
                    let o = pose.as_ref().unwrap_or(&self.doc.objs()[i]);
                    if handle.is_none()
                        && self.setup
                        && self.edit.record.is_none()
                        && let Some(selection) = Selection::capture(
                            self.doc.objs(),
                            &BTreeSet::from([hit.id.clone()]),
                            view.stage.hits(),
                            rect,
                            self.player.safe_area,
                        )
                    {
                        self.drag = Some(Drag::Joint(selection, 0, pos));
                    } else {
                        self.drag = Some(Drag::Single(
                            handle.unwrap_or(0),
                            hit.transform.inv(),
                            n(o, "scaleX", 1.),
                            n(o, "scaleY", 1.),
                            n(o, "rotation", 0.),
                        ));
                    }
                }
            }
        }
        if response.dragged_by(e::PointerButton::Primary)
            && let Some(Drag::Joint(selection, op, start)) = &self.drag
            && let Some(end) = response.interact_pointer_pos()
            && self.setup
            && self.edit.record.is_none()
        {
            selection.apply(
                &mut self.doc,
                *op,
                *start,
                end,
                ui.input(|i| i.modifiers),
                &paint,
            );
        }
        if response.dragged_by(e::PointerButton::Primary)
            && let Some(i) = self.doc.selected()
            && let Some(hit) = view.stage.hits().iter().find(|h| h.id == self.doc.object)
            && let Some(Drag::Single(op, start, sx, sy, rotation)) = self.drag
            && let Some(pos) = response.interact_pointer_pos()
        {
            self.setup = self.edit.record.is_none();
            let d = normalized(pos);
            let inv = hit.parent.inv();
            let mut staged = V::Null;
            if let Some(r) = &self.edit.record {
                staged = r.pose(&self.doc, i);
            }
            let old = staged.clone();
            let o = if self.edit.record.is_some() {
                &mut staged
            } else {
                &mut self.doc.scene_mut()["setup"]["objects"][i]
            };
            match op {
                3 => {
                    let [x, y] = inv.xy(d.x, d.y);
                    let [px, py] = crate::render::Aff::local(o).inv().xy(x, y);
                    crate::render::Aff::move_pivot(o, px, py);
                }
                1 | 4 | 5 => {
                    let [x, y] = start.xy(d.x, d.y);
                    let p = origin.map(normalized).unwrap_or(d);
                    let [x0, y0] = start.xy(p.x, p.y);
                    let pivot_x = n(o, "transformOriginX", 0.) / n(o, "width", 100.).max(1.);
                    let pivot_y = n(o, "transformOriginY", 0.) / n(o, "height", 100.).max(1.);
                    let factor = |pos: f32, initial: f32, pivot: f32| {
                        if (initial - pivot).abs() < 0.001 {
                            1.
                        } else {
                            ((pos - pivot) / (initial - pivot)).max(0.01)
                        }
                    };
                    let a = factor(x, x0, pivot_x);
                    let b = if op == 1 && ui.input(|i| i.modifiers.shift) {
                        a
                    } else {
                        factor(y, y0, pivot_y)
                    };
                    if op != 5 {
                        o["scaleX"] = json!(sx * a);
                    }
                    if op != 4 {
                        o["scaleY"] = json!(sy * b);
                    }
                }
                2 => {
                    if let Some(initial) = origin {
                        let start = normalized(initial);
                        let pivot = crate::render::Aff::local(o)
                            .xy(n(o, "transformOriginX", 0.), n(o, "transformOriginY", 0.));
                        let angle = |p: e::Vec2| {
                            let [x, y] = inv.xy(p.x, p.y);
                            (y - pivot[1]).atan2(x - pivot[0])
                        };
                        let mut r = rotation + angle(d) - angle(start);
                        if ui.input(|i| i.modifiers.shift) {
                            let step = std::f32::consts::PI / 12.;
                            r = (r / step).round() * step;
                        }
                        o["rotation"] = json!(r);
                    }
                }
                _ => {
                    let delta = response.drag_delta() / size;
                    o["x"] = json!(n(o, "x", 0.) + inv.0 * delta.x + inv.1 * delta.y);
                    o["y"] = json!(n(o, "y", 0.) + inv.3 * delta.x + inv.4 * delta.y);
                }
            }
            if let Some(r) = &self.edit.record {
                r.transform(&mut self.doc, &old, &staged)?;
            }
        }
        if response.drag_stopped() {
            self.drag = None;
        }
        Ok(())
    }
}

// Capture only a drag originating on the active caption. A feedback render may
// become pending during the drag; keep the original anchor until release.
fn drag_caption(
    ui: &Ui,
    response: &e::Response,
    doc: &mut Document,
    time: f32,
    rect: Rect,
    pixels: [u32; 2],
    ready: bool,
) -> bool {
    type Grab = (usize, Pos2, f32, f32);
    let id = response
        .id
        .with(("caption-drag", doc.ep, doc.sc, time.to_bits()));
    if !response.dragged_by(e::PointerButton::Primary) {
        ui.data_mut(|m| m.remove::<Grab>(id));
        return false;
    }
    if response.drag_started_by(e::PointerButton::Primary)
        && ready
        && let Some(start) = ui.input(|i| i.pointer.press_origin())
    {
        let mut local = time;
        for (idx, b) in arr(doc.scene(), "script").iter().enumerate() {
            if local >= duration(b) {
                local -= duration(b);
                continue;
            }
            let style = subtitles::resolve(&doc.p, doc.scene(), b, 3);
            if style["enabled"] == false {
                break;
            }
            let data = speech_timing(doc.root(), b);
            let (text, _) = subtitles::sample(b, data.as_deref().unwrap_or(&V::Null), local);
            if text.is_empty() {
                break;
            }
            let (layout, dw, dh, y) = subtitles::layout(&style, &text, pixels[0], pixels[1]);
            let center = rect.min + rect.size() * vec2(0.5 + n(&layout, "_center", 0.), 0.5 + y);
            let bounds = Rect::from_center_size(
                center,
                rect.size() * vec2(n(&layout, "width", 1.) / dw, n(&layout, "height", 1.) / dh),
            );
            if bounds.contains(start) {
                ui.data_mut(|m| {
                    m.insert_temp(
                        id,
                        (
                            idx,
                            start,
                            n(&style, "offsetX", 0.),
                            n(&style, "offsetY", 0.),
                        ),
                    )
                });
            }
            break;
        }
    }
    let Some((idx, start, x, y)) = ui.data(|m| m.get_temp::<Grab>(id)) else {
        return false;
    };
    if let Some(pos) = response.interact_pointer_pos()
        && idx < arr(doc.scene(), "script").len()
    {
        let delta = (pos - start) / rect.size() * 100.;
        let patch = &mut doc.scene_mut()["script"][idx]["aaSubtitles"];
        patch["offsetX"] = json!((x + delta.x).clamp(-100., 100.));
        patch["offsetY"] = json!((y + delta.y).clamp(-100., 100.));
        doc.block = idx;
        ui.ctx().set_cursor_icon(e::CursorIcon::Grabbing);
        ui.ctx().request_repaint();
    }
    true
}

#[test]
fn drag_only_the_visible_caption() -> anyhow::Result<()> {
    let mut doc = Document::open(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/stage.aaproj"),
    )?;
    doc.scene_mut()["script"] = json!([{"type":"action","duration":100},{"type":"dialogue","text":"拖动这句话","aaSubtitles":{"anchor":"mc","color":"#00ffaa"}}]);
    let ctx = e::Context::default();
    let area = Rect::from_min_size(Pos2::ZERO, vec2(800., 450.));
    let start = area.center();
    let end = start + vec2(80., -45.);
    let button = |pos, pressed| e::Event::PointerButton {
        pos,
        button: e::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    for events in [
        vec![],
        vec![e::Event::PointerMoved(start), button(start, true)],
        vec![e::Event::PointerMoved(end)],
        vec![button(end, false)],
    ] {
        let input = e::RawInput {
            screen_rect: Some(area),
            events,
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            let response =
                ui.interact(area, e::Id::unique("caption-test"), Sense::click_and_drag());
            drag_caption(ui, &response, &mut doc, 500., area, [1280, 720], true);
        });
    }
    let patch = &doc.scene()["script"][1]["aaSubtitles"];
    assert_eq!(n(patch, "offsetX", 0.), 10.);
    assert_eq!(n(patch, "offsetY", 0.), -10.);
    assert_eq!(patch["color"], "#00ffaa");
    assert_eq!(doc.block, 1);
    assert!(doc.scene()["script"][0]["aaSubtitles"].is_null());
    Ok(())
}

fn next_hit<'a>(ids: &'a [String], current: &str) -> Option<&'a String> {
    let index = ids.iter().position(|id| id == current).map_or(0, |i| i + 1);
    ids.get(index).or_else(|| ids.first())
}
#[test]
fn cycle_hit_stack() {
    let ids = ["top".to_string(), "bottom".to_string()];
    assert!(next_hit(&[], "x").is_none());
    assert_eq!(next_hit(&ids, "x"), Some(&ids[0]));
    assert_eq!(next_hit(&ids, "top"), Some(&ids[1]));
    assert_eq!(next_hit(&ids, "bottom"), Some(&ids[0]));
}
