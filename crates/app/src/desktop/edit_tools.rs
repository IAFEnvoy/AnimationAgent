use super::*;
#[derive(Default)]
pub(super) struct EditTools {
    pub passthrough: BTreeSet<String>,
    pub locked: BTreeSet<String>,
    pub grouping: bool,
    pub original: V,
    pub draft: V,
    pub preview: Option<(String, usize, f32, bool)>,
    pub focus: bool,
    pub once: Option<(String, f32)>,
    pub record: Option<Recording>,
    pub errors: std::collections::BTreeMap<PanelId, String>,
}
impl EditTools {
    pub fn preview_block(&self, scene: &V) -> Option<usize> {
        let (id, idx, _, _) = self.preview.as_ref()?;
        (scene["id"] == *id && scene["script"][*idx] == self.original).then_some(*idx)
    }
    pub fn preview_scene(&self, scene: &V) -> V {
        let mut copy = scene.clone();
        if let Some(idx) = self.preview_block(scene) {
            copy["script"][idx] = self.draft.clone();
        }
        copy
    }
}
#[derive(Clone)]
pub(super) struct Recording {
    scene: String,
    block: String,
    slot: usize,
    tween: bool,
}
impl Recording {
    pub fn current(&self, d: &Document) -> bool {
        d.scene()["id"] == self.scene && d.scene()["script"][d.block]["id"] == self.block
    }
    fn write(&self, d: &mut Document, target: &str, kind: &str, params: V) -> Result<()> {
        ensure!(self.current(d), "录制片段已切换");
        let idx = d.block;
        let b = &mut d.scene_mut()["script"][idx];
        let count = slots(b).len() - 1;
        ensure!(self.slot < count, "录制槽已失效，请重选");
        let name = if kind == "camera" {
            if self.tween {
                "camera_move"
            } else {
                "camera_cut"
            }
            .to_string()
        } else {
            format!("{}_{}", if self.tween { "tween" } else { "set" }, kind)
        };
        let mut a = json!({"id":uid(),"type":name,"target":target,"category":if self.tween{"duration"}else{"point"},"slotIndex":self.slot,"slotSpan":1,"params":params,"aaRecorded":true,"easing":"linear"});
        let existing = arr(b, "actions").iter().rposition(|v| {
            v["aaRecorded"] == true
                && v["type"] == name
                && v["target"] == target
                && n(v, "slotIndex", 0.) as usize == self.slot
        });
        ensure!(
            !arr(b, "actions")
                .iter()
                .enumerate()
                .any(|(i, v)| Some(i) != existing && camera_conflict(&a, v)),
            "与已有镜头动作冲突，请换槽或调整跨度"
        );
        if let Some(i) = existing {
            let q = &mut b["actions"][i]["params"];
            for (k, v) in a["params"].as_object_mut().unwrap().iter_mut() {
                q[k] = v.take();
            }
        } else {
            if arr(b, "actions").is_empty() {
                b["aaSlotVersion"] = json!(2);
            }
            push(b, "actions", a);
        }
        Ok(())
    }
    pub fn pose(&self, d: &Document, i: usize) -> V {
        let mut pose = d.objs()[i].clone();
        let b = &d.scene()["script"][d.block];
        for a in arr(b, "actions") {
            if a["aaRecorded"] == true
                && a["target"] == pose["id"]
                && n(a, "slotIndex", 0.) as usize == self.slot
                && a["type"]
                    == if self.tween {
                        "tween_transform"
                    } else {
                        "set_transform"
                    }
            {
                for (k, x) in a["params"].as_object().into_iter().flatten() {
                    pose[k] = x.clone();
                }
            }
        }
        pose
    }
    pub fn transform(&self, d: &mut Document, old: &V, new: &V) -> Result<()> {
        let mut params = json!({});
        for k in ["x", "y", "scaleX", "scaleY", "rotation", "alpha"] {
            if old[k] != new[k] {
                params[k] = new[k].clone();
            }
        }
        if params != json!({}) {
            self.write(d, st(old, "id"), "transform", params)?;
        }
        Ok(())
    }
}
impl Studio {
    fn preview_conflict(&self) -> bool {
        self.edit.preview_block(self.doc.scene()).is_none()
    }
    pub(super) fn preview_tick(&mut self) {
        let Some((id, _, previous, setup)) = self.edit.preview.clone() else {
            return;
        };
        if self.preview_conflict() {
            self.stop();
            if self.doc.scene()["id"] == id {
                self.time = previous;
                self.setup = setup;
            }
            self.status = "原片段已更改或场景已切换，编排草稿未写入".into();
            self.edit.preview = None;
            return;
        }
    }
    pub(super) fn preview_panel(&mut self, ui: &mut Ui) {
        self.preview_tick();
        let Some((id, block, previous, setup)) = self.edit.preview.clone() else {
            return;
        };
        let list = arr(self.doc.scene(), "script");
        let start = list.iter().take(block).map(duration).sum::<f32>();
        let end = start + duration(&list[block]);
        let mut open = true;
        let mut apply = false;
        ui.horizontal(|ui| {
            ui.strong(format!("编排预览 · 第 {} 段", block + 1));
            if ui.button("放弃并返回").clicked() {
                open = false;
            }
        });
        e::ScrollArea::vertical().id_salt("preview").show(ui, |ui| {
            ui.weak("舞台预览动作草稿 · 关闭放弃修改并恢复播放头 · 音频沿用原片段");
            ui.horizontal(|ui| {
                apply = ui
                    .add_enabled(
                        self.edit.draft != self.edit.original,
                        e::Button::new("应用并关闭"),
                    )
                    .clicked();
                if ui.button("重置草稿").clicked() {
                    self.edit.draft = self.edit.original.clone();
                }
            });
            let mut ms = self.time;
            if ui
                .add(e::Slider::new(&mut ms, start..=(end - 0.01).max(start)).suffix(" ms"))
                .changed()
            {
                self.stop();
                self.time = ms;
                self.setup = false;
            }
            if ui
                .button(if self.playing.is_some() {
                    "暂停"
                } else {
                    "从段首播放"
                })
                .clicked()
            {
                if self.playing.is_some() {
                    self.stop();
                } else {
                    self.doc.block = block;
                    if let Err(err) = self.play_once(true) {
                        self.status = err.to_string();
                    }
                }
            }
            ui.scope(|ui| {
                let objs = self.doc.objs();
                let opts = objs
                    .iter()
                    .map(|o| (st(o, "id"), st(o, "name")))
                    .collect::<Vec<_>>();
                ui.push_id(("draft", &id, block), |ui| {
                    inspector::actions_panel(
                        ui,
                        &mut self.edit.draft,
                        objs,
                        &opts,
                        &self.doc.object,
                        &self.doc.scene()["setup"]["camera"],
                    )
                });
            });
        });
        if apply && !self.preview_conflict() {
            self.doc.scene_mut()["script"][block] = self.edit.draft.clone();
            open = false;
        }
        if !open {
            self.stop();
            self.time = previous;
            self.setup = setup;
            self.edit.preview = None;
        }
    }
    pub(super) fn play_once(&mut self, block: bool) -> Result<()> {
        self.stop();
        self.tools.range.enabled = false;
        let s = self.doc.scene();
        let blocks = arr(s, "script");
        let (start, end) = if block {
            let i = self.doc.block;
            let b = blocks.get(i).context("请选择片段")?;
            let start = blocks[..i].iter().map(duration).sum::<f32>();
            (start, start + duration(b))
        } else {
            (0., length(s))
        };
        let scene = st(s, "id").to_owned();
        self.time = start;
        self.playback()?;
        self.edit.once = Some((scene, end));
        Ok(())
    }
    pub(super) fn stop_at_boundary(&mut self) {
        if let (Some((start, offset)), Some((id, end))) = (self.playing, &self.edit.once) {
            let base = arr(&self.doc.p["episodes"][self.doc.ep], "scenes")
                .iter()
                .take(self.doc.sc)
                .map(length)
                .sum::<f32>();
            let remaining =
                base + end - offset - start.elapsed().as_secs_f32() * 1000. * self.player.speed;
            if self.doc.scene()["id"] != *id {
                self.stop();
            } else if remaining <= 0. {
                self.time = (*end - 0.01).max(0.);
                self.stop();
            }
        }
    }
    pub(super) fn record_menu(&mut self, ui: &mut Ui) {
        let b = &self.doc.scene()["script"][self.doc.block];
        if b.is_null() {
            ui.weak("请先选择剧本片段");
            return;
        }
        if self.edit.record.is_none() {
            if ui.button("录制到选中片段").clicked() {
                self.stop();
                self.setup = false;
                self.time = arr(self.doc.scene(), "script")
                    .iter()
                    .take(self.doc.block)
                    .map(duration)
                    .sum();
                self.workspace.request(PanelId::Properties);
                self.edit.record = Some(Recording {
                    scene: st(self.doc.scene(), "id").into(),
                    block: st(&self.doc.scene()["script"][self.doc.block], "id").into(),
                    slot: 0,
                    tween: false,
                });
            }
            return;
        }
        let r = self.edit.record.as_mut().unwrap();
        let marks = slots(b);
        let old_tween = r.tween;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut r.tween, false, "瞬时");
            ui.selectable_value(&mut r.tween, true, "补间");
        });
        let mut jump = ui
            .add(
                e::DragValue::new(&mut r.slot)
                    .range(0..=marks.len() - 2)
                    .prefix("录制槽 "),
            )
            .changed();
        r.slot = r.slot.min(marks.len() - 2);
        jump |= ui.button("定位录制槽").clicked() || old_tween != r.tween;
        if jump {
            self.time = arr(self.doc.scene(), "script")
                .iter()
                .take(self.doc.block)
                .map(duration)
                .sum::<f32>()
                + if r.tween {
                    (marks[r.slot + 1].0 - 0.01).max(marks[r.slot].0)
                } else {
                    marks[r.slot].0
                };
            self.setup = false;
        }
        if ui.button("结束录制").clicked() {
            self.edit.record = None;
        }
    }
    pub(super) fn recorded_properties(&mut self, ui: &mut Ui) -> Result<()> {
        ui.colored_label(C::LIGHT_RED, "● 正在录制 · 不修改初始布景");
        self.record_menu(ui);
        if self.edit.record.is_none() {
            return Ok(());
        }
        let Some(r) = self.edit.record.clone().filter(|x| x.current(&self.doc)) else {
            return Ok(());
        };
        let i = self.doc.selected();
        let (target, kind, mut old) = match i {
            None => (
                "camera".to_string(),
                "camera".to_string(),
                self.doc.scene()["setup"]["camera"].clone(),
            ),
            Some(i) => {
                let o = &self.doc.objs()[i];
                (st(o, "id").to_owned(), st(o, "type").to_owned(), o.clone())
            }
        };
        let b = &self.doc.scene()["script"][self.doc.block];
        let mut base = if kind == "screen_effect" {
            old["params"].take()
        } else {
            old
        };
        for a in arr(b, "actions").iter().filter(|a| {
            a["target"] == target
                && a["aaRecorded"] == true
                && n(a, "slotIndex", 0.) as usize == r.slot
                && (a["category"] == "duration") == r.tween
        }) {
            if let Some(fields) = a["params"].as_object() {
                for (k, v) in fields {
                    base[k] = v.clone();
                }
            }
        }
        let mut v = base.clone();
        if kind == "camera" {
            inspector::camera(ui, &mut v);
        } else {
            if kind != "screen_effect" {
                inspector::geometry(ui, &mut v);
            }
            match kind.as_str() {
                "light" => inspector::action_controls::light(ui, &mut v, !r.tween),
                "text" => inspector::action_controls::text_style(ui, &mut v, !r.tween),
                "screen_effect" => {
                    let names = self
                        .doc
                        .objs()
                        .iter()
                        .filter(|o| o["id"] != target)
                        .map(|o| (st(o, "id"), st(o, "name")))
                        .collect::<Vec<_>>();
                    inspector::action_controls::screen(ui, &mut v, &names, !r.tween);
                }
                _ => (),
            }
        }
        let mut props = json!({});
        let mut transform = json!({});
        for (k, x) in v.as_object().into_iter().flatten() {
            if base[k] != *x {
                if kind != "camera"
                    && matches!(
                        k.as_str(),
                        "x" | "y" | "scaleX" | "scaleY" | "rotation" | "alpha"
                    )
                {
                    transform[k] = x.clone();
                } else {
                    props[k] = x.clone();
                }
            }
        }
        if props != json!({}) {
            r.write(&mut self.doc, &target, &kind, props)?;
            self.setup = false;
        }
        if transform != json!({}) {
            r.write(&mut self.doc, &target, "transform", transform)?;
            self.setup = false;
        }
        Ok(())
    }
    pub(super) fn selection_menu(&mut self, ui: &mut Ui) -> Result<()> {
        let id = self.doc.object.clone();
        if let Some(i) = self.doc.selected() {
            let mut pass = self.edit.passthrough.contains(&id);
            if ui.checkbox(&mut pass, "画布点击穿透").changed() {
                if pass {
                    self.edit.passthrough.insert(id.clone());
                } else {
                    self.edit.passthrough.remove(&id);
                }
            }
            if self.doc.objs()[i]["type"] == "composite" {
                let mut lock = self.edit.locked.contains(&id);
                if ui.checkbox(&mut lock, "锁定整组选择").changed() {
                    if lock {
                        self.edit.locked.insert(id.clone());
                    } else {
                        self.edit.locked.remove(&id);
                    }
                }
            }
        }
        ui.weak("按住 Shift 点击可深入锁定组合");
        if !self.edit.passthrough.is_empty() {
            ui.separator();
            ui.strong("穿透图层");
            let mut restore = None;
            for o in self.doc.objs() {
                let key = st(o, "id");
                if self.edit.passthrough.contains(key) {
                    ui.horizontal(|ui| {
                        if ui.selectable_label(id == key, st(o, "name")).clicked() {
                            restore = Some((key.to_owned(), false));
                        }
                        if ui.small_button("恢复").clicked() {
                            restore = Some((key.to_owned(), true));
                        }
                    });
                }
            }
            if let Some((key, recover)) = restore {
                if recover {
                    self.edit.passthrough.remove(&key);
                }
                self.doc.object = key;
                self.workspace.request(PanelId::Properties);
            }
        }
        ui.separator();
        if ui
            .checkbox(&mut self.edit.grouping, "成组选择模式")
            .changed()
        {
            self.group.clear();
        }
        if self.edit.grouping {
            ui.weak(format!("已选 {} 层，点击对象增减成员", self.group.len()));
            if ui
                .add_enabled(self.group.len() > 1, e::Button::new("确认成组"))
                .clicked()
            {
                self.run_tool(tool_icons::ToolIcon::Group)?;
                self.edit.grouping = false;
            }
            if ui.button("取消选择").clicked() {
                self.group.clear();
                self.edit.grouping = false;
            }
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn studio() -> Studio {
        let mut app = Studio::default();
        app.doc.p = json!({"episodes":[{"scenes":[{"id":"s","setup":{"objects":[{"id":"a","x":3}]},"script":[{"id":"b","type":"action","duration":500},{"id":"c","type":"action","duration":500}]},{"id":"next"}]}]});
        app
    }
    #[test]
    fn preview_is_isolated_and_refuses_stale_blocks() {
        let mut app = studio();
        app.edit.preview = Some(("s".into(), 0, 0., true));
        app.edit.original = app.doc.scene()["script"][0].clone();
        app.edit.draft = app.edit.original.clone();
        app.edit.draft["actions"] = json!([{"type":"camera_cut"}]);
        assert!(app.doc.scene()["script"][0]["actions"].is_null());
        assert_eq!(
            app.edit.preview_scene(app.doc.scene())["script"][0]["actions"][0]["type"],
            "camera_cut"
        );
        app.doc.scene_mut()["script"][0]["duration"] = json!(555);
        assert!(app.preview_conflict());
        assert_eq!(app.edit.preview_scene(app.doc.scene()), *app.doc.scene());
    }
    #[test]
    fn record_merges_only_changes_and_protects_setup() -> Result<()> {
        let mut app = studio();
        let r = Recording {
            scene: "s".into(),
            block: "b".into(),
            slot: 0,
            tween: true,
        };
        let d = &mut app.doc;
        let old = d.objs()[0].clone();
        r.transform(d, &old, &json!({"id":"a","x":5}))?;
        r.transform(d, &old, &json!({"id":"a","x":8}))?;
        assert_eq!(d.objs()[0], old);
        let a = arr(&d.scene()["script"][0], "actions");
        assert_eq!(a.len(), 1);
        assert_eq!(a[0]["params"], json!({"x":8}));
        r.write(d, "camera", "camera", json!({"x":20}))?;
        d.block = 1;
        assert!(
            r.write(d, "a", "light", json!({"lightRadius":200}))
                .is_err()
        );
        Ok(())
    }
    #[test]
    fn once_stops_without_crossing_scene() {
        let mut app = studio();
        app.edit.once = Some(("s".into(), 500.));
        app.playing = Some((Instant::now(), 510.));
        app.stop_at_boundary();
        assert!(app.playing.is_none());
        assert_eq!(app.doc.sc, 0);
        assert!(app.time < 500. && app.time > 499.);
    }
}
