use super::*;
use egui::{Color32, Id, Pos2, Rect, Sense, Stroke, pos2, vec2};

fn xy(p: &V) -> Pos2 {
    pos2(n(p, "x", 0.), n(p, "y", 0.))
}
fn ctrl(p: &V) -> Pos2 {
    let a = xy(p);
    pos2(n(p, "cx", a.x), n(p, "cy", a.y))
}
fn set(p: &mut V, handle: bool, v: Pos2) {
    let (x, y) = if handle { ("cx", "cy") } else { ("x", "y") };
    p[x] = json!(v.x);
    p[y] = json!(v.y);
}
fn split(points: &mut Vec<V>, end: usize) {
    let c = ctrl(&points[end]);
    let l = xy(&points[end - 1]).lerp(c, 0.5);
    let r = c.lerp(xy(&points[end]), 0.5);
    let mut mid = json!({});
    set(&mut mid, false, l.lerp(r, 0.5));
    set(&mut mid, true, l);
    set(&mut points[end], true, r);
    points.insert(end, mid);
}
fn remove(points: &mut Vec<V>, i: usize, closed: bool) {
    if points.len() <= if closed { 4 } else { 2 } {
        return;
    }
    points.remove(i);
    if closed && i == 0 {
        let first = xy(&points[0]);
        set(points.last_mut().unwrap(), false, first);
    }
}
fn handles(i: usize, len: usize, closed: bool) -> impl Iterator<Item = usize> {
    [if i == 0 && closed { len - 1 } else { i }, i + 1]
        .into_iter()
        .filter(move |&j| j > 0 && j < len)
}
fn controls(ui: &mut Ui, id: Id, path: &mut V, details: bool) {
    let closed = path["closed"] == true;
    let Some(points) = path["points"].as_array_mut() else {
        return;
    };
    let len = points.len();
    if len < 2 {
        return;
    }
    let last = len - 1 - usize::from(closed);
    let mut i = ui
        .data(|d| d.get_temp::<usize>(id).unwrap_or_default())
        .min(last);
    ui.horizontal_wrapped(|ui| {
        ui.add(DragValue::new(&mut i).range(0..=last).prefix("节点 "));
        if ui.button("插入中点").clicked() {
            i = (i + 1).min(len - 1);
            split(points, i);
        } else if ui
            .add_enabled(
                len > if closed { 4 } else { 2 },
                egui::Button::new("删除节点"),
            )
            .clicked()
        {
            remove(points, i, closed);
            i = i.min(last - 1);
        } else if ui.button("拉直").clicked() {
            for j in handles(i, len, closed) {
                let mid = xy(&points[j - 1]).lerp(xy(&points[j]), 0.5);
                set(&mut points[j], true, mid);
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(id, i));
    if details {
        let before = xy(&points[0]);
        ui.horizontal_wrapped(|ui| {
            for k in ["x", "y"] {
                num(ui, &mut points[i], k, k, 0., -1e6, 1e6, 0.1);
            }
        });
        for j in handles(i, points.len(), closed) {
            ui.push_id(j, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(if j == i || (i == 0 && j > 1) {
                        "入柄"
                    } else {
                        "出柄"
                    });
                    let c = ctrl(&points[j]);
                    for (k, v) in [("cx", c.x), ("cy", c.y)] {
                        num(ui, &mut points[j], k, k, v, -1e6, 1e6, 0.1);
                    }
                });
            });
        }
        if closed && i == 0 && xy(&points[0]) != before {
            sync_end(points);
        }
    }
}
fn sync_end(points: &mut [V]) {
    for k in ["x", "y"] {
        points.last_mut().unwrap()[k] = points[0][k].clone();
    }
}
fn overlay(
    ui: &mut Ui,
    id: Id,
    path: &mut V,
    clip: Rect,
    view: impl Fn(Pos2) -> Pos2,
    local: impl Fn(egui::Vec2) -> egui::Vec2,
) {
    let closed = path["closed"] == true;
    let Some(points) = path["points"].as_array_mut() else {
        return;
    };
    let len = points.len();
    if len < 2 {
        return;
    }
    let count = len - usize::from(closed);
    let mut i = ui
        .data(|d| d.get_temp::<usize>(id).unwrap_or_default())
        .min(count - 1);
    let painter = ui.painter_at(clip);
    for pair in points.windows(2) {
        let curve = [view(xy(&pair[0])), view(ctrl(&pair[1])), view(xy(&pair[1]))];
        if clip.intersects(Rect::from_points(&curve)) {
            painter.add(egui::epaint::QuadraticBezierShape::from_points_stroke(
                curve,
                false,
                Color32::TRANSPARENT,
                Stroke::new(1.5, Color32::LIGHT_GREEN),
            ));
        }
    }
    let before = xy(&points[0]);
    let hit = |at| Rect::from_center_size(at, vec2(12., 12.)).intersect(clip);
    for (j, p) in points.iter_mut().take(count).enumerate() {
        let at = view(xy(p));
        let rect = hit(at);
        if !rect.is_positive() {
            continue;
        }
        let r = ui.interact(rect, id.with(j), Sense::click_and_drag());
        if r.clicked() || r.dragged_by(egui::PointerButton::Primary) {
            i = j;
        }
        if r.dragged_by(egui::PointerButton::Primary) {
            let v = xy(p) + local(r.drag_delta());
            set(p, false, v);
        }
        painter.circle_filled(
            at,
            4.,
            if i == j {
                Color32::YELLOW
            } else {
                Color32::WHITE
            },
        );
    }
    ui.data_mut(|d| d.insert_temp(id, i));
    if closed && xy(&points[0]) != before {
        sync_end(points);
    }
    for j in handles(i, len, closed) {
        let c = ctrl(&points[j]);
        let at = view(c);
        for k in [j - 1, j] {
            painter.line_segment([view(xy(&points[k])), at], Stroke::new(1., Color32::GRAY));
        }
        painter.circle_filled(at, 4., Color32::LIGHT_BLUE);
        let rect = hit(at);
        if rect.is_positive() {
            let r = ui.interact(rect, id.with(("handle", j)), Sense::drag());
            if r.dragged_by(egui::PointerButton::Primary) {
                set(&mut points[j], true, c + local(r.drag_delta()));
            }
        }
    }
}
pub(crate) fn path(ui: &mut Ui, path: &mut V) {
    let points = arr(path, "points");
    if points.len() < 2 {
        return;
    }
    let id = ui.scope_id().with("point");
    let (rect, _) = ui.allocate_exact_size(
        vec2(ui.available_width().clamp(120., 360.), 155.),
        Sense::hover(),
    );
    let key = id.with("bounds");
    let frozen = ui
        .input(|i| i.pointer.primary_down())
        .then(|| ui.data(|d| d.get_temp::<Rect>(key)))
        .flatten();
    let bounds = frozen.unwrap_or_else(|| {
        let mut b = Rect::from_two_pos(xy(&points[0]), xy(&points[1]));
        for p in &points[1..] {
            b.extend_with(xy(p));
            b.extend_with(ctrl(p));
        }
        ui.data_mut(|d| d.insert_temp(key, b));
        b
    });
    let scale = ((rect.width() - 24.) / bounds.width().max(1.))
        .min((rect.height() - 24.) / bounds.height().max(1.));
    ui.painter_at(rect)
        .rect_filled(rect, 4., Color32::from_gray(26));
    overlay(
        ui,
        id,
        path,
        rect,
        |p| rect.center() + (p - bounds.center()) * scale,
        |d| d / scale,
    );
    controls(ui, id, path, true);
}
pub fn panel(ui: &mut Ui, v: &mut V, catalog: &V) {
    ui.collapsing("矢量路径与样式", |ui| {
        ui.label("白点为端点，选中后可拖动蓝色控制点。超出取景框的部分会裁切。");
        ui.collapsing("本地取景框", |ui| {
            if ui
                .button("适配全部姿态")
                .on_hover_text("重新取景，保持对象外框尺寸不变")
                .clicked()
            {
                fit(v);
            }
            for k in ["x", "y", "w", "h"] {
                num(
                    ui,
                    v,
                    k,
                    k,
                    0.,
                    if matches!(k, "w" | "h") { 0.1 } else { -1e6 },
                    1e6,
                    0.1,
                );
            }
        });
        let count = arr(v, "frames").len();
        for (i, frame) in v["frames"].as_array_mut().into_iter().flatten().enumerate() {
            ui.collapsing(format!("形状关键姿态 {}", i + 1), |ui| {
                if i + 1 < count {
                    ui.collapsing("形状提示点与对应段", |ui| {
                        if frame["segments"].is_array() {
                            check(ui, frame, "useSegments", "优先使用源工程对应段", true);
                            ui.label("改动关键轮廓或提示点后，关闭此项可重新配对。");
                            for (j, seg) in frame["segments"]
                                .as_array_mut()
                                .unwrap()
                                .iter_mut()
                                .enumerate()
                            {
                                ui.collapsing(format!("对应段 {}", j + 1), |ui| {
                                    ui.collapsing("起始", |ui| path(ui, &mut seg["a"]));
                                    ui.collapsing("结束", |ui| path(ui, &mut seg["b"]));
                                });
                            }
                        }
                        let mut remove = None;
                        for (j, h) in frame["hints"]
                            .as_array_mut()
                            .into_iter()
                            .flatten()
                            .enumerate()
                        {
                            ui.push_id(j, |ui| {
                                ui.label(format!("提示点 {}", n(h, "key", j as f32)));
                                ui.horizontal_wrapped(|ui| {
                                    for (key, label) in
                                        [("x", "起 X"), ("y", "起 Y"), ("u", "终 X"), ("v", "终 Y")]
                                    {
                                        num(ui, h, key, label, 0., -1e6, 1e6, 0.1);
                                    }
                                });
                                if ui.small_button("删除提示点").clicked() {
                                    remove = Some(j)
                                }
                            });
                        }
                        if let Some(j) = remove {
                            frame["hints"].as_array_mut().unwrap().remove(j);
                        }
                        if ui.button("添加提示点").clicked() {
                            let key = arr(frame, "hints").len();
                            push(frame, "hints", json!({"key":key,"x":0,"y":0,"u":0,"v":0}));
                            frame["useSegments"] = json!(false);
                        }
                    });
                }
                for (j, s) in frame["styles"]
                    .as_array_mut()
                    .into_iter()
                    .flatten()
                    .enumerate()
                {
                    let stroke = s["stroke"] == true;
                    ui.collapsing(
                        format!("{} {}", if stroke { "描边" } else { "填色" }, j + 1),
                        |ui| {
                            if stroke {
                                choice(
                                    ui,
                                    s,
                                    "brush",
                                    "笔刷",
                                    &[
                                        ("SolidStroke", "实线"),
                                        ("DashedStroke", "虚线"),
                                        ("DottedStroke", "点线"),
                                        ("RaggedStroke", "粗糙线"),
                                        ("HatchedStroke", "排线"),
                                        ("StippleStroke", "散点"),
                                    ],
                                );
                                match st(s, "brush") {
                                    "DashedStroke" => {
                                        num(ui, s, "dash", "线段", 6., 0.25, 300., 0.1);
                                        num(ui, s, "gap", "间隔", 6., 0.25, 300., 0.1);
                                    }
                                    "DottedStroke" => {
                                        num(ui, s, "spacing", "点距", 5., 0.25, 300., 0.1)
                                    }
                                    "RaggedStroke" | "HatchedStroke" | "StippleStroke" => {
                                        num(ui, s, "spacing", "间距", 4., 0.5, 300., 0.1);
                                        num(ui, s, "roughness", "扰动", 0.6, 0., 2., 0.01);
                                    }
                                    _ => {}
                                }
                                num(ui, s, "weight", "线宽", 1., 0.05, 1024., 0.1);
                                choice(
                                    ui,
                                    s,
                                    "caps",
                                    "端点",
                                    &[("round", "圆形"), ("none", "平头"), ("square", "方形")],
                                );
                                choice(
                                    ui,
                                    s,
                                    "joints",
                                    "连接",
                                    &[("round", "圆角"), ("miter", "尖角"), ("bevel", "斜角")],
                                );
                            }
                            if s["kind"] == "BitmapFill" {
                                let choices = arr(catalog, "props")
                                    .iter()
                                    .filter(|a| !st(a, "url").is_empty())
                                    .map(|a| (st(a, "id"), st(a, "name")))
                                    .collect::<Vec<_>>();
                                choice(ui, s, "refId", "填充素材", &choices);
                                check(ui, s, "clip", "限制到原图边界（关闭则平铺）", false);
                                check(ui, s, "smooth", "平滑采样", false);
                                num(ui, s, "alpha", "透明度", 1., 0., 1., 0.01);
                                ui.collapsing("纹理矩阵", |ui| {
                                    for k in ["a", "b", "c", "d", "tx", "ty"] {
                                        num(
                                            ui,
                                            &mut s["matrix"],
                                            k,
                                            k,
                                            0.,
                                            -1e6,
                                            1e6,
                                            if k.len() == 1 { 0.01 } else { 0.25 },
                                        );
                                    }
                                });
                            } else if s["kind"] == "SolidColor" {
                                color(ui, s, "color", "颜色");
                                num(ui, s, "alpha", "透明度", 1., 0., 1., 0.01);
                            } else {
                                choice(
                                    ui,
                                    s,
                                    "kind",
                                    "渐变",
                                    &[("LinearGradient", "线性"), ("RadialGradient", "径向")],
                                );
                                choice(
                                    ui,
                                    s,
                                    "spread",
                                    "延伸",
                                    &[("pad", "边缘"), ("reflect", "镜像"), ("repeat", "重复")],
                                );
                                if s["kind"] == "RadialGradient" {
                                    num(ui, s, "focal", "焦点", 0., -0.999, 0.999, 0.01);
                                }
                                gradient(ui, s);
                                ui.collapsing("渐变矩阵", |ui| {
                                    for k in ["a", "b", "c", "d", "tx", "ty"] {
                                        num(ui, &mut s["matrix"], k, k, 0., -1e6, 1e6, 0.001);
                                    }
                                });
                            }
                            for (k, p) in
                                s["paths"].as_array_mut().into_iter().flatten().enumerate()
                            {
                                ui.collapsing(format!("轮廓 {}", k + 1), |ui| path(ui, p));
                            }
                        },
                    );
                }
            });
        }
    });
}

