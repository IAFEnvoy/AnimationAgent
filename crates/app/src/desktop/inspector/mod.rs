pub(in crate::desktop) mod action_controls;
pub(crate) mod captions;
pub(crate) mod curve;
mod object;
pub(crate) mod vector;
pub use object::object_panel;
mod still;
pub(super) use still::poll_still;
pub(in crate::desktop) use script::actions_panel;
mod script;
use crate::{
    document::{Document, push},
    editor::uid,
    media,
    timeline::*,
};
use anyhow::Result;
use egui::{ComboBox, DragValue, TextEdit, Ui};
pub use script::script_panel;
pub(super) mod sidebar;
use serde_json::{Value as V, json};
pub(super) fn font_picker(ui: &mut Ui, o: &mut V) {
    let mut name = st(o, "fontFamily").to_owned();
    let fonts = [
        ("", "自动选择"),
        ("LXGW WenKai", "霞鹜文楷"),
        ("Ma Shan Zheng", "马善政楷书"),
        ("ZCOOL QingKe HuangYou", "站酷庆科黄油体"),
        ("Noto Sans SC", "思源黑体（系统优先）"),
        ("Noto Serif SC", "思源宋体（系统优先）"),
    ];
    let label = fonts
        .iter()
        .find(|(family, _)| *family == name)
        .map_or("自定义", |(_, label)| *label);
    ComboBox::from_id_salt(ui.next_auto_id())
        .selected_text(label)
        .show_ui(ui, |ui| {
            for (family, label) in fonts {
                ui.selectable_value(&mut name, family.to_owned(), label);
            }
        });
    if name != st(o, "fontFamily") {
        o["fontFamily"] = json!(name);
    }
    text(ui, o, "fontFamily", "字体名称（可手动输入）", false);
}

pub(crate) fn text(ui: &mut Ui, o: &mut V, k: &str, label: &str, multi: bool) -> bool {
    ui.label(label);
    let mut v = st(o, k).to_string();
    let w = if multi {
        TextEdit::multiline(&mut v).desired_rows(3)
    } else {
        TextEdit::singleline(&mut v)
    };
    let changed = ui.add(w.desired_width(f32::INFINITY)).changed();
    if changed {
        o[k] = json!(v)
    }
    changed
}
#[allow(clippy::too_many_arguments)]
pub fn num(ui: &mut Ui, o: &mut V, k: &str, label: &str, d: f32, min: f32, max: f32, speed: f32) {
    let mut v = n(o, k, d);
    let response = ui.add(
        DragValue::new(&mut v)
            .prefix(format!("{label}  "))
            .range(min..=max)
            .speed(speed),
    );
    if response.changed() {
        o[k] = json!(v)
    }
}
pub(crate) fn check(ui: &mut Ui, o: &mut V, k: &str, label: &str, d: bool) {
    let mut b = o[k].as_bool().unwrap_or(d);
    if ui.checkbox(&mut b, label).changed() {
        o[k] = json!(b)
    }
}
pub(crate) fn color(ui: &mut Ui, o: &mut V, k: &str, label: &str) {
    let rgb = crate::render::rgb(st(o, k));
    let mut c = [rgb[0], rgb[1], rgb[2]].map(|x| (x * 255.) as u8);
    ui.horizontal(|ui| {
        ui.label(label);
        if ui.color_edit_button_srgb(&mut c).changed() {
            o[k] = json!(format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]))
        }
    });
}
pub(crate) fn choice(ui: &mut Ui, o: &mut V, k: &str, label: &str, list: &[(&str, &str)]) {
    let name = list
        .iter()
        .find(|(id, _)| *id == st(o, k))
        .map(|e| e.1)
        .unwrap_or(st(o, k))
        .to_string();
    ComboBox::from_id_salt((k, label))
        .selected_text(format!("{label}  {name}"))
        .show_ui(ui, |ui| {
            for (id, name) in list {
                if ui.selectable_label(o[k] == *id, *name).clicked() {
                    o[k] = json!(id)
                }
            }
        });
}
pub(crate) fn geometry(ui: &mut Ui, o: &mut V) {
    ui.horizontal_wrapped(|ui| {
        num(ui, o, "x", "X", 0., -99999., 99999., 1.);
        num(ui, o, "y", "Y", 0., -99999., 99999., 1.);
        num(ui, o, "scaleX", "缩放 X", 1., -100., 100., 0.01);
        num(ui, o, "scaleY", "Y", 1., -100., 100., 0.01);
        let mut degrees = n(o, "rotation", 0.).to_degrees();
        if ui
            .add(
                DragValue::new(&mut degrees)
                    .speed(0.5)
                    .prefix("旋转 ")
                    .suffix("°"),
            )
            .changed()
        {
            o["rotation"] = json!(degrees.to_radians())
        }
        num(ui, o, "alpha", "透明度", 1., 0., 1., 0.01);
    });
}
pub(super) fn camera(ui: &mut Ui, c: &mut V) {
    ui.horizontal_wrapped(|ui| {
        num(ui, c, "x", "X", 3360., -99999., 99999., 1.);
        num(ui, c, "y", "Y", 1400., -99999., 99999., 1.);
        num(ui, c, "zoom", "变焦", 1., 0.01, 30., 0.01);
    });
}
pub(crate) fn easing(ui: &mut Ui, item: &mut V) {
    choice(
        ui,
        item,
        "easing",
        "缓动",
        &[
            ("linear", "线性"),
            ("step", "阶跃"),
            ("easeIn", "加速"),
            ("easeOut", "减速"),
            ("easeInOut", "平滑"),
            ("easeInQuad", "二次加速"),
            ("easeOutQuad", "二次减速"),
            ("easeInOutQuad", "二次缓入缓出"),
            ("easeInCubic", "三次加速"),
            ("easeOutCubic", "三次减速"),
            ("easeInOutCubic", "三次缓入缓出"),
            ("easeInSine", "正弦加速"),
            ("easeOutSine", "正弦减速"),
            ("easeInOutSine", "正弦缓入缓出"),
            ("easeInElastic", "弹性进入"),
            ("easeOutElastic", "弹性退出"),
            ("easeInOutElastic", "弹性进出"),
            ("easeInBounce", "弹跳进入"),
            ("easeOutBounce", "弹跳退出"),
            ("easeInOutBounce", "弹跳进出"),
        ],
    );
}

