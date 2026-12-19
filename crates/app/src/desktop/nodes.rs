mod library;
mod references;
use super::*;
use crate::effects::Plugin;
use crate::effects::links;
const OPS: [&str; 6] = ["直通", "混合", "底层叠加", "透明遮罩", "反色", "相加"];
const BLUE: C = C::from_rgb(83, 190, 243);
const GOLD: C = C::from_rgb(255, 188, 99);

#[derive(Clone)]
struct Draft {
    defs: V,
    parents: Vec<(Vec<V>, usize)>,
    rows: Vec<V>,
    tools: library::Tools,
    live: bool,
    single: bool,
    selected: usize,
    wire: Option<usize>,
}
fn layout(i: usize) -> e::Vec2 {
    vec2(24. + (i % 3) as f32 * 217., 28. + (i / 3) as f32 * 160.)
}
impl Draft {
    fn new(q: &V, fx: &Plugin) -> Self {
        let doc = &q["nodes"];
        let rows = (if doc.is_object() { &doc["root"] } else { doc })
            .as_array()
            .filter(|v| {
                !v.is_empty()
                    && v.len() <= links::MAX
                    && v.iter()
                        .all(|n| n.is_object() && (1..=4).contains(&arr(n, "inputs").len()))
            })
            .unwrap_or_else(|| fx.graph.defaults.as_array().unwrap())
            .clone();
        Self {
            defs: if doc["defs"].is_object() {
                doc["defs"].clone()
            } else {
                json!({})
            },
            parents: vec![],
            rows,
            tools: library::Tools::new(fx),
            live: true,
            single: false,
            selected: 0,
            wire: None,
        }
    }
    fn add(&mut self) {
        let id = (1..)
            .map(|n| format!("stage{n}"))
            .find(|id| !self.rows.iter().any(|r| r["id"] == *id))
            .unwrap();
        let src = self.rows.last().unwrap()["id"].clone();
        self.tools.marks.clear();
        self.wire = None;
        self.selected = self.rows.len();
        self.rows.push(json!({"id":id,"inputs":[src],"op":0}));
    }
    fn remove(&mut self) {
        self.tools.marks.clear();
        let old = self.rows.remove(self.selected);
        for row in &mut self.rows {
            for input in row["inputs"].as_array_mut().unwrap() {
                if *input == old["id"] {
                    *input = old["inputs"][0].clone();
                }
            }
        }
        self.wire = None;
        self.selected = self.selected.saturating_sub(1);
    }
    fn board(&mut self, ui: &mut Ui, fx: &Plugin) {
        let height = 510f32.max(layout(self.rows.len() - 1).y + 195.);
        let (area, _) = ui.allocate_exact_size(vec2(720., height), Sense::hover());
        let p = ui.painter_at(area);
        p.rect_filled(area, 6., C::from_rgb(18, 23, 32));
        for x in 1..45 {
            for y in 1..(height / 16.) as usize {
                p.circle_filled(
                    area.min + vec2(x as f32 * 16., y as f32 * 16.),
                    1.,
                    C::from_gray(48),
                );
            }
        }
        let cards: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let d = layout(i);
                Rect::from_min_size(
                    area.min
                        + vec2(
                            n(row, "left", d.x).clamp(12., 532.),
                            n(row, "top", d.y).clamp(8., height - 145.),
                        ),
                    vec2(172., 132.),
                )
            })
            .collect();
        let port = |i: usize, k: usize| cards[i].min + vec2(0., 48. + k as f32 * 20.);
        let output = |i: usize| cards[i].min + vec2(172., 17.);
        for (i, row) in self.rows.iter().enumerate() {
            for (k, input) in arr(row, "inputs").iter().enumerate() {
                if let Some(j) = self.rows.iter().position(|r| r["id"] == *input) {
                    let a = output(j);
                    let b = port(i, k);
                    let bend = vec2(36., 0.);
                    p.add(e::epaint::CubicBezierShape::from_points_stroke(
                        [a, a + bend, b - bend, b],
                        false,
                        C::TRANSPARENT,
                        Stroke::new(2., BLUE),
                    ));
                }
            }
        }
        if let Some(i) = self.wire
            && let Some(mouse) = ui.input(|i| i.pointer.hover_pos())
        {
            p.line_segment([output(i), mouse], Stroke::new(1.5, GOLD));
        }
        for (i, &card) in cards.iter().enumerate() {
            let id = ui.scope_id().with(("stage", i));
            let response = ui.interact(card.shrink2(vec2(10., 0.)), id, Sense::click_and_drag());
            if response.clicked() || response.drag_started() {
                if ui.input(|input| input.modifiers.command || input.modifiers.ctrl) {
                    self.tools.marks.insert(self.selected);
                    if !self.tools.marks.insert(i) {
                        self.tools.marks.remove(&i);
                        if self.selected == i
                            && let Some(&j) = self.tools.marks.first()
                        {
                            self.selected = j;
                        }
                    } else {
                        self.selected = i;
                    }
                } else {
                    if !self.tools.marks.contains(&i) || response.clicked() {
                        self.tools.marks.clear();
                    }
                    self.selected = i;
                    if ui.input(|input| input.modifiers.alt) {
                        self.tools.marks.insert(i);
                    }
                    if !st(&self.rows[i], "group").is_empty() {
                        self.tools.label = st(&self.rows[i], "group").to_owned();
                    }
                }
            }
            if response.dragged() && self.selected == i {
                let moving = if ui.input(|input| input.modifiers.alt) {
                    BTreeSet::from([i])
                } else {
                    self.members()
                };
                let mut delta = response.drag_delta();
                for &j in &moving {
                    let d = cards[j].min - area.min;
                    delta.x = delta.x.clamp(-((d.x - 12.).max(0.)), (532. - d.x).max(0.));
                    delta.y = delta
                        .y
                        .clamp(-((d.y - 8.).max(0.)), (height - 145. - d.y).max(0.));
                }
                for j in moving {
                    let d = cards[j].min - area.min + delta;
                    self.rows[j]["left"] = json!(d.x);
                    self.rows[j]["top"] = json!(d.y);
                }
            }
            let row = &self.rows[i];
            let title = if row["ref"].is_string() {
                st(&self.defs[st(row, "ref")], "name")
            } else if fx.graph.editable {
                OPS.get(n(row, "op", 0.) as usize).copied().unwrap_or("?")
            } else {
                st(row, "id")
            };
            let size = if row["width"].is_number() {
                format!("{}×{}", row["width"], row["height"])
            } else {
                format!("{:.0}%", n(row, "scale", 1.) * 100.)
            };
            p.rect_filled(card, 6., C::from_rgb(34, 43, 57));
            p.rect_filled(
                Rect::from_min_size(card.min, vec2(172., 33.)),
                5.,
                if i == self.selected {
                    C::from_rgb(27, 108, 158)
                } else {
                    C::from_rgb(55, 71, 93)
                },
            );
            let label = |at: Pos2, text: String, color: C| {
                p.text(
                    at,
                    e::Align2::LEFT_CENTER,
                    text,
                    e::FontId::proportional(13.),
                    color,
                );
            };
            label(
                card.min + vec2(10., 17.),
                format!("{}  {title}   {size}", i + 1),
                C::WHITE,
            );
            let group = st(row, "group");
            if !group.is_empty() {
                let name: String = group.chars().take(14).collect();
                label(card.min + vec2(6., -8.), name, GOLD);
            }
            if self.members().contains(&i) {
                p.rect_stroke(
                    card,
                    6.,
                    Stroke::new(1.5, if i == self.selected { BLUE } else { GOLD }),
                    e::StrokeKind::Outside,
                );
            }
            if i + 1 == cards.len() {
                label(card.min + vec2(130., 116.), "输出".into(), GOLD);
            }
            let click = |ui: &mut Ui, point: Pos2, k: usize| {
                ui.interact(
                    Rect::from_center_size(point, vec2(18., 18.)),
                    id.with(k),
                    Sense::click(),
                )
                .clicked()
            };
            if click(ui, output(i), 5) {
                self.wire = if self.wire == Some(i) { None } else { Some(i) };
            }
            p.circle_filled(
                output(i),
                6.,
                if self.wire == Some(i) { GOLD } else { BLUE },
            );
            for k in 0..arr(&self.rows[i], "inputs").len() {
                let at = port(i, k);
                if click(ui, at, k)
                    && let Some(j) = self.wire.take()
                    && j < i
                {
                    self.rows[i]["inputs"][k] = self.rows[j]["id"].clone();
                }
                let src = self.rows[i]["inputs"][k].as_str().unwrap_or("?");
                let text = match src {
                    "source" => "原图".to_owned(),
                    "@previous" => "上一帧".to_owned(),
                    s if s.starts_with("@object:") => format!("图前 {}", &s[8..]),
                    s if s.starts_with("@post:") => format!("图后 {}", &s[6..]),
                    other => other.to_owned(),
                };
                p.circle_filled(at, 5., if src.starts_with('@') { GOLD } else { BLUE });
                label(
                    at + vec2(12., 0.),
                    text.chars().take(16).collect(),
                    C::LIGHT_GRAY,
                );
            }
        }
    }
    fn controls(&mut self, ui: &mut Ui, fx: &Plugin, objects: &[V]) {
        let i = self.selected;
        let mut options = vec![
            ("source".to_string(), "原图".to_string()),
            ("@previous".into(), "上一帧输出".into()),
        ];
        options.extend(
            fx.graph
                .resources
                .iter()
                .map(|id| (id.clone(), format!("贴图 · {id}"))),
        );
        for r in &self.rows[..i] {
            options.push((st(r, "id").to_owned(), format!("节点 · {}", st(r, "id"))));
        }
        for obj in objects {
            let id = st(obj, "id");
            if !id.is_empty() && !matches!(st(obj, "type"), "camera" | "light" | "audio" | "mask") {
                options.push((
                    format!("@object:{id}"),
                    format!("图前 · {} ({id})", st(obj, "name")),
                ));
                options.push((
                    format!("@post:{id}"),
                    format!("图后 · {} ({id})", st(obj, "name")),
                ));
            }
        }
        if let Some((parent, index)) = self.parents.last() {
            for k in 0..arr(&parent[*index], "inputs").len() {
                options.push((format!("${k}"), format!("子图输入 {}", k + 1)));
            }
        }
        let row = &mut self.rows[i];
        let instance = row["ref"].is_string();
        ui.strong(format!("节点 {} · {}", i + 1, st(row, "id")));
        if !instance {
            if fx.graph.editable {
                let mut op = (n(row, "op", 0.) as usize).min(5);
                if e::ComboBox::from_id_salt("op")
                    .show_index(ui, &mut op, OPS.len(), |i| OPS[i])
                    .changed()
                {
                    row["op"] = json!(op);
                    if matches!(op, 1 | 2 | 3 | 5) && arr(row, "inputs").len() == 1 {
                        row["inputs"].as_array_mut().unwrap().push(json!("source"));
                    }
                }
                if op != 0 {
                    let mut t = n(row, "amount", 0.5);
                    if ui
                        .add(e::Slider::new(&mut t, 0.0..=1.0).text("强度"))
                        .changed()
                    {
                        row["amount"] = json!(t);
                    }
                }
            }
            ui.separator();
            let mut fixed = row.get("width").is_some();
            if ui.checkbox(&mut fixed, "固定像素尺寸").changed() {
                let map = row.as_object_mut().unwrap();
                if fixed {
                    map.remove("scale");
                    row["width"] = json!(512);
                    row["height"] = json!(512);
                } else {
                    map.remove("width");
                    map.remove("height");
                }
            }
            if fixed {
                ui.horizontal(|ui| {
                    for k in ["width", "height"] {
                        let mut x = n(row, k, 512.) as u32;
                        if ui
                            .add(e::DragValue::new(&mut x).range(1..=4096).suffix(" px"))
                            .changed()
                        {
                            row[k] = json!(x);
                        }
                    }
                });
            } else {
                let mut scale = n(row, "scale", 1.);
                if ui
                    .add(
                        e::Slider::new(&mut scale, 0.0625..=4.)
                            .logarithmic(true)
                            .text("倍率"),
                    )
                    .changed()
                {
                    row["scale"] = json!(scale);
                }
            }
            ui.separator();
        }
        ui.label("纹理输入");
        ui.weak("图前跳过对象的节点图。图后包含对象和子树的节点效果，不能形成同帧循环。");
        let inputs = row["inputs"].as_array_mut().unwrap();
        let mut remove = None;
        let count = inputs.len();
        for (k, v) in inputs.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.label(format!("{}", k + 1));
                let label = options.iter().find(|(key, _)| *v == *key).map_or_else(
                    || v.as_str().unwrap_or("无效引用"),
                    |(_, label)| label.as_str(),
                );
                e::ComboBox::from_id_salt(("input", k))
                    .width(156.)
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        for (key, label) in &options {
                            ui.selectable_value(v, json!(key), label);
                        }
                    });
                if !instance && count > 1 && ui.small_button("−").clicked() {
                    remove = Some(k);
                }
            });
        }
        if let Some(k) = remove {
            inputs.remove(k);
        }
        if !instance
            && inputs.len()
                < (if fx.id == "org.animationagent.node_lab" {
                    2
                } else {
                    4
                })
            && ui.small_button("＋ 输入").clicked()
        {
            inputs.push(json!("source"));
        }
        ui.separator();
        ui.weak("右侧圆点为输出。先点输出，再点后续节点的输入圆点。最后一个节点输出到画面。");
    }
}
#[derive(Clone, Default)]
pub(super) struct Preview {
    object: String,
    animation: String,
    index: usize,
    rows: V,
    inspect: Option<usize>,
}
impl Preview {
    pub fn take(ui: &Ui) -> Option<Self> {
        ui.data_mut(|m| m.remove_temp::<Self>(e::Id::unique("draft-nodes")))
    }
    pub fn key(&self) -> String {
        format!(
            "{:?}",
            (
                &self.object,
                &self.animation,
                self.index,
                self.inspect,
                version(&self.rows)
            )
        )
    }
    pub fn scene(&self, scene: &V) -> V {
        let mut copy = scene.clone();
        if let Some(obj) = copy["setup"]["objects"]
            .as_array_mut()
            .and_then(|a| a.iter_mut().find(|o| o["id"] == self.object))
        {
            let anim = &mut obj["animations"][&self.animation];
            let name = anim["name"].as_str().unwrap_or(&self.animation).to_owned();
            if let Some(track) = anim["tracks"].get_mut(self.index) {
                track["effectParams"]["nodes"] = self.rows.clone();
                if let Some(pass) = self.inspect {
                    track["effectParams"]["_inspectPass"] = json!(pass);
                }
                track["aaMuted"] = json!(false);
                if !arr(obj, "initialAnimations")
                    .iter()
                    .any(|v| v["name"] == name || v["name"] == self.animation)
                {
                    push(obj, "initialAnimations", json!({"name":name}));
                }
            }
        }
        copy
    }
}
pub(super) fn display(ui: &Ui, view: Option<&mut View>) {
    if view.is_none() {
        ui.data_mut(|m| m.remove::<(e::TextureId, [usize; 2])>(e::Id::unique("node-pass")));
    }

    let info = view.map(|v| {
        if let Some(w) = &mut v.preview
            && std::mem::take(&mut w.published)
        {
            if let Some(image) = w.node.take() {
                let rgba = e::ColorImage::from_rgba_premultiplied(image.size, &image.pixels);
                if let Some(t) = v.node_image.as_mut() {
                    t.set(rgba, e::TextureOptions::LINEAR);
                } else {
                    v.node_image = Some(ui.ctx().load_texture(
                        "node-preview",
                        rgba,
                        e::TextureOptions::LINEAR,
                    ));
                }
            } else {
                v.node_image = None;
            }
        }
        ui.data_mut(|m| {
            let key = e::Id::unique("node-pass");
            if let Some(t) = &v.node_image {
                m.insert_temp(key, (t.id(), t.resolution()));
            } else {
                m.remove::<(e::TextureId, [usize; 2])>(key);
            }
        });
        (
            v.id,
            v.gpu.target.width() as f32 / v.gpu.target.height() as f32,
            v.preview.as_ref().is_some_and(|p| p.pending),
            v.gpu.warning.clone(),
        )
    });
    ui.data_mut(|m| m.insert_temp(e::Id::unique("draft-screen"), info));
}
pub(super) fn editor(
    ui: &mut Ui,
    q: &mut V,
    fx: &Plugin,
    objects: &[V],
    address: (&str, &str, usize),
) {
    let id = ui
        .scope_id()
        .with(("graph", &fx.digest, version(&q["nodes"])));
    if ui.button("打开节点编辑器").clicked() {
        ui.data_mut(|m| m.insert_temp(id, Draft::new(q, fx)));
    }
    let Some(mut draft) = ui.data(|m| m.get_temp::<Draft>(id)) else {
        return;
    };
    let mut open = true;
    let mut close = false;
    e::Window::new(format!("节点编辑器 · {}", fx.name))
        .id(id.with("window"))
        .open(&mut open)
        .default_size(vec2(1010., 625.))
        .resizable(true)
        .scroll([true, true])
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                if fx.graph.editable {
                    if ui
                        .add_enabled(draft.rows.len() < links::MAX, e::Button::new("＋ 添加节点"))
                        .clicked()
                    {
                        draft.add();
                    }
                    if ui
                        .add_enabled(draft.rows.len() > 1, e::Button::new("删除选中节点"))
                        .clicked()
                    {
                        draft.remove();
                    }
                }
                if ui.button("自动排列").clicked() {
                    for row in &mut draft.rows {
                        let map = row.as_object_mut().unwrap();
                        map.remove("left");
                        map.remove("top");
                    }
                }
                if ui.button("恢复插件默认").clicked() {
                    draft = Draft::new(&V::Null, fx);
                }
                if draft.wire.is_some() && ui.button("取消连线").clicked() {
                    draft.wire = None;
                }
            });
            draft.references(ui, fx, objects);
            draft.toolbar(ui, fx, q, objects);
            ui.horizontal_top(|ui| {
                e::ScrollArea::vertical()
                    .id_salt("nodeboard")
                    .max_height(510.)
                    .max_width(740.)
                    .show(ui, |ui| draft.board(ui, fx));
                ui.vertical(|ui| {
                    ui.set_width(244.);
                    ui.checkbox(&mut draft.live, "实时预览 · 当前时间");
                    if draft.live {
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut draft.single, false, "完整场景");
                            ui.selectable_value(&mut draft.single, true, "选中节点");
                        });
                    }
                    if draft.live
                        && let Some(Some((texture, aspect, busy, warning))) = ui.data(|m| {
                            m.get_temp::<Option<(e::TextureId, f32, bool, String)>>(e::Id::unique(
                                "draft-screen",
                            ))
                        })
                    {
                        if draft.single {
                            if let Some((id, [w, h])) = ui.data(|m| {
                                m.get_temp::<(e::TextureId, [usize; 2])>(e::Id::unique("node-pass"))
                            }) {
                                let ratio = w as f32 / h as f32;
                                let width = 240f32.min(144. * ratio);
                                let (rect, _) = ui.allocate_exact_size(
                                    vec2(width, width / ratio),
                                    Sense::hover(),
                                );
                                let painter = ui.painter_at(rect);
                                for y in 0..18 {
                                    for x in 0..30 {
                                        let at = rect.min + vec2(x as f32 * 8., y as f32 * 8.);
                                        painter.rect_filled(
                                            Rect::from_min_size(at, vec2(8., 8.)),
                                            0.,
                                            C::from_gray(if (x + y) % 2 == 0 { 60 } else { 88 }),
                                        );
                                    }
                                }
                                painter.image(
                                    id,
                                    rect,
                                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                                    C::WHITE,
                                );
                                ui.weak(format!("节点 {} · {w} × {h}", draft.selected + 1));
                            } else {
                                ui.weak("等待节点输出，请检查轨道时长和可见性");
                            }
                        } else {
                            let w = 240f32.min(150. * aspect);
                            ui.image((texture, vec2(w, w / aspect)));
                        }
                        if busy {
                            ui.weak("更新中 · 暂未计入完整历史");
                        }
                        if !warning.is_empty() {
                            ui.colored_label(GOLD, warning);
                        }
                    }
                    draft.controls(ui, fx, objects);
                });
            });
            let value = draft.snapshot(objects);
            let result = fx.graph.plan(&value);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(result.is_ok(), e::Button::new("应用到轨道"))
                    .clicked()
                {
                    q["nodes"] = value;
                    close = true;
                }
                if ui.button("取消").clicked() {
                    close = true;
                }
                if let Err(err) = result {
                    ui.colored_label(GOLD, err.to_string());
                }
            });
        });
    if open
        && !close
        && draft.live
        && let Ok((mut rows, pass)) = draft.flat(fx, objects)
        && fx.graph.plan(&rows).is_ok()
    {
        for row in rows.as_array_mut().unwrap() {
            let map = row.as_object_mut().unwrap();
            map.remove("left");
            map.remove("top");
            map.remove("group");
        }
        ui.data_mut(|m| {
            m.insert_temp(
                e::Id::unique("draft-nodes"),
                Preview {
                    object: address.0.into(),
                    animation: address.1.into(),
                    index: address.2,
                    inspect: pass.filter(|_| draft.single),
                    rows,
                },
            )
        });
    }
    ui.data_mut(|m| {
        if open && !close {
            m.insert_temp(id, draft);
        } else {
            m.remove::<Draft>(id)
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plugin_node_editor_draft() {
        let catalog = crate::effects::snapshot();
        let fx = catalog
            .plugins
            .values()
            .find(|fx| fx.id.ends_with(".node_lab"))
            .unwrap();
        let mut q = fx.params();
        let mut d = Draft::new(&q, fx);
        d.add();
        d.add();
        d.selected = 1;
        d.remove();
        assert_eq!(d.rows[1]["inputs"][0], d.rows[0]["id"]);
        d.rows[1]["inputs"]
            .as_array_mut()
            .unwrap()
            .push(json!("@previous"));
        d.rows[1]["op"] = json!(1);
        assert!(fx.graph.plan(&json!(d.rows)).unwrap().feedback);
        e::__run_test_ui(|ui| {
            let id = ui
                .scope_id()
                .with(("graph", &fx.digest, version(&q["nodes"])));
            ui.data_mut(|m| m.insert_temp(id, d.clone()));
            editor(ui, &mut q, fx, &[], ("group", "a", 0));
            let live = Preview::take(ui).expect("valid graph publishes a preview");
            assert_eq!(live.rows, json!(d.rows));
            assert!(Preview::take(ui).is_none());
        });
        assert!(q.get("nodes").is_none());
        let original = json!({"setup":{"objects":[{"id":"group","animations":{"a":{"tracks":[{"effectParams":q,"aaMuted":true}]}}}]}});
        let draft = Preview {
            object: "group".into(),
            animation: "a".into(),
            index: 0,
            inspect: Some(1),
            rows: json!(d.rows),
        };
        let preview = draft.scene(&original);
        let obj = &preview["setup"]["objects"][0];
        assert_eq!(obj["initialAnimations"][0]["name"], "a");
        assert_eq!(
            obj["animations"]["a"]["tracks"][0]["effectParams"]["nodes"],
            draft.rows
        );
        assert_eq!(obj["animations"]["a"]["tracks"][0]["aaMuted"], false);
        assert_eq!(
            original["setup"]["objects"][0]["animations"]["a"]["tracks"][0]["aaMuted"],
            true
        );
        assert!(original["setup"]["objects"][0]["initialAnimations"].is_null());
    }
}
