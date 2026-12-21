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
    draft: Option<MotionPreview>,
    grab: Option<(usize, usize, f32, Aff)>,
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
            draft: None,
            grab: None,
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
        if let Some(preview) = &self.draft {
            if !crate::motion::canvas_current(ui.ctx(), d, &preview.token) {
                return false;
            }
            return ui
                .horizontal_wrapped(|ui| {
                    ui.strong("动画草稿预览");
                    ui.label(format!("{:.0} ms", preview.time));
                    if preview.curve {
                        ui.add(
                            e::DragValue::new(&mut self.past)
                                .range(0..=3)
                                .prefix("洋葱皮前 "),
                        );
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
                    }
                    !ui.small_button("退出预览").clicked()
                })
                .inner;
        }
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
        if let Some(preview) = &self.draft {
            *f = motion_frame(
                d,
                &self.owner,
                &preview.animation,
                &preview.excluded,
                preview.time,
            );
            if preview.curve {
                self.ghosts(d, f, preview);
            }
            return;
        }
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
        f.objects[i] = Self::pose(&base, t, &keys[self.selected.min(keys.len() - 1)]);
        f.objects.extend(ghosts);
    }
    pub fn draw(&mut self, ui: &mut Ui, rect: Rect, area: Rect, d: &mut Document) {
        if self.draft.is_some() {
            self.draw_draft(ui, rect, area, d);
            return;
        }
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
        if self.draft.is_some() || self.track(d).is_none() {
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

#[derive(Clone)]
pub(super) struct MotionPreview {
    pub token: String,
    pub revision: u64,
    pub animation: V,
    pub excluded: std::collections::BTreeSet<usize>,
    pub time: f32,
    pub curve: bool,
}
impl std::fmt::Debug for MotionPreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("MotionPreview")
            .field(&self.token)
            .field(&self.revision)
            .field(&self.excluded)
            .field(&self.time)
            .field(&self.curve)
            .finish()
    }
}

pub(super) fn target<'a>(owner: &'a str, t: &'a V) -> &'a str {
    match st(t, "targetObjectId") {
        "" | "_self" => owner,
        id => id,
    }
}

pub(super) fn track_ms(p: &V, objects: &[V], owner: &str, a: &V, t: &V) -> f32 {
    let q = &t["effectParams"];
    let kind = q["type"].as_str().unwrap_or(st(t, "effectType"));
    let duration = if t["trackType"] == "effect" {
        n(
            q,
            "duration",
            n(
                t,
                "duration",
                n(
                    a,
                    "duration",
                    crate::effects::builtin(kind)
                        .and_then(|b| b.duration)
                        .unwrap_or(1000) as f32,
                ),
            ),
        )
    } else if t["trackType"] == "frame_sequence" {
        let id = target(owner, t);
        let Some(mut o) = objects.iter().find(|o| o["id"] == id).cloned() else {
            return 1000.;
        };
        if !st(t, "assetId").is_empty() {
            o["refId"] = t["assetId"].clone();
        }
        let mat = crate::render::material(p, &o);
        let count = arr(mat, "frames").len();
        if count > 0 {
            1000. * count as f32 / n(t, "fps", n(mat, "fps", 25.)).max(1.)
        } else {
            n(t, "duration", n(a, "duration", 1000.))
        }
    } else {
        n(t, "duration", n(q, "duration", n(a, "duration", 1000.)))
    };
    if duration.is_finite() {
        duration.max(1.)
    } else {
        1000.
    }
}

