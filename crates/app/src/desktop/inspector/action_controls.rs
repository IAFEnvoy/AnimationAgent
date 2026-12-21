use super::*;

pub(in crate::desktop) fn sizes(ui: &mut Ui, o: &mut V) {
    ui.menu_button("常用字号", |ui| {
        ui.set_max_width(210.);
        ui.horizontal_wrapped(|ui| {
            for size in [
                12, 14, 16, 18, 20, 24, 28, 32, 36, 40, 48, 56, 64, 72, 96, 120, 144,
            ] {
                if ui
                    .selectable_label(n(o, "fontSize", 48.) == size as f32, size.to_string())
                    .clicked()
                {
                    o["fontSize"] = json!(size);
                    ui.close();
                }
            }
        });
    });
}
pub(in crate::desktop) const LIGHT_NAMES: [&str; 4] = ["暖色点光", "冷色环境", "烛光", "聚光灯"];
const SCREEN_NAMES: [&str; 4] = ["黑幕", "眼睛开合", "中心孔洞", "柔和光斑"];
pub(in crate::desktop) fn apply_preset(o: &mut V, label: &str) {
    let fields = match label {
        "暖色点光" => {
            json!({"lightType":"point","lightColor":"#ffcf87","lightIntensity":1.2,"lightRadius":520,"flicker":0})
        }
        "冷色环境" => {
            json!({"lightType":"ambient","lightColor":"#acccff","lightIntensity":0.72,"flicker":0})
        }
        "烛光" => {
            json!({"lightType":"point","lightColor":"#ffad52","lightIntensity":1.1,"lightRadius":310,"flicker":0.36,"flickerSpeed":0.6})
        }
        "聚光灯" => {
            json!({"lightType":"spot","lightColor":"#fffbee","lightIntensity":1.5,"lightRadius":1100,"coneAngle":52,"directionAngle":std::f32::consts::FRAC_PI_2,"flicker":0})
        }
        "黑幕" => json!({"holeShape":"rectangle","openRatio":0,"baseColor":"#000000"}),
        "眼睛开合" => {
            json!({"holeShape":"horizontal_ellipse","openRatio":0.65,"holeWidth":1850,"holeHeight":800,"feather":32,"baseColor":"#000000"})
        }
        "中心孔洞" => {
            json!({"holeShape":"circle","openRatio":1,"holeWidth":600,"holeHeight":600,"feather":15,"baseColor":"#000000"})
        }
        "柔和光斑" => {
            json!({"holeShape":"circle","openRatio":1,"holeWidth":680,"holeHeight":680,"lightMode":"soft","lightColor":"#ffdc94","lightFalloff":"smooth"})
        }
        _ => return,
    };
    if fields["lightType"].is_string() {
        o["directionMode"] = json!(if fields["lightType"] == "spot" {
            "cone"
        } else {
            "all"
        });
    } else {
        o["holeCenterX"] = json!(0);
        o["holeCenterY"] = json!(0);
        o["targetId"] = json!("");
        o["lightMode"] = json!("");
    }
    for (key, v) in fields.as_object().unwrap() {
        o[key] = v.clone();
    }
}
fn presets(ui: &mut Ui, o: &mut V, light: bool) {
    ui.menu_button(
        if light {
            "灯光预设"
        } else {
            "画面预设"
        },
        |ui| {
            for label in if light { LIGHT_NAMES } else { SCREEN_NAMES } {
                if ui.button(label).clicked() {
                    apply_preset(o, label);
                    ui.close();
                }
            }
        },
    );
}
pub(in crate::desktop) fn light(ui: &mut Ui, o: &mut V, point: bool) {
    if point {
        presets(ui, o, true);
        let previous = o["lightType"].clone();
        choice(
            ui,
            o,
            "lightType",
            "灯光类型",
            &[("point", "点光"), ("spot", "聚光"), ("ambient", "环境光")],
        );
        if o["lightType"] != previous {
            o["directionMode"] = json!(if o["lightType"] == "spot" {
                "cone"
            } else {
                "all"
            });
        }
    }
    color(ui, o, "lightColor", "光色");
    num(ui, o, "lightIntensity", "强度", 1., 0., 2., 0.01);
    num(ui, o, "lightRadius", "半径", 500., 1., 9000., 1.);
    num(ui, o, "flicker", "闪烁", 0., 0., 1., 0.01);
    num(ui, o, "flickerSpeed", "闪烁速度", 0.5, 0., 1., 0.01);
    num(ui, o, "coneAngle", "开角 °", 100., 10., 360., 1.);
    let mut deg = n(o, "directionAngle", 0.).to_degrees();
    if ui
        .add(DragValue::new(&mut deg).prefix("方向 ° ").speed(0.5))
        .changed()
    {
        o["directionAngle"] = json!(deg.to_radians());
    }
    num(ui, o, "softness", "柔化", 0.15, 0., 1., 0.01);
}
pub(in crate::desktop) fn offsets(ui: &mut Ui, q: &mut V) {
    for (k, l) in [("offsetX", "偏移 X"), ("offsetY", "偏移 Y")] {
        num(ui, q, k, l, 0., -99999., 99999., 1.);
    }
}
pub(in crate::desktop) fn screen(ui: &mut Ui, q: &mut V, opts: &[(&str, &str)], point: bool) {
    if point {
        presets(ui, q, false);
        choice(
            ui,
            q,
            "holeShape",
            "形状",
            &[
                ("circle", "圆形"),
                ("horizontal_ellipse", "横椭圆"),
                ("vertical_ellipse", "纵椭圆"),
                ("rectangle", "矩形"),
            ],
        );
        choice(ui, q, "targetId", "绑定对象", opts);
        if ui.small_button("解除绑定").clicked() {
            q["targetId"] = json!("");
        }
    }
    num(ui, q, "openRatio", "开合", 1., 0., 2., 0.01);
    color(ui, q, "baseColor", "底色");
    for (k, l, d) in [
        ("holeWidth", "宽度", 400.),
        ("holeHeight", "高度", 300.),
        ("holeCenterX", "中心 X", 0.),
        ("holeCenterY", "中心 Y", 0.),
    ] {
        num(
            ui,
            q,
            k,
            l,
            d,
            if d > 0. { 1. } else { -99999. },
            99999.,
            1.,
        );
    }
    num(ui, q, "feather", "羽化 px", 0., 0., 2000., 1.);
    offsets(ui, q);
    if point {
        choice(
            ui,
            q,
            "lightMode",
            "光斑混合",
            &[
                ("", "遮盖"),
                ("additive", "叠加 ADD"),
                ("soft", "滤色 SCREEN"),
            ],
        );
        choice(
            ui,
            q,
            "lightFalloff",
            "衰减",
            &[
                ("smooth", "平滑"),
                ("linear", "线性"),
                ("quadratic", "二次"),
            ],
        );
    }
    color(ui, q, "lightColor", "光斑色");
}
pub(in crate::desktop) fn text_style(ui: &mut Ui, q: &mut V, point: bool) {
    if point {
        text(ui, q, "content", "内容", true);
        text(ui, q, "fontFamily", "系统字体", false);
        choice(
            ui,
            q,
            "fontWeight",
            "字重",
            &[("normal", "常规"), ("bold", "粗体")],
        );
        choice(
            ui,
            q,
            "fontStyle",
            "字形",
            &[("normal", "常规"), ("italic", "斜体")],
        );
        choice(
            ui,
            q,
            "align",
            "对齐",
            &[("left", "左"), ("center", "中"), ("right", "右")],
        );
        choice(
            ui,
            q,
            "writingMode",
            "方向",
            &[("horizontal", "横排"), ("vertical", "竖排")],
        );
        check(ui, q, "wordWrap", "自动换行", true);
        check(ui, q, "dropShadow", "投影", false);
        color(ui, q, "dropShadowColor", "投影色");
        num(ui, q, "dropShadowBlur", "阴影模糊", 0., 0., 32., 0.5);
        num(ui, q, "lineHeight", "行高", 58., 1., 600., 1.);
    }
    color(ui, q, "color", "字色");
    num(ui, q, "fontSize", "字号", 48., 1., 500., 1.);
    sizes(ui, q);
    num(ui, q, "letterSpacing", "字距", 0., -10., 50., 0.2);
    color(ui, q, "stroke", "描边色");
    num(ui, q, "strokeThickness", "描边宽度", 0., 0., 10., 0.2);
}
pub(in crate::desktop) fn chain(ui: &mut Ui, q: &mut V, target: Option<&V>, objs: &[V]) {
    let Some(o) = target else {
        return;
    };
    let mut ids = objs
        .iter()
        .filter(|c| c["parentId"] == o["id"])
        .collect::<Vec<_>>();
    let source = if q["renderChain"].is_array() { &*q } else { o };
    ids.sort_by_key(|c| {
        arr(source, "renderChain")
            .iter()
            .position(|id| *id == c["id"])
            .unwrap_or(usize::MAX)
    });
    ui.collapsing("同层级绘制顺序 · 先 → 后", |ui| {
        let mut swap = None;
        for (i, c) in ids.iter().enumerate() {
            ui.push_id(i, |ui| {
                ui.horizontal(|ui| {
                    if ui.add_enabled(i > 0, egui::Button::new("↑")).clicked() {
                        swap = Some((i, i - 1));
                    }
                    if ui
                        .add_enabled(i + 1 < ids.len(), egui::Button::new("↓"))
                        .clicked()
                    {
                        swap = Some((i, i + 1));
                    }
                    ui.label(st(c, "name"));
                });
            });
        }
        if let Some((a, b)) = swap {
            ids.swap(a, b);
            q["renderChain"] = json!(ids.iter().map(|v| &v["id"]).collect::<Vec<_>>());
        }
        if ui.button("沿用布景顺序").clicked()
            && let Some(m) = q.as_object_mut()
        {
            m.remove("renderChain");
        }
    });
}
pub(in crate::desktop) fn reorder(actions: &mut [V], i: usize, dir: i32) {
    let mut ids = execution_order(actions);
    ids.retain(|&j| n(&actions[j], "slotIndex", 0.) == n(&actions[i], "slotIndex", 0.));
    if dir == 0 {
        for j in ids {
            if let Some(m) = actions[j].as_object_mut() {
                m.remove("order");
            }
        }
        return;
    }
    let Some(pos) = ids.iter().position(|&j| j == i) else {
        return;
    };
    let next = pos.saturating_add_signed(dir as isize);
    if next >= ids.len() || pos == next {
        return;
    }
    ids.swap(pos, next);
    for (rank, j) in ids.into_iter().enumerate() {
        actions[j]["order"] = json!(rank);
    }
}
#[test]
fn manual_slot_order_is_local() {
    let mut v = json!([{"type":"set_visual"},{"type":"set_transform"},{"slotIndex":1,"order":4}]);
    let a = v.as_array_mut().unwrap();
    reorder(a, 0, -1);
    assert_eq!(execution_order(a), [0, 1, 2]);
    reorder(a, 1, 0);
    assert_eq!(execution_order(a), [1, 0, 2]);
    assert_eq!(a[2]["order"], 4);
}

