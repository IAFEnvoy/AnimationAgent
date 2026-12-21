use super::*;

mod files;
mod project_ui;
mod render_chain;

impl Studio {
    pub(super) fn project(&mut self, ui: &mut Ui) -> Result<()> {
        project_ui::show(self, ui)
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
        let chain_window = ui.make_persistent_id("scene-render-chain");
        let layer_scope = ui.make_persistent_id((&self.doc.path, st(self.doc.scene(), "id")));
        let focus_key = layer_scope.with("locate-layer");
        ui.horizontal(|ui| {
            ui.weak(format!("{} 个图层", self.doc.objs().len()));
            if ui.small_button("渲染链").clicked() {
                ui.data_mut(|data| data.insert_temp(chain_window, true));
            }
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
        let focus = render_chain::show(self, ui, chain_window)
            .or_else(|| ui.data_mut(|data| data.remove_temp::<String>(focus_key)))
            .filter(|id| self.doc.objs().iter().any(|o| o["id"] == id.as_str()));
        if let Some(id) = &focus {
            self.layer_filter.clear();
            self.inspect_layer(id.clone());
        }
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
        let reveal = focus
            .as_ref()
            .map(|id| locate_path(self.doc.objs(), &rows, id))
            .unwrap_or_default();
        let mut locate = None;
        let mut visibility_changed = false;
        let mask_links = if self.doc.objs().iter().any(|o| o["type"] == "mask") {
            let frame = evaluate(
                self.doc.root(),
                &self.doc.p,
                self.doc.scene(),
                self.time,
                self.setup,
            );
            render_chain::layer_masks(&frame.objects)
                .into_iter()
                .map(|(id, masks)| {
                    let links = masks
                        .into_iter()
                        .map(|o| {
                            let id = st(o, "id").to_owned();
                            let label = st(o, "name");
                            (
                                if label.is_empty() {
                                    id.clone()
                                } else {
                                    label.to_owned()
                                },
                                id,
                            )
                        })
                        .collect::<Vec<_>>();
                    (id.to_owned(), links)
                })
                .collect::<std::collections::HashMap<_, _>>()
        } else {
            Default::default()
        };
        e::ScrollArea::vertical()
            .id_salt("scene-layers")
            .show(ui, |ui| {
                if rows.is_empty() {
                    ui.weak("本场暂无图层");
                } else if !matches.iter().any(|&matched| matched) {
                    ui.weak("没有匹配的图层");
                }
                ui.spacing_mut().item_spacing = vec2(3., 2.);
                let mut folded = None;
                for ((index, depth, branch), matched) in rows.into_iter().zip(matches) {
                    if !matched || folded.is_some_and(|parent| depth > parent) {
                        continue;
                    }
                    folded = None;
                    let object = &self.doc.objs()[index];
                    let name = layer_title(object).to_owned();
                    let id = st(object, "id").to_owned();
                    let visible = object["visible"] != false;
                    let row = ui
                        .push_id(&id, |ui| {
                            let selected = self.doc.object == id;
                            e::Frame::new()
                                .corner_radius(5.)
                                .fill(if selected {
                                    ui.visuals().selection.bg_fill
                                } else {
                                    C::TRANSPARENT
                                })
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.add_space(depth.min(5) as f32 * 8.);
                                        let fold_id = layer_scope.with(("fold", &id));
                                        let mut closed = ui.data(|data| {
                                            data.get_temp::<bool>(fold_id).unwrap_or_default()
                                        });
                                        if branch && query.is_empty() {
                                            if reveal.contains(&index) && closed {
                                                closed = false;
                                                ui.data_mut(|data| {
                                                    data.insert_temp(fold_id, false)
                                                });
                                            }
                                            if icon(
                                                ui,
                                                Icon::Chevron(closed),
                                                if closed { "展开组" } else { "折叠组" },
                                                false,
                                                false,
                                            )
                                            .clicked()
                                            {
                                                closed = !closed;
                                                ui.data_mut(|data| {
                                                    data.insert_temp(fold_id, closed)
                                                });
                                            }
                                            if closed {
                                                folded = Some(depth);
                                            }
                                        } else {
                                            ui.add_space(24.);
                                        }
                                        ui.with_layout(
                                            e::Layout::right_to_left(e::Align::Center),
                                            |ui| {
                                                let (eye, hint) = if visible {
                                                    (Icon::Eye, "隐藏图层")
                                                } else {
                                                    (Icon::EyeOff, "显示图层")
                                                };
                                                if icon(ui, eye, hint, false, false).clicked() {
                                                    self.doc.scene_mut()["setup"]["objects"]
                                                        [index]["visible"] = json!(!visible);
                                                    visibility_changed = true;
                                                }
                                                let checked = self.group.contains(&id);
                                                if icon(
                                                    ui,
                                                    Icon::CheckBox(checked),
                                                    if checked {
                                                        "取消勾选"
                                                    } else {
                                                        "勾选图层"
                                                    },
                                                    checked,
                                                    false,
                                                )
                                                .clicked()
                                                {
                                                    if checked {
                                                        self.group.remove(&id);
                                                    } else {
                                                        self.group.insert(id.clone());
                                                    }
                                                }
                                                if let Some(masks) = mask_links.get(&id) {
                                                    ui.menu_button(
                                                        format!("罩 {}", masks.len()),
                                                        |ui| {
                                                            for (name, mask) in masks {
                                                                if ui
                                                                    .button(format!("定位：{name}"))
                                                                    .clicked()
                                                                {
                                                                    locate = Some(mask.clone());
                                                                    ui.close();
                                                                }
                                                            }
                                                        },
                                                    )
                                                    .response
                                                    .on_hover_text(
                                                        "此层受遮罩裁切；点击查看并定位遮罩",
                                                    );
                                                }
                                                ui.with_layout(
                                                    e::Layout::left_to_right(e::Align::Center),
                                                    |ui| {
                                                        let label = if visible {
                                                            R::new(&name)
                                                        } else {
                                                            R::new(&name).weak()
                                                        };
                                                        if ui
                                                            .add(
                                                                e::Label::new(label)
                                                                    .truncate()
                                                                    .sense(Sense::click()),
                                                            )
                                                            .on_hover_text(&name)
                                                            .clicked()
                                                        {
                                                            self.inspect_layer(id.clone());
                                                        }
                                                    },
                                                );
                                            },
                                        );
                                    });
                                })
                                .response
                        })
                        .inner;
                    if focus.as_deref() == Some(id.as_str()) {
                        row.scroll_to_me(Some(e::Align::Center));
                    }
                }
            });
        if visibility_changed {
            self.invalidate_stage();
        }
        if let Some(id) = locate {
            ui.data_mut(|data| data.insert_temp(focus_key, id));
            ui.ctx().request_repaint();
        }
        Ok(())
    }

    fn inspect_layer(&mut self, id: String) {
        self.doc.object = id;
        self.workspace.request(PanelId::Properties);
        self.inspector_hidden = false;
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

// Use the displayed tree, including its deterministic orphan/cycle fallback.
fn locate_path(objects: &[V], rows: &[(usize, usize, bool)], id: &str) -> Vec<usize> {
    let mut parents = Vec::new();
    for &(index, depth, _) in rows {
        parents.truncate(depth);
        if st(&objects[index], "id") == id {
            return parents;
        }
        parents.push(index);
    }
    Vec::new()
}

pub(super) fn layer_title(o: &V) -> &str {
    ["name", "alias", "id", "type"]
        .into_iter()
        .map(|k| st(o, k).trim())
        .find(|v| !v.is_empty())
        .unwrap_or("未命名图层")
}
#[test]
fn unnamed_layers_can_be_found_by_their_displayed_id() {
    let objects = [json!({"name":"  ","id":"Prop_1"})];
    assert_eq!(layer_title(&objects[0]), "Prop_1");
    assert_eq!(
        matching_layers(&objects, &[(0, 0, false)], "prop_1"),
        [true]
    );
}
fn matching_layers(objects: &[V], rows: &[(usize, usize, bool)], query: &str) -> Vec<bool> {
    if query.is_empty() {
        return vec![true; rows.len()];
    }
    let mut matching = vec![false; rows.len()];
    let mut ancestors = Vec::new();
    for (row, &(index, depth, _)) in rows.iter().enumerate() {
        ancestors.truncate(depth);
        if layer_title(&objects[index]).to_lowercase().contains(query) {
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

#[test]
fn mask_locator_reveals_only_its_ancestor_path() {
    let list = json!([{"id":"g"},{"id":"nested","parentId":"g"},{"id":"mask","parentId":"nested"},{"id":"other"}]);
    let objects = list.as_array().unwrap();
    let rows = layer_rows(objects);
    assert_eq!(locate_path(objects, &rows, "mask"), [0, 1]);
    assert!(locate_path(objects, &rows, "other").is_empty());
}