#[derive(Clone, Copy)]
pub(crate) struct CanvasPath {
    id: Id,
    indices: [usize; 3],
}
impl CanvasPath {
    fn path(self, v: &mut V) -> &mut V {
        let [f, s, p] = self.indices;
        &mut v["frames"][f]["styles"][s]["paths"][p]
    }
    pub(crate) fn draw(
        self,
        ui: &mut Ui,
        v: &mut V,
        clip: Rect,
        stage: Rect,
        m: crate::render::Aff,
    ) {
        let det = m.0 * m.4 - m.1 * m.3;
        if !det.is_finite() || det.abs() < 1e-14 || !stage.is_positive() {
            return;
        }
        let inv = m.inv();
        let origin = pos2(n(v, "x", 0.), n(v, "y", 0.));
        let size = vec2(n(v, "w", 1.).max(0.01), n(v, "h", 1.).max(0.01));
        overlay(
            ui,
            self.id,
            self.path(v),
            clip,
            |p| {
                let q = (p - origin) / size - vec2(0.5, 0.5);
                stage.min + egui::Vec2::from(m.xy(q.x, q.y)) * stage.size()
            },
            |delta| {
                let d = delta / stage.size();
                vec2(inv.0 * d.x + inv.1 * d.y, inv.3 * d.x + inv.4 * d.y) * size
            },
        );
    }
}
pub(crate) fn canvas_tools(ui: &mut Ui, id: Id, v: &mut V) -> Option<CanvasPath> {
    let (mut enabled, mut indices) =
        ui.data(|d| d.get_temp::<(bool, [usize; 3])>(id).unwrap_or_default());
    let result = ui
        .horizontal_wrapped(|ui| {
            ui.toggle_value(&mut enabled, "编辑矢量");
            if !enabled {
                return None;
            }
            let mut item = &*v;
            for (idx, (key, label)) in
                indices
                    .iter_mut()
                    .zip([("frames", "姿态"), ("styles", "样式"), ("paths", "轮廓")])
            {
                let items = arr(item, key);
                let Some(last) = items.len().checked_sub(1) else {
                    ui.label("无可编辑轮廓");
                    return None;
                };
                *idx = (*idx).min(last);
                if last > 0 {
                    ui.add(
                        DragValue::new(idx)
                            .range(0..=last)
                            .prefix(format!("{label} ")),
                    );
                }
                item = &items[*idx];
            }
            if indices[0] != 0 {
                ui.label("仅叠加所选姿态轮廓");
            }
            let target = CanvasPath {
                id: id.with(indices),
                indices,
            };
            controls(ui, target.id, target.path(v), false);
            Some(target)
        })
        .inner;
    ui.data_mut(|d| d.insert_temp(id, (enabled, indices)));
    result
}

