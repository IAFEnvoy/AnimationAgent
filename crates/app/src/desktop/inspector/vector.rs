use super::*;
use egui::{Color32, Sense, Stroke, pos2, vec2};

pub(crate) fn path(ui: &mut Ui, path: &mut V) {
    let closed = path["closed"] == true;
    let Some(points) = path["points"].as_array_mut() else {
        return;
    };
    if points.len() < 2 {
        return;
    }
    let len = points.len();
    let id = ui.scope_id().with("point");
    let mut selected = ui
        .data(|d| d.get_temp::<usize>(id).unwrap_or_default())
        .min(len - 1);
    let xy = |p: &V| pos2(n(p, "x", 0.), n(p, "y", 0.));
    let ctrl = |p: &V| pos2(n(p, "cx", 0.), n(p, "cy", 0.));
    let mut bounds = egui::Rect::from_two_pos(xy(&points[0]), xy(&points[1]));
    for p in &points[1..] {
        bounds.extend_with(xy(p));
        bounds.extend_with(ctrl(p));
    }
    let (rect, _) = ui.allocate_exact_size(
        vec2(ui.available_width().clamp(120., 360.), 155.),
        Sense::hover(),
    );
    let bounds = ui.data_mut(|d| {
        let key = id.with("bounds");
        if let Some(old) = d.get_temp::<egui::Rect>(key)
            && ui.input(|i| i.pointer.primary_down())
        {
            old
        } else {
            d.insert_temp(key, bounds);
            bounds
        }
    });
    let scale = ((rect.width() - 24.) / bounds.width().max(1.))
        .min((rect.height() - 24.) / bounds.height().max(1.));
    let view = |p: egui::Pos2| rect.center() + (p - bounds.center()) * scale;
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4., Color32::from_gray(26));
    for pair in points.windows(2) {
        painter.add(egui::epaint::QuadraticBezierShape::from_points_stroke(
            [view(xy(&pair[0])), view(ctrl(&pair[1])), view(xy(&pair[1]))],
            false,
            Color32::TRANSPARENT,
            Stroke::new(1.5, Color32::LIGHT_GREEN),
        ));
    }
    for (i, p) in points.iter_mut().enumerate() {
        if closed && i == len - 1 {
            continue;
        }
        let at = view(xy(p));
        let response = ui.interact(
            egui::Rect::from_center_size(at, vec2(10., 10.)),
            id.with(i),
            Sense::click_and_drag(),
        );
        if response.clicked() || response.dragged() {
            selected = i
        }
        if response.dragged() {
            let v = xy(p) + response.drag_delta() / scale;
            p["x"] = json!(v.x);
            p["y"] = json!(v.y);
        }
        painter.circle_filled(
            at,
            3.,
            if i == selected {
                Color32::YELLOW
            } else {
                Color32::WHITE
            },
        );
    }
    ui.add(
        DragValue::new(&mut selected)
            .range(0..=len - 1)
            .prefix("节点 "),
    );
    ui.data_mut(|d| d.insert_temp(id, selected));
    if selected > 0 {
        let p = &points[selected];
        let at = view(ctrl(p));
        painter.line_segment(
            [view(xy(&points[selected - 1])), at],
            Stroke::new(1., Color32::GRAY),
        );
        painter.line_segment([at, view(xy(p))], Stroke::new(1., Color32::GRAY));
        painter.circle_filled(at, 4., Color32::LIGHT_BLUE);
        let handle = ui.interact(
            egui::Rect::from_center_size(at, vec2(10., 10.)),
            id.with("control"),
            Sense::drag(),
        );
        if handle.dragged() {
            let v = ctrl(p) + handle.drag_delta() / scale;
            points[selected]["cx"] = json!(v.x);
            points[selected]["cy"] = json!(v.y);
        }
        ui.horizontal_wrapped(|ui| {
            for (k, label) in [("cx", "控制 X"), ("cy", "控制 Y")] {
                num(ui, &mut points[selected], k, label, 0., -1e6, 1e6, 0.1);
            }
        });
    }
    if !closed || selected < len - 1 {
        ui.horizontal_wrapped(|ui| {
            for k in ["x", "y"] {
                num(ui, &mut points[selected], k, k, 0., -1e6, 1e6, 0.1);
            }
        });
    }
    if closed {
        for k in ["x", "y"] {
            points[len - 1][k] = points[0][k].clone();
        }
    }
}
pub fn panel(ui: &mut Ui, v: &mut V, catalog: &V) {
    ui.collapsing("矢量路径与样式", |ui| {
        ui.label("白点为端点，选中后可拖动蓝色控制点。超出取景框的部分会裁切。");
        ui.collapsing("本地取景框", |ui| {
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
                                for (k, stop) in
                                    s["stops"].as_array_mut().into_iter().flatten().enumerate()
                                {
                                    ui.push_id(k, |ui| {
                                        color(ui, stop, "color", &format!("色标 {}", k + 1));
                                        num(ui, stop, "ratio", "位置", 0., 0., 1., 0.01);
                                        num(ui, stop, "alpha", "透明度", 1., 0., 1., 0.01);
                                    });
                                }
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