pub(in crate::desktop) fn time_bar(ui: &mut Ui, a: &mut V, slots: &[(f32, String)]) {
    let count = slots.len() - 1;
    let start = (n(a, "slotIndex", 0.) as usize).min(count - 1);
    let duration = a["category"] == "duration";
    let span = if duration {
        (n(a, "slotSpan", 1.) as usize).clamp(1, count - start)
    } else {
        1
    };
    let birth = a["type"] == "set_lifecycle" && a["params"]["spawned"] == true;
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(1.), 20.),
        egui::Sense::hover(),
    );
    let unit = rect.width() / count as f32;
    let mut bar = rect;
    bar.min.x += unit * start as f32;
    bar.max.x = bar.left() + unit * span as f32;
    let ink = ui.painter();
    ink.rect_filled(rect, 3., egui::Color32::from_gray(27));
    ink.rect_filled(bar, 3., egui::Color32::from_rgb(47, 96, 140));
    for i in (1..count).step_by(count.div_ceil(100)) {
        ink.vline(
            rect.left() + unit * i as f32,
            rect.y_range(),
            egui::Stroke::new(1., egui::Color32::from_white_alpha(48)),
        );
    }
    if birth || a["aaCharacter"].is_number() {
        ui.weak(if birth {
            "出生动作固定在创建槽"
        } else {
            "按字触发 · 清除字序后可拖动"
        });
        return;
    }
    let handle = (bar.width() * 0.35).min(10.);
    if duration {
        ink.rect_filled(
            egui::Rect::from_min_max(egui::pos2(bar.right() - handle, bar.top()), bar.max),
            2.,
            egui::Color32::LIGHT_BLUE,
        );
    }
    let id = ui.scope_id().with("slot-drag");
    let response = ui.interact(rect, id, egui::Sense::drag());
    if response.drag_started() {
        ui.data_mut(|m| m.remove::<(f32, usize, usize, bool)>(id));
    }
    if response.drag_started()
        && let Some(pos) = ui.input(|i| i.pointer.press_origin())
        && bar.contains(pos)
    {
        ui.data_mut(|m| {
            m.insert_temp(
                id,
                (
                    pos.x,
                    start,
                    span,
                    duration && pos.x >= bar.right() - handle,
                ),
            )
        });
    }
    if response.dragged()
        && let Some(pos) = response.interact_pointer_pos()
        && let Some((x, first, len, resize)) =
            ui.data(|m| m.get_temp::<(f32, usize, usize, bool)>(id))
    {
        if first >= count || len > count - first {
            return;
        }
        let delta = ((pos.x - x) / unit).round() as isize;
        if resize {
            a["slotSpan"] = json!(len.saturating_add_signed(delta).clamp(1, count - first));
        } else {
            a["slotIndex"] = json!(first.saturating_add_signed(delta).min(count - len));
        }
    }
    if response.drag_stopped() {
        ui.data_mut(|m| m.remove::<(f32, usize, usize, bool)>(id));
    }
    ui.weak(format!(
        "{:.0}–{:.0} ms · {}",
        slots[start].0,
        slots[start + span].0,
        slots[start].1
    ));
}
#[derive(Clone, Default)]
struct Scope {
    mode: u8,
    custom: std::collections::BTreeSet<String>,
    collapsed: std::collections::BTreeSet<String>,
}
pub(in crate::desktop) fn filter(
    ui: &mut Ui,
    actions: &[V],
    objects: &[V],
    selected: &str,
) -> Vec<usize> {
    let key = ui.scope_id().with("action-scope");
    let mut scope = ui.data(|m| m.get_temp::<Scope>(key)).unwrap_or_default();
    ui.horizontal_wrapped(|ui| {
        for (i, label) in ["全部", "活跃", "选中", "自定义"].iter().enumerate() {
            ui.selectable_value(&mut scope.mode, i as u8, *label);
        }
        if ui.small_button("清除筛选").clicked() {
            scope = Scope::default();
        }
    });
    if scope.mode == 3 {
        ui.collapsing("选择对象", |ui| {
            for o in objects {
                let id = st(o, "id");
                let mut show = scope.custom.contains(id);
                if ui.checkbox(&mut show, st(o, "name")).changed() {
                    if show {
                        scope.custom.insert(id.into());
                    } else {
                        scope.custom.remove(id);
                    }
                }
            }
        });
    }
    ui.horizontal_wrapped(|ui| {
        for o in objects.iter().filter(|o| o["type"] == "composite") {
            let id = st(o, "id");
            let folded = scope.collapsed.contains(id);
            if ui
                .selectable_label(
                    folded,
                    format!("{} {}", if folded { "▸" } else { "▾" }, st(o, "name")),
                )
                .clicked()
            {
                if folded {
                    scope.collapsed.remove(id);
                } else {
                    scope.collapsed.insert(id.into());
                }
            }
        }
    });
    let mut order = execution_order(actions);
    order.retain(|&i| {
        let key = st(&actions[i], "target");
        let Some(o) = objects.iter().find(|o| o["id"] == key) else {
            return scope.mode <= 1;
        };
        if scope
            .collapsed
            .iter()
            .any(|id| id != key && within(objects, o, id))
        {
            return false;
        }
        match scope.mode {
            1 => {
                o["spawned"] != false
                    || actions.iter().any(|a| {
                        a["target"] == key
                            && a["type"] == "set_lifecycle"
                            && a["params"]["spawned"] == true
                    })
            }
            2 => within(objects, o, selected),
            3 => scope.custom.iter().any(|id| within(objects, o, id)),
            _ => true,
        }
    });
    ui.data_mut(|m| m.insert_temp(key, scope));
    order
}
