use super::*;
impl Studio {
    pub(super) fn project(&mut self, ui: &mut Ui) -> Result<()> {
        if ui.button("＋ 新增分集").clicked() {
            let idx = arr(&self.doc.p, "episodes").len();
            push(&mut self.doc.p, "episodes", episode(&uid(), idx + 1));
            self.doc.select(idx, 0);
            self.doc.add_scene(false);
            self.stop();
            self.reset();
        }
        let mut choose = None;
        for (i, ep) in arr(&self.doc.p, "episodes").iter().enumerate() {
            ui.push_id(i, |ui| {
                if ui
                    .selectable_label(self.doc.ep == i, R::new(st(ep, "name")).strong())
                    .clicked()
                {
                    choose = Some((i, 0))
                }
                for (j, s) in arr(ep, "scenes").iter().enumerate() {
                    ui.push_id(j, |ui| {
                        ui.horizontal(|ui| {
                            let key = st(s, "id");
                            let mut flag = self.targets.contains(key);
                            if ui
                                .checkbox(&mut flag, "")
                                .on_hover_text("加入 Agent 批次")
                                .changed()
                            {
                                if flag {
                                    self.targets.insert(key.into());
                                } else {
                                    self.targets.remove(key);
                                }
                            }
                            if ui
                                .selectable_label(
                                    self.doc.ep == i && self.doc.sc == j,
                                    format!("{:02}  {}", j + 1, st(s, "title")),
                                )
                                .clicked()
                            {
                                choose = Some((i, j))
                            }
                        })
                    });
                }
            });
        }
        if let Some((i, j)) = choose {
            self.stop();
            self.doc.select(i, j);
            self.reset();
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if ui.button("＋ 场景").clicked() {
                self.stop();
                self.doc.add_scene(false);
                self.reset();
            }
            if !self.doc.scene().is_null() && ui.button("复制场景").clicked() {
                self.stop();
                self.doc.add_scene(true);
                self.reset();
            }
        });
        let e = self.doc.ep;
        let i = self.doc.sc;
        if !self.doc.p["episodes"][e].is_null() {
            let ep = &mut self.doc.p["episodes"][e];
            ui.label("分集名称");
            let mut name = st(ep, "name").to_string();
            if ui.text_edit_singleline(&mut name).changed() {
                ep["name"] = json!(name)
            }
            if !ep["scenes"][i].is_null() {
                let s = &mut ep["scenes"][i];
                let mut name = st(s, "title").to_string();
                ui.label("场景名称");
                if ui.text_edit_singleline(&mut name).changed() {
                    s["title"] = json!(name)
                }
                let scenes = ep["scenes"].as_array_mut().unwrap();
                ui.horizontal(|ui| {
                    if ui.button("上移").clicked() && i > 0 {
                        scenes.swap(i, i - 1);
                        self.doc.sc = i - 1;
                    }
                    if ui.button("下移").clicked() && i + 1 < scenes.len() {
                        scenes.swap(i, i + 1);
                        self.doc.sc = i + 1;
                    }
                    if ui.button("删除").clicked() {
                        self.confirm = true;
                    }
                });
                if self.confirm {
                    ui.colored_label(C::LIGHT_RED, "删除当前场景及其剧本？");
                    ui.horizontal(|ui| {
                        if ui.button("确认").clicked() {
                            self.targets.remove(st(&scenes[i], "id"));
                            scenes.remove(i);
                            self.doc.sc = i.saturating_sub(1);
                            self.doc.block = 0;
                            self.doc.object.clear();
                            self.confirm = false;
                        }
                        if ui.button("取消").clicked() {
                            self.confirm = false;
                        }
                    });
                }
            }
        }
        Ok(())
    }
    pub(super) fn layers(&mut self, ui: &mut Ui) -> Result<()> {
        use transport::{Icon, icon};
        let ids: BTreeSet<_> = self
            .doc
            .objs()
            .iter()
            .map(|object| st(object, "id"))
            .collect();
        self.group.retain(|id| ids.contains(id.as_str()));
        ui.horizontal(|ui| {
            ui.weak(format!("{} 个图层", self.doc.objs().len()));
            ui.with_layout(e::Layout::right_to_left(e::Align::Center), |ui| {
                ui.menu_button("＋", |ui| {
                    for (kind, name) in [
                        ("text", "文字"),
                        ("prop", "色块"),
                        ("mask", "遮罩"),
                        ("symbol", "元件"),
                        ("light", "灯光"),
                        ("screen_effect", "转场"),
                    ] {
                        if ui.button(name).clicked() {
                            let mut object = self.doc.make(kind, name);
                            if kind == "prop" {
                                object["color"] = json!("#63dabb");
                            }
                            if kind == "text" {
                                object["content"] = json!("输入文字");
                            }
                            self.doc.insert(object);
                            self.layer_filter.clear();
                            self.setup = true;
                            self.workspace.request(PanelId::Properties);
                            self.inspector_hidden = false;
                            ui.close();
                        }
                    }
                })
                .response
                .on_hover_text("新建图层");
                if icon(ui, Icon::Camera, "镜头与视频设置", false, false).clicked() {
                    self.doc.object.clear();
                    self.workspace.request(PanelId::Properties);
                    self.inspector_hidden = false;
                }
            });
        });
        ui.add(
            e::TextEdit::singleline(&mut self.layer_filter)
                .hint_text("搜索图层")
                .desired_width(f32::INFINITY),
        );
        if !self.group.is_empty() {
            self.layer_selection_tools(ui)?;
        }
        ui.separator();
        let query = self.layer_filter.trim().to_lowercase();
        let rows = layer_rows(self.doc.objs());
        let matches = matching_layers(self.doc.objs(), &rows, &query);
        e::ScrollArea::vertical().id_salt("scene-layers").show(ui, |ui| {
            if rows.is_empty() {
                ui.weak("本场暂无图层");
            } else if !matches.iter().any(|&matched| matched) {
                ui.weak("没有匹配的图层");
            }
            ui.spacing_mut().item_spacing = vec2(3., 2.);
            let mut folded = None;
            for ((index, depth, branch), matched) in rows.into_iter().zip(matches) {
                if !matched || folded.is_some_and(|parent| depth > parent) { continue; }
                folded = None;
                let object = &self.doc.objs()[index];
                let name = st(object, "name").to_owned();
                let id = st(object, "id").to_owned();
                let visible = object["visible"] != false;
                ui.push_id(&id, |ui| {
                    let selected = self.doc.object == id;
                    e::Frame::new().corner_radius(5.).fill(if selected { ui.visuals().selection.bg_fill } else { C::TRANSPARENT }).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.add_space(depth.min(5) as f32 * 8.);
                            let fold_id = ui.scope_id().with("fold");
                            let mut closed = ui.data(|data| data.get_temp::<bool>(fold_id).unwrap_or_default());
                            if branch && query.is_empty() {
                                if icon(ui, Icon::Chevron(closed), if closed { "展开组" } else { "折叠组" }, false, false).clicked() {
                                    closed = !closed;
                                    ui.data_mut(|data| data.insert_temp(fold_id, closed));
                                }
                                if closed { folded = Some(depth); }
                            } else {
                                ui.add_space(24.);
                            }
                            ui.with_layout(e::Layout::right_to_left(e::Align::Center), |ui| {
                                let (eye, hint) = if visible { (Icon::Eye, "隐藏图层") } else { (Icon::EyeOff, "显示图层") };
                                if icon(ui, eye, hint, false, false).clicked() {
                                    self.doc.scene_mut()["setup"]["objects"][index]["visible"] = json!(!visible);
                                }
                                let checked = self.group.contains(&id);
                                if icon(ui, Icon::CheckBox(checked), if checked { "取消勾选" } else { "勾选图层" }, checked, false).clicked() {
                                    if checked { self.group.remove(&id); } else { self.group.insert(id.clone()); }
                                }
                                ui.with_layout(e::Layout::left_to_right(e::Align::Center), |ui| {
                                    let label = if visible { R::new(&name) } else { R::new(&name).weak() };
                                    if ui.add(e::Label::new(label).truncate().sense(Sense::click())).on_hover_text(&name).clicked() {
                                        self.doc.object = id.clone();
                                        self.workspace.request(PanelId::Properties);
                                        self.inspector_hidden = false;
                                    }
                                });
                            });
                        });
                    });
                });
            }
        });
        Ok(())
    }

    fn layer_selection_tools(&mut self, ui: &mut Ui) -> Result<()> {
        use transport::{Icon, icon};
        ui.horizontal(|ui| -> Result<()> {
            ui.weak(format!("已勾选 {} 层", self.group.len()));
            ui.with_layout(
                e::Layout::right_to_left(e::Align::Center),
                |ui| -> Result<()> {
                    if icon(ui, Icon::Clear, "清空勾选", false, false).clicked() {
                        self.group.clear();
                    }
                    let grouped = ui
                        .add_enabled_ui(self.group.len() > 1, |ui| {
                            icon(ui, Icon::Group, "组合勾选图层", false, false)
                        })
                        .inner;
                    if grouped.clicked() {
                        self.doc
                            .group(&self.group.iter().cloned().collect::<Vec<_>>())?;
                        self.group.clear();
                    }
                    Ok(())
                },
            )
            .inner
        })
        .inner?;
        if self.group.len() > 1 {
            for (axis, labels) in [
                ["左对齐", "水平居中", "右对齐", "水平分布"],
                ["顶对齐", "垂直居中", "底对齐", "垂直分布"],
            ]
            .into_iter()
            .enumerate()
            {
                ui.horizontal(|ui| -> Result<()> {
                    for (mode, label) in labels.into_iter().enumerate() {
                        if icon(ui, Icon::Align(axis, mode), label, false, false).clicked() {
                            crate::workbench::arrange(&mut self.doc, &self.group, axis, mode)?;
                            self.setup = true;
                        }
                    }
                    Ok(())
                })
                .inner?;
            }
        }
        Ok(())
    }
}

