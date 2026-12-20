use super::*;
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
                    ui.separator();
                    ui.add(e::Label::new(R::new("操作提示").small().weak()).sense(Sense::hover()))
                        .on_hover_text(
                            "滚轮缩放 · 中键平移 · Alt 拖中心 · Shift 等比缩放或 15° 吸附",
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
        let res = &self.doc.p["meta"]["resolution"];
        let aspect = (n(res, "w", 1920.) / n(res, "h", 1080.).max(1.)).clamp(0.2, 5.);
        let w = (1280. * aspect.min(1.)) as u32;
        let h = (w as f32 / aspect) as u32;
        if self
            .view
            .as_ref()
            .is_none_or(|v| v.gpu.target.height() != h || v.gpu.target.width() != w)
        {
            if let Some(old) = self.view.take() {
                state.renderer.write().free_texture(&old.id)
            }
            let gpu = Renderer::new(state.device.clone(), state.queue.clone(), w, h);
            let id = state.renderer.write().register_native_texture(
                &state.device,
                &gpu.target.create_view(&Default::default()),
                wgpu::FilterMode::Linear,
            );
            self.view = Some(View {
                gpu,
                id,
                preview: None,
                node_image: None,
                revision: String::new(),
                feedback: false,
            });
            self.render_key.clear();
        }
        let view = self.view.as_mut().unwrap();
        let s = self.doc.scene();
        let draft = nodes::Preview::take(ui);
        let revision = format!(
            "{}-{}-{}-{}-{}-{:?}",
            version(s),
            version(&self.doc.p["assets"]),
            version(&self.doc.p["meta"]),
            version(&self.doc.p["expressions"]),
            version(&self.doc.p["backgrounds"]),
            draft.as_ref().map(nodes::Preview::key)
        );
        let changed = view.revision != revision;
        if changed || self.render_key.is_empty() {
            view.feedback = [
                s,
                &self.doc.p["assets"],
                &self.doc.p["expressions"],
                &self.doc.p["backgrounds"],
            ]
            .iter()
            .any(|v| {
                let mut found = false;
                let _ = crate::effects::visit(v, &mut |q| {
                    if q["api"] == 3
                        && crate::effects::snapshot()
                            .resolve(q)
                            .is_ok_and(|fx| fx.graph.plan(&q["nodes"]).is_ok_and(|g| g.feedback))
                    {
                        found = true;
                    }
                    Ok(())
                });
                found
            });
        }
        let playing = self.playing.is_some();
        let key = format!(
            "{:?}-{revision}-{}-{}-{playing}",
            self.path_editor, self.time, self.setup
        );
        let background = draft.is_some() || view.feedback;
        let async_display =
            draft.is_some() || (!self.setup && self.path_editor.is_none() && view.feedback);
        if draft.is_none() {
            view.node_image = None;
        }
        if !background {
            view.preview = None;
        }
        let mut status = view
            .preview
            .as_mut()
            .map(|w| w.poll(&mut view.gpu))
            .unwrap_or_default();
        if view.preview.as_ref().is_some_and(|w| w.published) {
            ui.ctx().request_repaint();
        }
        let waiting = playing
            && async_display
            && !changed
            && view.preview.as_ref().is_some_and(|w| w.pending);
        if key != self.render_key && !waiting {
            if background {
                if view.preview.is_none() {
                    view.preview = Some(Worker::new(
                        &view.gpu,
                        format!("{:?}", state.adapter.get_info()),
                    )?);
                }
                let worker = view.preview.as_mut().unwrap();
                worker.request(
                    &revision,
                    || Scene {
                        root: self.doc.root().to_owned(),
                        project: ["meta", "assets", "expressions", "backgrounds"]
                            .into_iter()
                            .map(|k| (k.to_owned(), self.doc.p[k].clone()))
                            .collect::<serde_json::Map<_, _>>()
                            .into(),
                        scene: draft.as_ref().map_or_else(|| s.clone(), |d| d.scene(s)),
                        key: revision.clone(),
                        draft: draft.is_some(),
                        feedback: view.feedback,
                    },
                    async_display.then_some(self.time),
                    playing,
                );
                status = worker.status();
            }
            if !async_display {
                // egui samples this exact texture on the same device and queue.
                let start = Instant::now();
                if let Some(path) = &self.path_editor {
                    let mut f = evaluate(self.doc.root(), &self.doc.p, s, self.time, true);
                    path.preview(&self.doc, &mut f);
                    view.gpu.draw(self.doc.root(), &self.doc.p, &f);
                } else {
                    view.gpu
                        .draw_scene(self.doc.root(), &self.doc.p, s, self.time, self.setup);
                }
                if self.smoke && std::env::var("ANIMATION_AGENT_SMOKE").as_deref() == Ok("canvas") {
                    eprintln!("canvas {w}x{h} total_us={}", start.elapsed().as_micros());
                }
            }
            view.revision = revision;
            self.render_key = key;
        }
        let pending = view.preview.as_ref().is_some_and(|w| w.pending);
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
        let width = (area.width() - 36.)
            .min((area.height() - 36.) * aspect)
            .max(1.)
            * self.zoom;
        let size = vec2(width, width / aspect);
        let rect = Rect::from_center_size(area.center() + self.pan, size);
        let screen = |xy: [f32; 2]| rect.min + size * vec2(xy[0], xy[1]);
        if !pending
            && view.gpu.warning.is_empty()
            && (!async_display || view.preview.as_ref().is_some_and(|w| w.published))
        {
            self.timings.preview();
        }
        paint.image(
            view.id,
            rect,
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            C::WHITE,
        );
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
            for margin in [0.05, 0.1] {
                let guides = Rect::from_min_max(rect.min + size * margin, rect.max - size * margin);
                paint.rect_stroke(
                    guides,
                    0.,
                    Stroke::new(1., C::WHITE.gamma_multiply(0.65)),
                    e::StrokeKind::Inside,
                );
            }
        }
        if !view.gpu.warning.is_empty() {
            paint.text(
                area.left_bottom() + vec2(6., -5.),
                e::Align2::LEFT_BOTTOM,
                &view.gpu.warning,
                e::FontId::proportional(13.),
                C::LIGHT_RED,
            );
        }
        let label = if view.preview.as_ref().is_some_and(|w| w.quick) {
            "草稿快览 · 暂未叠加历史"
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
        if self.workspace.hand {
            response.on_hover_cursor(e::CursorIcon::Grab);
            return Ok(());
        }
        if playing || pending || draft.is_some() {
            return Ok(());
        }
        for hit in &view.gpu.hits {
            if self.group.contains(&hit.id) {
                let pts = [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)]
                    .map(|(x, y)| screen(hit.transform.xy(x, y)));
                paint.add(e::Shape::closed_line(pts.to_vec(), Stroke::new(1., LILAC)));
            }
        }
        if let Some(path) = &mut self.path_editor {
            path.draw(ui, rect, area, &mut self.doc);
            return Ok(());
        }
        let mut handle = None;
        let origin = ui
            .input(|i| i.pointer.press_origin())
            .or(response.interact_pointer_pos());
        if let Some(hit) = view.gpu.hits.iter().find(|h| h.id == self.doc.object) {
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
            }
            if let Some(pos) = origin {
                if pos.distance(rotate) < 10. {
                    handle = Some(2)
                } else if pts.iter().any(|p| p.distance(pos) < 10.) {
                    handle = Some(1)
                }
            }
        }
        if (response.clicked() || response.drag_started_by(e::PointerButton::Primary))
            && let Some(pos) = origin
        {
            let d = (pos - rect.min) / size;
            let hit = if handle.is_some() {
                view.gpu.hits.iter().find(|h| h.id == self.doc.object)
            } else {
                view.gpu.hits.iter().rev().find(|hit| {
                    let local = hit.transform.inv().xy(d.x, d.y);
                    let Some(o) = self.doc.objs().iter().find(|o| o["id"] == hit.id) else {
                        return false;
                    };
                    if o["shape"] == "ellipse" {
                        local[0] * local[0] + local[1] * local[1] <= 0.25
                    } else {
                        local.iter().all(|v| v.abs() <= 0.5)
                    }
                })
            };
            if ui.input(|i| i.modifiers.command)
                && response.clicked()
                && let Some(h) = hit
            {
                if !self.group.remove(&h.id) {
                    self.group.insert(h.id.clone());
                }
                self.workspace.request(PanelId::Layers);
                return Ok(());
            }
            self.doc.object = hit.map(|h| h.id.clone()).unwrap_or_default();
            self.workspace.request(PanelId::Properties);
            if let Some(hit) = hit
                && let Some(i) = self.doc.selected()
            {
                let o = &self.doc.objs()[i];
                self.drag = Some((
                    handle.unwrap_or(0),
                    hit.transform.inv(),
                    n(o, "scaleX", 1.),
                    n(o, "scaleY", 1.),
                    n(o, "rotation", 0.),
                ));
            }
        }
        if response.dragged_by(e::PointerButton::Primary)
            && let Some(i) = self.doc.selected()
            && let Some(hit) = view.gpu.hits.iter().find(|h| h.id == self.doc.object)
            && let Some((op, start, sx, sy, rotation)) = self.drag
            && let Some(pos) = response.interact_pointer_pos()
        {
            self.setup = true;
            let d = (pos - rect.min) / size;
            let inv = hit.parent.inv();
            let o = &mut self.doc.scene_mut()["setup"]["objects"][i];
            match op {
                3 => {
                    let [x, y] = inv.xy(d.x, d.y);
                    let [px, py] = crate::render::Aff::local(o).inv().xy(x, y);
                    crate::render::Aff::move_pivot(o, px, py);
                }
                1 => {
                    let [x, y] = start.xy(d.x, d.y);
                    let p = origin.map(|p| (p - rect.min) / size).unwrap_or(d);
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
                    let b = if ui.input(|i| i.modifiers.shift) {
                        a
                    } else {
                        factor(y, y0, pivot_y)
                    };
                    o["scaleX"] = json!(sx * a);
                    o["scaleY"] = json!(sy * b);
                }
                2 => {
                    if let Some(initial) = origin {
                        let start = (initial - rect.min) / size;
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
        }
        if response.drag_stopped() {
            self.drag = None;
        }
        Ok(())
    }
}
