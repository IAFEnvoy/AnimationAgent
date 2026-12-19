//! Overlay state never enters the serialized project or the movie renderer.
use crate::{document::Document, render::Aff, timeline::*};
use egui::{self as e, Color32, Rect, Stroke, Ui, vec2};
use serde_json::{Value as V, json};

#[derive(Debug)]
pub struct PathEditor {
    pub owner: String,
    pub animation: String,
    pub track: usize,
    pub selected: usize,
    pub past: usize,
    pub future: usize,
    pub opacity: f32,
}
impl PathEditor {
    pub fn new(owner: &str, animation: &str, track: usize) -> Self {
        Self {
            owner: owner.into(),
            animation: animation.into(),
            track,
            selected: 0,
            past: 1,
            future: 1,
            opacity: 0.25,
        }
    }
    fn track<'a>(&self, d: &'a Document) -> Option<&'a V> {
        if d.object != self.owner {
            return None;
        }
        let track = &d.objs()[d.selected()?]["animations"][&self.animation]["tracks"][self.track];
        (track["trackType"] == "transform" && !arr(track, "keyframes").is_empty()).then_some(track)
    }
    fn target<'a>(&'a self, track: &'a V) -> &'a str {
        match st(track, "targetObjectId") {
            "" | "_self" => &self.owner,
            id => id,
        }
    }
    pub fn controls(&mut self, ui: &mut Ui, d: &Document) -> bool {
        let Some(t) = self.track(d) else { return false };
        let count = arr(t, "keyframes").len();
        self.selected = self.selected.min(count - 1);
        ui.horizontal_wrapped(|ui| {
            ui.strong("运动路径");
            if ui.small_button("上一帧").clicked() {
                self.selected = self.selected.saturating_sub(1);
            }
            ui.label(format!("{}/{}", self.selected + 1, count));
            if ui.small_button("下一帧").clicked() {
                self.selected = (self.selected + 1).min(count - 1);
            }
            ui.label("洋葱皮");
            ui.add(e::DragValue::new(&mut self.past).range(0..=3).prefix("前 "));
            ui.add(
                e::DragValue::new(&mut self.future)
                    .range(0..=3)
                    .prefix("后 "),
            );
            ui.add(
                e::DragValue::new(&mut self.opacity)
                    .range(0.0..=1.0)
                    .speed(0.01)
                    .prefix("透明度 "),
            );
            !ui.button("退出路径").clicked()
        })
        .inner
    }
    fn pose(base: &V, t: &V, k: &V) -> V {
        let mut o = base.clone();
        sample_track(&mut o, t, n(k, "time", 0.));
        o
    }
    pub fn preview(&self, d: &Document, f: &mut Frame) {
        let Some(t) = self.track(d) else { return };
        let keys = arr(t, "keyframes");
        let target = self.target(t);
        let Some(i) = f.objects.iter().position(|o| o["id"] == target) else {
            return;
        };
        let base = f.objects[i].clone();
        let mut ghosts = vec![];
        for (j, k) in keys
            .iter()
            .enumerate()
            .take(self.selected + self.future + 1)
            .skip(self.selected.saturating_sub(self.past))
        {
            if j == self.selected {
                continue;
            }
            f.objects[i] = Self::pose(&base, t, k);
            for (index, obj) in f.objects.iter().enumerate() {
                if !within(&f.objects, obj, target)
                    || matches!(
                        st(obj, "type"),
                        "composite" | "mask" | "light" | "audio" | "screen_effect"
                    )
                {
                    continue;
                }
                let mut ghost = obj.clone();
                ghost
                    .as_object_mut()
                    .unwrap()
                    .retain(|k, _| !matches!(k.as_str(), "parentId" | "_pivot" | "_baseFlip"));
                world_transform(&f.objects, index).apply_to(&mut ghost);
                ghost["_ghost"] = json!(if j < self.selected {
                    "#2196f3"
                } else {
                    "#4caf50"
                });
                ghost["id"] = json!(format!("_ghost{index}_{j}"));
                ghost["alpha"] = json!(self.opacity * n(obj, "alpha", 1.));
                ghost["receiveLighting"] = json!(false);
                ghosts.push(ghost);
            }
        }
        f.objects[i] = Self::pose(&base, t, &keys[self.selected]);
        f.objects.extend(ghosts);
    }
    pub fn draw(&mut self, ui: &mut Ui, rect: Rect, area: Rect, d: &mut Document) {
        let Some(t) = self.track(d) else { return };
        let Some(index) = d.objs().iter().position(|o| o["id"] == self.target(t)) else {
            return;
        };
        let base = &d.objs()[index];
        let mut parent = Aff::camera(&d.scene()["setup"]["camera"]);
        if let Some(p) = d.objs().iter().position(|o| o["id"] == base["parentId"]) {
            parent = parent.mul(world_transform(d.objs(), p));
        }
        let paint = ui.painter_at(area);
        let points = arr(t, "keyframes")
            .iter()
            .map(|k| {
                let [x, y] = parent.mul(Aff::local(&Self::pose(base, t, k))).xy(0., 0.);
                rect.min + rect.size() * vec2(x, y)
            })
            .collect::<Vec<_>>();
        let cyan = Color32::from_rgb(0, 188, 212);
        let mut curve = vec![];
        for pair in arr(t, "keyframes").windows(2) {
            let a = n(&pair[0], "time", 0.);
            let b = n(&pair[1], "time", 1.);
            for i in 0..20 {
                let mut obj = base.clone();
                sample_track(&mut obj, t, a + (b - a) * i as f32 / 20.);
                let [x, y] = parent.mul(Aff::local(&obj)).xy(0., 0.);
                curve.push(rect.min + rect.size() * vec2(x, y));
            }
        }
        curve.push(*points.last().unwrap());
        paint.extend(e::Shape::dashed_line(
            &curve,
            Stroke::new(1.5, cyan),
            6.,
            4.,
        ));
        let mut movement = None;
        for (i, pos) in points.iter().enumerate() {
            let r = Rect::from_center_size(*pos, vec2(18., 18.)).intersect(area);
            let resp = ui.interact(
                r,
                ui.scope_id().with(("motion", i)),
                e::Sense::click_and_drag(),
            );
            if resp.clicked() || resp.drag_started() {
                self.selected = i;
            }
            if resp.dragged() {
                movement = Some((i, resp.drag_delta() / rect.size()));
            }
            let active = i == self.selected;
            paint.circle_filled(
                *pos,
                if active { 7. } else { 5. },
                if active { Color32::WHITE } else { cyan },
            );
        }
        if let Some((i, delta)) = movement {
            self.selected = i;
            let inv = parent.inv();
            self.edit_selected(
                d,
                inv.0 * delta.x + inv.1 * delta.y,
                inv.3 * delta.x + inv.4 * delta.y,
                false,
            );
        }
    }
    pub fn edit_selected(&mut self, d: &mut Document, dx: f32, dy: f32, delete: bool) {
        if self.track(d).is_none() {
            return;
        }
        let Some(owner) = d.selected() else { return };
        let keys =
            d.scene_mut()["setup"]["objects"][owner]["animations"][&self.animation]["tracks"]
                [self.track]["keyframes"]
                .as_array_mut()
                .unwrap();
        self.selected = self.selected.min(keys.len() - 1);
        if delete {
            if keys.len() > 1 {
                keys.remove(self.selected);
                self.selected = self.selected.min(keys.len() - 1);
            }
            return;
        }
        let key = &mut keys[self.selected];
        for (field, change) in [("x", dx), ("y", dy)] {
            if change == 0. {
                continue;
            }
            key[field] = json!(n(key, field, 0.) + change);
            if key["out"][field].is_number() {
                key["out"][field] = json!(n(&key["out"], field, 0.) + change);
            }
        }
    }
}

