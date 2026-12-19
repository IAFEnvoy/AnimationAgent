use super::*;
impl Studio {
    pub(super) fn top(&mut self, ui: &mut Ui) -> Result<()> {
        ui.horizontal_centered(|ui| -> Result<()> {
            ui.label(R::new("AnimationAgent").size(19.).strong().color(MINT));
            ui.separator();
            let dirty = self.doc.dirty();
            if ui.button("新建").clicked()
                && let Some(p) = save_dialog().set_file_name("新工程.aaproj").save_file()
            {
                self.open(&p, true)?;
            }
            if ui.button("打开").clicked()
                && let Some(p) = anime_dialog().pick_file()
            {
                self.open(&p, false)?;
            }
            self.plugin_menu(ui)?;
            if self.doc.p.is_null() {
                return Ok(());
            }
            if ui.button(if dirty { "保存 *" } else { "保存" }).clicked() {
                self.doc.convert()?;
                self.doc.save()?;
                self.status = format!("已保存 {}", self.doc.path.display());
            }
            if ui
                .button("另存")
                .on_hover_text("保存工程副本并重新计算相对路径，素材保留在原位")
                .clicked()
                && let Some(path) = save_dialog()
                    .set_directory(self.doc.path.parent().unwrap())
                    .set_file_name("副本.aaproj")
                    .save_file()
            {
                self.doc.save_copy(&path)?;
                self.status = "已切换到副本".into();
            }
            if ui
                .button("导出旧版")
                .on_hover_text("导出 .anime 和相对路径素材，不切换当前工程")
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("旧版兼容工程", &["anime"])
                    .set_file_name("兼容副本.anime")
                    .save_file()
            {
                let mut plugins = false;
                crate::effects::visit(&self.doc.p, &mut |_| {
                    plugins = true;
                    Ok(())
                })?;
                if plugins
                    && !sharing::confirm(
                        "导出旧版",
                        "原版编辑器无法播放独立特效插件。仍然导出兼容副本？".into(),
                    )
                {
                    return Ok(());
                }
                self.doc.export_legacy(&path)?;
                self.status = format!("已导出 {}", path.display());
            }
            ui.menu_button("分享", |ui| -> Result<()> {
                for (label, delta) in [
                    ("完整打包 .aapack", false),
                    ("差量打包 · 选择双方共同基准", true),
                ] {
                    if ui.button(label).clicked() {
                        ui.close();
                        self.share(delta)?;
                    }
                }
                ui.separator();
                if ui.button("合并差量包到当前工程…").clicked() {
                    ui.close();
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("差量包", &["aapack"])
                        .pick_file()
                    {
                        self.merge_pack(&path)?;
                    }
                }
                if ui.button("核对并更新素材指纹").clicked() {
                    ui.close();
                    self.verify_assets()?;
                }
                Ok(())
            })
            .inner
            .transpose()?;
            if ui.button("刷新").clicked() {
                self.stop();
                self.doc.reload()?;
                self.render_key.clear();
                if let Some(view) = &mut self.view {
                    view.preview = None;
                    view.gpu.clear();
                }
            }
            if ui
                .add_enabled(!self.doc.undo.is_empty() || dirty, e::Button::new("撤销"))
                .clicked()
            {
                self.stop();
                self.doc.history(false)?;
            }
            if ui
                .add_enabled(!self.doc.redo.is_empty(), e::Button::new("重做"))
                .clicked()
            {
                self.stop();
                self.doc.history(true)?;
            }
            ui.separator();
            ui.label(
                R::new(
                    st(&self.doc.p["meta"], "name")
                        .chars()
                        .take(16)
                        .collect::<String>(),
                )
                .strong(),
            )
            .on_hover_text(self.doc.path.display().to_string());
            if !self.doc.scene().is_null() {
                ui.with_layout(
                    e::Layout::right_to_left(e::Align::Center),
                    |ui| -> Result<()> {
                        if button(ui, "  导出本集  ") {
                            self.stop();
                            self.export()?
                        }
                        if ui.button("保存画帧").clicked()
                            && let Some(dest) = rfd::FileDialog::new()
                                .add_filter("PNG", &["png"])
                                .set_file_name("画帧.png")
                                .save_file()
                        {
                            ensure!(!dest.exists(), "文件已存在");
                            let res = &self.doc.p["meta"]["resolution"];
                            let w = n(res, "w", 1920.).clamp(2., 7680.) as u32;
                            let h = n(res, "h", 1080.).clamp(2., 4320.) as u32;

                            let mut gpu = Renderer::headless(w, h)?;
                            gpu.sequential_export();
                            gpu.draw_scene(
                                self.doc.root(),
                                &self.doc.p,
                                self.doc.scene(),
                                self.time,
                                self.setup,
                            );
                            ensure!(gpu.warning.is_empty(), "{}", gpu.warning);
                            let mut file =
                                std::io::BufWriter::new(std::fs::File::create_new(dest)?);
                            use image::ImageEncoder;
                            image::codecs::png::PngEncoder::new(&mut file).write_image(
                                &gpu.pixels()?,
                                w,
                                h,
                                image::ExtendedColorType::Rgba8,
                            )?;
                            std::io::Write::flush(&mut file)?;
                            self.status = "已保存 PNG".into();
                        }
                        Ok(())
                    },
                )
                .inner?
            }
            Ok(())
        })
        .inner
    }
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
        ui.horizontal_wrapped(|ui| {
            for (kind, name) in [
                ("text", "文字"),
                ("prop", "色块"),
                ("mask", "遮罩"),
                ("symbol", "元件"),
                ("light", "灯光"),
                ("screen_effect", "转场"),
            ] {
                if ui.button(format!("＋{name}")).clicked() {
                    let mut o = self.doc.make(kind, name);
                    if kind == "prop" {
                        o["color"] = json!("#63dabb");
                    }
                    if kind == "text" {
                        o["content"] = json!("输入文字");
                    }
                    self.doc.insert(o);
                    self.setup = true;
                    self.right = 0;
                }
            }
        });
        if ui.button("镜头与视频设置").clicked() {
            self.doc.object.clear();
            self.right = 0;
        }
        ui.separator();
        let mut folded = None;
        for (i, depth, branch) in layer_rows(self.doc.objs()) {
            if folded.is_some_and(|d| depth > d) {
                continue;
            }
            folded = None;
            let o = &self.doc.objs()[i];
            let name = st(o, "name").to_owned();
            let key = st(o, "id").to_owned();

            let visible = o["visible"] != false;
            ui.push_id(&key, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(depth.min(10) as f32 * 9.);
                    if branch {
                        let id = ui.scope_id().with("fold");
                        let mut closed = ui.data(|d| d.get_temp::<bool>(id).unwrap_or_default());
                        if ui.small_button(if closed { "▶" } else { "▼" }).clicked() {
                            closed = !closed;
                            ui.data_mut(|d| d.insert_temp(id, closed));
                        }
                        if closed {
                            folded = Some(depth);
                        }
                    }
                    if ui
                        .small_button(if visible { "显" } else { "隐" })
                        .on_hover_text("显示 / 隐藏")
                        .clicked()
                    {
                        self.doc.scene_mut()["setup"]["objects"][i]["visible"] = json!(!visible);
                    }
                    let mut flag = self.group.contains(&key);
                    if ui
                        .checkbox(&mut flag, "")
                        .on_hover_text("加入组合")
                        .changed()
                    {
                        if flag {
                            self.group.insert(key.clone());
                        } else {
                            self.group.remove(&key);
                        }
                    }
                    if ui.selectable_label(self.doc.object == key, name).clicked() {
                        self.doc.object = key.clone();
                        self.right = 0;
                    }
                })
            });
        }
        self.group
            .retain(|id| self.doc.objs().iter().any(|o| o["id"] == *id));
        if self.group.len() > 1 {
            ui.label(format!("已选 {} 层", self.group.len()));
            for (axis, labels) in [
                ["左对齐", "水平居中", "右对齐", "水平分布"],
                ["顶对齐", "垂直居中", "底对齐", "垂直分布"],
            ]
            .iter()
            .enumerate()
            {
                ui.horizontal_wrapped(|ui| -> Result<()> {
                    for (mode, label) in labels.iter().enumerate() {
                        if ui.small_button(*label).clicked() {
                            crate::workbench::arrange(&mut self.doc, &self.group, axis, mode)?;
                            self.setup = true;
                        }
                    }
                    Ok(())
                })
                .inner?;
            }
        }
        if !self.group.is_empty() && ui.small_button("清空勾选").clicked() {
            self.group.clear();
        }
        if !self.group.is_empty() && ui.button("组合勾选图层").clicked() {
            self.doc
                .group(&self.group.iter().cloned().collect::<Vec<_>>())?;
            self.group.clear();
        }
        Ok(())
    }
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