fn section<R>(ui: &mut Ui, title: &str, open: bool, body: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    use crate::desktop::appearance;
    egui::Frame::new()
        .fill(appearance::CHROME)
        .stroke(egui::Stroke::new(1., appearance::LINE))
        .corner_radius(6)
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::CollapsingHeader::new(egui::RichText::new(title).strong())
                .default_open(open)
                .show(ui, body)
                .body_returned
        })
        .inner
}

fn mask_target(objects: &[V], mask: &V, o: &V) -> bool {
    fn owner<'a>(objects: &'a [V], o: &'a V) -> &'a str {
        let mut key = st(o, "parentId");
        for _ in 0..objects.len() {
            if key.is_empty() {
                return "";
            }
            let Some(p) = objects.iter().find(|o| o["id"] == key) else {
                break;
            };
            if p["type"] == "composite"
                && (p["compositeMode"] == "entity"
                    || p["compositeMode"] != "union" && !arr(p, "_passes").is_empty())
            {
                return key;
            }
            key = st(p, "parentId");
        }
        ""
    }
    owner(objects, mask) == owner(objects, o)
        && !matches!(st(o, "type"), "light" | "audio" | "mask" | "camera")
        && !st(o, "id").is_empty()
        && !within(objects, mask, st(o, "id"))
        && !within(objects, o, st(mask, "id"))
}
#[test]
fn mask_targets_respect_isolated_groups() {
    let mut objects = vec![
        json!({"type":"mask","id":"m"}),
        json!({"type":"composite","id":"g","compositeMode":"entity"}),
        json!({"type":"prop","id":"c","parentId":"g"}),
    ];
    assert!(!mask_target(&objects, &objects[0], &objects[0]));
    assert!(mask_target(&objects, &objects[0], &objects[1]));
    assert!(!mask_target(&objects, &objects[0], &objects[2]));
    objects[1]["compositeMode"] = json!("union");
    assert!(mask_target(&objects, &objects[0], &objects[2]));
}