/// Isolate the edited clip but reuse the engine for ordering, transforms, sprites and FX.
fn motion_frame(
    d: &Document,
    owner: &str,
    a: &V,
    excluded: &std::collections::BTreeSet<usize>,
    time: f32,
) -> Frame {
    let mut scene = json!({"setup":d.scene()["setup"],"script":[]});
    let mut clip = a.clone();
    if let Some(map) = clip.as_object_mut() {
        map.remove("aaClock"); // workbench cursor is local clip time, not a parent symbol clock
        map.remove("timingMode");
    }
    clip["name"] = json!("_workbench_preview");
    clip["loop"] = json!(false);
    clip["fillMode"] = json!("forwards");
    // Mute rather than remove to preserve effect-slot identity during scrubbing.
    for (i, t) in clip["tracks"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .enumerate()
    {
        if excluded.contains(&i) {
            t["aaMuted"] = json!(true);
        }
    }
    for object in scene["setup"]["objects"]
        .as_array_mut()
        .into_iter()
        .flatten()
    {
        if object["id"] == owner {
            object["animations"] = json!({"_workbench_preview":clip});
            object["initialAnimations"] = json!([{"name":"_workbench_preview"}]);
        } else {
            object["initialAnimations"] = json!([]);
        }
    }
    let mut frame = evaluate(d.root(), &d.p, &scene, time, false);
    // The renderer otherwise advances animated materials using the scene time,
    // even if their sequence track was excluded from this preview.
    for object in &mut frame.objects {
        if !object["_frameTime"].is_number() {
            object["_frameTime"] = json!(0);
        }
    }
    frame
}

pub(super) fn exact_key(t: &V, ms: f32, length: f32) -> Option<usize> {
    arr(t, "keyframes")
        .iter()
        .position(|k| (n(k, "time", 0.) - ms / length).abs() < 0.0001)
}

pub(super) fn translate_key(k: &mut V, dx: f32, dy: f32) {
    for (field, delta) in [("x", dx), ("y", dy)] {
        if delta == 0. {
            continue;
        }
        k[field] = json!(n(k, field, 0.) + delta);
        if k["out"][field].is_number() {
            k["out"][field] = json!(n(&k["out"], field, 0.) + delta);
        }
    }
}

fn parent_camera(f: &Frame, i: usize) -> Aff {
    let camera = Aff::camera(&f.camera);
    f.objects
        .iter()
        .position(|o| o["id"] == f.objects[i]["parentId"])
        .map_or(camera, |j| camera.mul(world_transform(&f.objects, j)))
}

fn matched_track(a: &V, active: usize, owner: &str, objects: &[V], hit: &V) -> Option<usize> {
    let find = |id| {
        let tracks = arr(a, "tracks");
        let matches = |t: &V| t["trackType"] == "transform" && target(owner, t) == id;
        if tracks.get(active).is_some_and(matches) {
            Some(active)
        } else {
            tracks.iter().position(matches)
        }
    };
    let mut part = hit;
    for _ in 0..objects.len() {
        if let Some(track) = find(st(part, "id")) {
            return Some(track);
        }
        let parent = st(part, "parentId");
        if parent.is_empty() {
            break;
        }
        part = objects.iter().find(|o| o["id"] == parent)?;
    }
    None
}

impl PathEditor {
    pub(super) fn set_draft(&mut self, track: usize, preview: MotionPreview) {
        if self.draft.as_ref().is_none_or(|p| p.token != preview.token) {
            self.grab = None;
        }
        self.track = track;
        self.draft = Some(preview);
    }
    fn ghosts(&self, d: &Document, f: &mut Frame, p: &MotionPreview) {
        let t = &p.animation["tracks"][self.track];
        if t["trackType"] != "transform" || p.excluded.contains(&self.track) || t["aaMuted"] == true
        {
            return;
        }
        let len = track_ms(&d.p, d.objs(), &self.owner, &p.animation, t);
        let target = target(&self.owner, t);
        let keys = arr(t, "keyframes");
        let split = keys.partition_point(|k| n(k, "time", 0.) * len < p.time);
        let after = split + usize::from(exact_key(t, p.time, len) == Some(split));
        for (indices, color) in [
            (split.saturating_sub(self.past)..split, "#2196f3"),
            (after..(after + self.future).min(keys.len()), "#4caf50"),
        ] {
            for j in indices {
                let ms = n(&keys[j], "time", 0.) * len;
                if (ms - p.time).abs() < len * 0.0001 {
                    continue;
                }
                let frame = motion_frame(d, &self.owner, &p.animation, &p.excluded, ms);
                for (i, o) in frame
                    .objects
                    .iter()
                    .enumerate()
                    .filter(|(_, o)| within(&frame.objects, o, target))
                {
                    if matches!(
                        st(o, "type"),
                        "composite" | "mask" | "light" | "audio" | "screen_effect"
                    ) {
                        continue;
                    }
                    let mut ghost = o.clone();
                    ghost
                        .as_object_mut()
                        .unwrap()
                        .retain(|k, _| !matches!(k.as_str(), "parentId" | "_pivot" | "_baseFlip"));
                    world_transform(&frame.objects, i).apply_to(&mut ghost);
                    ghost["id"] = json!(format!("_motion_ghost_{i}_{j}"));
                    ghost["_ghost"] = json!(color);
                    ghost["alpha"] = json!(self.opacity * n(o, "alpha", 1.));
                    ghost["receiveLighting"] = json!(false);
                    f.objects.push(ghost);
                }
            }
        }
    }
    fn draw_draft(&mut self, ui: &mut Ui, rect: Rect, area: Rect, d: &mut Document) {
        if !ui.is_enabled() || rect.width() <= 0. || rect.height() <= 0. {
            return;
        }
        let Some(p) = self.draft.as_ref() else { return };
        let id = ui
            .scope_id()
            .with(("motion draft canvas", &p.token, &self.animation));
        let response = ui.interact(rect.intersect(area), id, e::Sense::click_and_drag());
        let t = &p.animation["tracks"][self.track];
        let mut hover_key = false;
        let mut direct = None;
        if p.curve
            && t["trackType"] == "transform"
            && !p.excluded.contains(&self.track)
            && t["aaMuted"] != true
        {
            let frame = motion_frame(d, &self.owner, &p.animation, &p.excluded, p.time);
            if let Some(i) = frame
                .objects
                .iter()
                .position(|o| o["id"] == target(&self.owner, t))
                && let Some(base) = d.objs().iter().find(|o| o["id"] == frame.objects[i]["id"])
            {
                let parent = parent_camera(&frame, i);
                let point = |u| {
                    let mut pose = base.clone();
                    sample_track(&mut pose, t, u);
                    let [x, y] = parent.mul(Aff::local(&pose)).xy(0., 0.);
                    rect.min + rect.size() * vec2(x, y)
                };
                let keys = arr(t, "keyframes");
                let length = track_ms(&d.p, d.objs(), &self.owner, &p.animation, t);
                let paint = ui.painter_at(area);
                let cyan = Color32::from_rgb(0, 188, 212);
                let mut curve = vec![];
                for span in keys.windows(2) {
                    let a = n(&span[0], "time", 0.);
                    let b = n(&span[1], "time", 0.);
                    curve.extend((0..20).map(|j| point(a + (b - a) * j as f32 / 20.)));
                }
                if let Some(last) = keys.last() {
                    curve.push(point(n(last, "time", 0.)));
                }
                if curve.len() > 1 {
                    paint.extend(e::Shape::dashed_line(
                        &curve,
                        Stroke::new(1.5, cyan),
                        6.,
                        4.,
                    ));
                }
                for (k, key) in keys.iter().enumerate() {
                    let u = n(key, "time", 0.);
                    let pos = point(u);
                    if !area.contains(pos) {
                        continue;
                    }
                    let handle = ui.interact(
                        Rect::from_center_size(pos, vec2(17., 17.)),
                        id.with((self.track, k)),
                        e::Sense::click_and_drag(),
                    );
                    hover_key |=
                        handle.is_pointer_button_down_on() || handle.clicked() || handle.dragged();
                    paint.circle_filled(
                        pos,
                        5.,
                        if exact_key(t, p.time, length) == Some(k) {
                            Color32::WHITE
                        } else {
                            cyan
                        },
                    );
                    if handle.clicked() || handle.drag_started() {
                        crate::motion::canvas_select(
                            ui,
                            d,
                            &p.token,
                            &self.animation,
                            Some((self.track, Some(k))),
                            u * length,
                        );
                    }
                    if handle.dragged() {
                        direct = Some((self.track, k, u * length, parent, handle.drag_delta()));
                    }
                }
            }
        }
        if !hover_key
            && (response.clicked() || response.drag_started_by(e::PointerButton::Primary))
            && let Some(pos) = ui
                .input(|i| i.pointer.press_origin())
                .or(response.interact_pointer_pos())
        {
            let f = motion_frame(d, &self.owner, &p.animation, &p.excluded, p.time);
            let cam = Aff::camera(&f.camera);
            let local = (pos - rect.min) / rect.size();
            let hit = f.objects.iter().enumerate().rev().find(|(i, o)| {
                if o["spawned"] == false
                    || matches!(
                        st(o, "type"),
                        "composite" | "mask" | "light" | "audio" | "screen_effect"
                    )
                    || n(o, "alpha", 1.) <= 0.
                {
                    return false;
                }
                let world = cam.mul(world_transform(&f.objects, *i));
                if (world.0 * world.4 - world.1 * world.3).abs() <= 1e-10 {
                    return false;
                }
                let [x, y] = world.inv().xy(local.x, local.y);
                x.abs() <= n(o, "width", 100.) * 0.5 && y.abs() <= n(o, "height", 100.) * 0.5
            });
            self.grab = None;
            if let Some((_, hit)) = hit {
                // Selection only; never write interpolated poses into the scene.
                d.object = st(hit, "id").to_owned();
                if let Some(track) =
                    matched_track(&p.animation, self.track, &self.owner, &f.objects, hit)
                {
                    let t = &p.animation["tracks"][track];
                    let length = track_ms(&d.p, d.objs(), &self.owner, &p.animation, t);
                    let key = exact_key(t, p.time, length);
                    crate::motion::canvas_select(
                        ui,
                        d,
                        &p.token,
                        &self.animation,
                        Some((track, key)),
                        p.time,
                    );
                    if let Some(k) = key
                        && let Some(i) = f
                            .objects
                            .iter()
                            .position(|o| o["id"] == target(&self.owner, t))
                    {
                        self.grab = Some((track, k, p.time, parent_camera(&f, i)));
                    }
                } else {
                    crate::motion::canvas_select(ui, d, &p.token, &self.animation, None, p.time);
                }
            }
        }
        let drag = direct.or_else(|| {
            if !hover_key && response.dragged_by(e::PointerButton::Primary) {
                self.grab
                    .map(|(t, k, ms, parent)| (t, k, ms, parent, response.drag_delta()))
            } else {
                None
            }
        });
        if let Some((track, key, ms, parent, delta)) = drag
            && (parent.0 * parent.4 - parent.1 * parent.3).abs() > 1e-10
        {
            let v = delta / rect.size();
            let inv = parent.inv();
            crate::motion::canvas_edit(
                ui,
                d,
                &p.token,
                &self.animation,
                track,
                key,
                ms,
                [inv.0 * v.x + inv.1 * v.y, inv.3 * v.x + inv.4 * v.y],
            );
        }
        if response.drag_stopped() {
            self.grab = None;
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

#[cfg(test)]
mod motion_tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn subset_preview_uses_shared_clock_for_transform_visibility_and_sequence() {
        let mut d = Document::default();
        d.p = json!({"assets":{"props":[{"id":"sprite","frames":[{"url":"a"},{"url":"b"}],"fps":4}]},"episodes":[{"scenes":[{"setup":{"objects":[{"id":"o","type":"prop","refId":"sprite","x":5}],"camera":{}}}]}]});
        let a = json!({"timingMode":"tts_speech","loop":true,"tracks":[
            {"trackType":"transform","duration":1000,"keyframes":[{"time":0,"x":0},{"time":1,"x":100}]},
            {"trackType":"visibility","duration":500,"keyframes":[{"time":0,"alpha":1},{"time":1,"alpha":0}]},
            {"trackType":"frame_sequence","loop":false},
            {"trackType":"transform","aaMuted":true,"keyframes":[{"time":0,"x":1000}]}
        ]});
        assert_eq!(track_ms(&d.p, d.objs(), "o", &a, &a["tracks"][2]), 500.);
        let original = d.p.clone();
        let full = motion_frame(&d, "o", &a, &BTreeSet::new(), 250.);
        let cut = motion_frame(&d, "o", &a, &BTreeSet::from([0, 2]), 250.);
        assert_eq!(full.objects[0]["x"].as_f64(), Some(30.));
        assert_eq!(full.objects[0]["alpha"].as_f64(), Some(0.5));
        assert_eq!(crate::render::source(&d.p, &full.objects[0], &full), "b");
        assert_eq!(cut.objects[0]["x"], 5);
        assert_eq!(cut.objects[0]["alpha"].as_f64(), Some(0.5));
        assert_eq!(crate::render::source(&d.p, &cut.objects[0], &cut), "a");
        assert_eq!(d.p, original);
    }

    #[test]
    fn canvas_matches_selected_transform_and_falls_back_to_parent() {
        let objects = vec![
            json!({"id":"root"}),
            json!({"id":"hand","parentId":"root"}),
            json!({"id":"finger","parentId":"hand"}),
            json!({"id":"outside"}),
        ];
        let a = json!({"tracks":[{"trackType":"transform"},{"trackType":"visibility","targetObjectId":"hand"},{"trackType":"transform","targetObjectId":"hand"},{"trackType":"transform","targetObjectId":"hand"}]});
        assert_eq!(matched_track(&a, 0, "root", &objects, &objects[1]), Some(2));
        assert_eq!(matched_track(&a, 3, "root", &objects, &objects[1]), Some(3));
        assert_eq!(matched_track(&a, 3, "root", &objects, &objects[2]), Some(3));
        assert_eq!(matched_track(&a, 2, "root", &objects, &objects[0]), Some(0));
        assert_eq!(matched_track(&a, 2, "root", &objects, &objects[3]), None);
    }
}