/// Align transformed bounds in world space. Convert shifts back through each parent.
pub fn arrange(
    d: &mut Document,
    ids: &std::collections::BTreeSet<String>,
    axis: usize,
    mode: usize,
) -> anyhow::Result<()> {
    use anyhow::ensure;
    let objects = d.objs();
    let mut entries = vec![];
    for (i, o) in objects
        .iter()
        .enumerate()
        .filter(|(_, o)| ids.contains(st(o, "id")))
    {
        ensure!(
            !ids.iter()
                .any(|id| o["id"] != *id && within(objects, o, id)),
            "不能同时排列父组合和它的子层"
        );
        let mut low = f32::INFINITY;
        let mut high = f32::NEG_INFINITY;
        for (j, v) in objects
            .iter()
            .enumerate()
            .filter(|(_, v)| v["type"] != "composite" && within(objects, v, st(o, "id")))
        {
            let m = world_transform(objects, j);
            let w = n(v, "width", 100.) * 0.5;
            let h = n(v, "height", 100.) * 0.5;
            for (x, y) in [(-w, -h), (w, -h), (w, h), (-w, h)] {
                let pos = m.xy(x, y)[axis];
                low = low.min(pos);
                high = high.max(pos);
            }
        }
        ensure!(low.is_finite() && high.is_finite(), "组合中没有可排列图层");
        let parent = objects
            .iter()
            .position(|v| v["id"] == o["parentId"])
            .map(|j| world_transform(objects, j))
            .unwrap_or(Aff(1., 0., 0., 0., 1., 0.));
        ensure!(
            (parent.0 * parent.4 - parent.1 * parent.3).abs() > 1e-10,
            "父组合缩放为零"
        );
        entries.push((i, low, high, parent.inv()));
    }
    ensure!(
        entries.len() >= if mode == 3 { 3 } else { 2 },
        "对齐至少需要两层，分布至少需要三层"
    );
    entries.sort_by(|a, b| (a.1 + a.2).total_cmp(&(b.1 + b.2)));
    let low = entries.iter().map(|v| v.1).fold(f32::INFINITY, f32::min);
    let high = entries
        .iter()
        .map(|v| v.2)
        .fold(f32::NEG_INFINITY, f32::max);
    let first = (entries[0].1 + entries[0].2) * 0.5;
    let last = entries.last().unwrap();
    let spacing = ((last.1 + last.2) * 0.5 - first) / (entries.len() - 1) as f32;
    for (j, (i, a, b, inv)) in entries.into_iter().enumerate() {
        let shift = match mode {
            0 => low - a,
            1 => (low + high - a - b) * 0.5,
            2 => high - b,
            _ => first + spacing * j as f32 - (a + b) * 0.5,
        };
        let o = &mut d.scene_mut()["setup"]["objects"][i];
        o["x"] = json!(n(o, "x", 0.) + shift * if axis == 0 { inv.0 } else { inv.1 });
        o["y"] = json!(n(o, "y", 0.) + shift * if axis == 0 { inv.3 } else { inv.4 });
    }
    Ok(())
}