fn matching_layers(objects: &[V], rows: &[(usize, usize, bool)], query: &str) -> Vec<bool> {
    if query.is_empty() {
        return vec![true; rows.len()];
    }
    let mut matching = vec![false; rows.len()];
    let mut ancestors = Vec::new();
    for (row, &(index, depth, _)) in rows.iter().enumerate() {
        ancestors.truncate(depth);
        if st(&objects[index], "name").to_lowercase().contains(query) {
            matching[row] = true;
            for &ancestor in &ancestors {
                matching[ancestor] = true;
            }
        }
        ancestors.push(row);
    }
    matching
}

fn layer_rows(objects: &[V]) -> Vec<(usize, usize, bool)> {
    use std::collections::{HashMap, HashSet};
    let ids: HashSet<_> = objects.iter().map(|o| st(o, "id")).collect();
    let mut children: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut order: Vec<_> = (0..objects.len()).collect();
    order.sort_by(|&a, &b| n(&objects[b], "zIndex", 0.).total_cmp(&n(&objects[a], "zIndex", 0.)));
    for &i in &order {
        let p = st(&objects[i], "parentId");
        children
            .entry(if ids.contains(p) { p } else { "" })
            .or_default()
            .push(i);
    }
    // Visit disconnected cycles last so malformed projects remain editable.
    let mut stack: Vec<_> = order.into_iter().rev().map(|i| (i, 0)).collect();
    stack.extend(
        children
            .remove("")
            .unwrap_or_default()
            .into_iter()
            .rev()
            .map(|i| (i, 0)),
    );
    let mut seen = HashSet::new();
    let mut rows = vec![];
    while let Some((i, depth)) = stack.pop() {
        if !seen.insert(i) {
            continue;
        }
        let list = children.remove(st(&objects[i], "id")).unwrap_or_default();
        rows.push((i, depth, !list.is_empty()));
        stack.extend(list.into_iter().rev().map(|j| (j, depth + 1)));
    }
    rows
}
#[test]
fn layer_order_with_orphans_and_cycles() {
    let list = json!([{"id":"a"},{"id":"b","parentId":"a"},{"id":"c","parentId":"a","zIndex":7},{"id":"d","parentId":"missing"},{"id":"e","parentId":"e"}]);
    assert_eq!(
        layer_rows(list.as_array().unwrap()),
        vec![
            (0, 0, true),
            (2, 1, false),
            (1, 1, false),
            (3, 0, false),
            (4, 0, true)
        ]
    );
}