fn fit(v: &mut V) {
    let mut bounds = Rect::NOTHING;
    for frame in arr(v, "frames") {
        for style in arr(frame, "styles") {
            let mut b = Rect::NOTHING;
            for path in arr(style, "paths") {
                for pair in arr(path, "points").windows(2) {
                    let (a, c, z) = (xy(&pair[0]), ctrl(&pair[1]), xy(&pair[1]));
                    b.extend_with(a);
                    b.extend_with(z);
                    for axis in 0..2 {
                        let t = (a[axis] - c[axis]) / (a[axis] - 2. * c[axis] + z[axis]);
                        if t > 0. && t < 1. {
                            b.extend_with(a.lerp(c, t).lerp(c.lerp(z, t), t));
                        }
                    }
                }
            }
            let weight = if style["stroke"] == true {
                n(style, "weight", 1.).max(0.)
            } else {
                0.
            };
            bounds = bounds.union(b.expand(1. + weight * 0.5));
        }
    }
    if bounds.is_positive() && bounds.is_finite() {
        for (key, value) in [
            ("x", bounds.min.x),
            ("y", bounds.min.y),
            ("w", bounds.width()),
            ("h", bounds.height()),
        ] {
            v[key] = json!(value);
        }
    }
}
fn sample(stops: &[V], t: f32) -> ([u8; 3], f32) {
    let Some(first) = stops.first() else {
        return ([0; 3], 1.);
    };
    let i = stops.partition_point(|s| n(s, "ratio", 0.) <= t);
    let a = stops.get(i.saturating_sub(1)).unwrap_or(first);
    let b = stops.get(i).unwrap_or(a);
    let x = n(a, "ratio", 0.);
    let u = ((t - x) / (n(b, "ratio", 0.) - x).max(1e-6)).clamp(0., 1.);
    let (l, r) = (
        crate::render::rgb(st(a, "color")),
        crate::render::rgb(st(b, "color")),
    );
    (
        [0, 1, 2].map(|k| ((l[k] * (1. - u) + r[k] * u) * 255.).round() as u8),
        n(a, "alpha", 1.) * (1. - u) + n(b, "alpha", 1.) * u,
    )
}
fn add_stop(stops: &mut Vec<V>, t: f32) {
    let ([r, g, b], alpha) = sample(stops, t);
    let i = stops.partition_point(|s| n(s, "ratio", 0.) <= t);
    stops.insert(
        i,
        json!({"color":format!("#{r:02x}{g:02x}{b:02x}"),"alpha":alpha,"ratio":t}),
    );
}
fn gradient(ui: &mut Ui, s: &mut V) {
    let Some(stops) = s["stops"].as_array_mut() else {
        return;
    };
    let (bar, response) =
        ui.allocate_exact_size(vec2(ui.available_width().max(32.), 24.), Sense::click());
    let mut sorted = stops.clone();
    sorted.sort_by(|a, b| n(a, "ratio", 0.).total_cmp(&n(b, "ratio", 0.)));
    for i in 0..96 {
        let t = i as f32 / 96.;
        let ([r, g, b], a) = sample(&sorted, t);
        ui.painter().rect_filled(
            Rect::from_min_size(
                bar.min + vec2(t * bar.width(), 0.),
                vec2(bar.width() / 96. + 0.5, bar.height()),
            ),
            0.,
            Color32::from_rgba_unmultiplied(r, g, b, (a * 255.) as u8),
        );
    }
    let ratio = |p: Pos2| ((p.x - bar.left()) / bar.width()).clamp(0., 1.);
    let mut remove = None;
    let can_remove = stops.len() > 2;
    ui.label("点击渐变条添加色标，拖动圆点调整位置");
    for (k, stop) in stops.iter_mut().enumerate() {
        ui.push_id(k, |ui| {
            let at = bar.left_bottom() + vec2(n(stop, "ratio", 0.) * bar.width(), 0.);
            ui.painter().circle_filled(at, 5., Color32::WHITE);
            ui.painter()
                .circle_stroke(at, 5., Stroke::new(1., Color32::BLACK));
            let drag = ui.interact(
                Rect::from_center_size(at, vec2(12., 12.)),
                ui.scope_id().with("stop"),
                Sense::click_and_drag(),
            );
            if drag.dragged()
                && let Some(p) = drag.interact_pointer_pos()
            {
                stop["ratio"] = json!(ratio(p));
            }
            color(ui, stop, "color", &format!("色标 {}", k + 1));
            ui.horizontal_wrapped(|ui| {
                num(ui, stop, "ratio", "位置", 0., 0., 1., 0.01);
                num(ui, stop, "alpha", "透明度", 1., 0., 1., 0.01);
                if ui
                    .add_enabled(can_remove, egui::Button::new("删除色标"))
                    .clicked()
                {
                    remove = Some(k);
                }
            });
        });
    }
    if let Some(k) = remove {
        stops.remove(k);
    }
    if response.clicked()
        && let Some(p) = response.interact_pointer_pos()
    {
        add_stop(&mut sorted, ratio(p));
        *stops = sorted;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_keeps_quadratic_and_both_tangents() {
        let mut p = vec![json!({"x":0,"y":0}), json!({"cx":4,"cy":8,"x":8,"y":0})];
        split(&mut p, 1);
        assert_eq!(xy(&p[1]), pos2(4., 4.));
        assert_eq!(ctrl(&p[1]), pos2(2., 4.));
        assert_eq!(ctrl(&p[2]), pos2(6., 4.));
        remove(&mut p, 1, false);
        remove(&mut p, 0, false);
        assert_eq!(p.len(), 2);
    }
    #[test]
    fn closed_seam_has_two_handles_and_minimum_three_vertices() {
        let mut p = vec![
            json!({"x":0,"y":0}),
            json!({"x":2,"y":0}),
            json!({"x":2,"y":2}),
            json!({"x":0,"y":2}),
            json!({"x":0,"y":0,"cx":0,"cy":1}),
        ];
        remove(&mut p, 0, true);
        remove(&mut p, 0, true);
        assert_eq!(p.len(), 4);
        assert_eq!(xy(&p[0]), xy(&p[3]));
        assert_eq!(ctrl(&p[3]), pos2(0., 1.));
        assert_eq!(handles(0, p.len(), true).collect::<Vec<_>>(), vec![3, 1]);
    }
    #[test]
    fn framing_includes_extrema_stroke_and_other_poses() {
        let mut v = json!({"frames":[{"styles":[{"stroke":true,"weight":4,"paths":[{"points":[{"x":0,"y":0},{"cx":4,"cy":8,"x":8,"y":0}]}]}]},{"styles":[{"paths":[{"points":[{"x":12,"y":0},{"x":20,"y":0}]}]}]}]});
        fit(&mut v);
        assert_eq!(n(&v, "x", 0.), -3.);
        assert_eq!(n(&v, "w", 0.), 24.);
        assert_eq!(n(&v, "h", 0.), 10.);
    }
    #[test]
    fn inserted_stop_interpolates_opacity_and_color() {
        let mut stops = vec![
            json!({"ratio":0,"color":"#000000","alpha":0}),
            json!({"ratio":1,"color":"#ffffff"}),
        ];
        add_stop(&mut stops, 0.5);
        assert_eq!(stops[1]["color"], "#808080");
        assert_eq!(n(&stops[1], "alpha", 0.), 0.5);
    }

    #[test]
    fn canvas_drag_inverts_rotation_and_nonuniform_stage() {
        use egui::{Event, PointerButton};
        let mut v = json!({"x":-50,"y":-50,"w":100,"h":100,"frames":[{"styles":[{"paths":[{"points":[{"x":0,"y":0},{"cx":20,"cy":20,"x":40,"y":0}]}]}]}]});
        let target = CanvasPath {
            id: Id::unique("vector-drag"),
            indices: [0; 3],
        };
        let ctx = egui::Context::default();
        let area = Rect::from_min_size(Pos2::ZERO, vec2(800., 400.));
        let start = area.center();
        let end = start + vec2(-40., 40.);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Default::default(),
        };
        for events in [
            vec![],
            vec![Event::PointerMoved(start), button(start, true)],
            vec![Event::PointerMoved(end)],
            vec![button(end, false)],
        ] {
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(area),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let _ = ui.interact(area, Id::unique("stage"), Sense::click_and_drag());
                    target.draw(
                        ui,
                        &mut v,
                        area,
                        area,
                        crate::render::Aff(0., -0.5, 0.5, 0.5, 0., 0.5),
                    );
                },
            );
        }
        assert!(xy(&target.path(&mut v)["points"][0]).distance(pos2(20., 10.)) < 0.001);
    }
}
