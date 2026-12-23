use super::*;
use std::collections::BTreeSet;

const FIELDS: [(&str, &[(&str, f32)]); 5] = [
    ("位置", &[("x", 0.), ("y", 0.)]),
    ("缩放", &[("scaleX", 1.), ("scaleY", 1.)]),
    ("旋转", &[("rotation", 0.)]),
    ("不透明度", &[("alpha", 1.)]),
    ("尺寸", &[("width", 300.), ("height", 200.)]),
];
#[derive(Clone)]
struct Batch {
    ids: BTreeSet<String>,
    fields: [bool; 5],
    delta: [f32; 5],
}
impl Default for Batch {
    fn default() -> Self {
        Self {
            ids: Default::default(),
            fields: [false, true, true, true, false],
            delta: [0., 0., 0., 1., 0.],
        }
    }
}
impl Batch {
    fn targets(&self, o: &V, current: bool) -> bool {
        if self.ids.is_empty() {
            current
        } else {
            self.ids.contains(st(o, "id"))
        }
    }
}
fn properties(source: &V, fields: [bool; 5]) -> V {
    let mut out = json!({});
    for ((_, keys), enabled) in FIELDS.into_iter().zip(fields) {
        if enabled {
            for &(key, default) in keys {
                if key == "width" || key == "height" {
                    if !source[key].is_number() {
                        continue;
                    }
                }
                out[key] = if source[key].is_number() {
                    source[key].clone()
                } else {
                    json!(default)
                };
            }
        }
    }
    out
}
fn adjust(o: &mut V, [x, y, deg, factor, alpha]: [f32; 5]) {
    for (key, delta, default, lo, hi) in [
        ("x", x, 0., -99999., 99999.),
        ("y", y, 0., -99999., 99999.),
        ("rotation", deg.to_radians(), 0., f32::MIN, f32::MAX),
        ("alpha", alpha, 1., 0., 1.),
    ] {
        if delta != 0. {
            o[key] = json!((n(o, key, default) + delta).clamp(lo, hi));
        }
    }
    if factor != 1. {
        for key in ["scaleX", "scaleY"] {
            o[key] = json!((n(o, key, 1.) * factor).clamp(-100., 100.));
        }
    }
}
pub(super) fn panel(ui: &mut Ui, d: &mut Document, i: usize) {
    let clip = egui::Id::unique(("property-snapshot", &d.path));
    let id = clip.with((d.ep, d.sc, st(d.scene(), "id")));
    let mut state = ui.data(|m| m.get_temp::<Batch>(id)).unwrap_or_default();
    state
        .ids
        .retain(|key| d.objs().iter().any(|o| o["id"] == key.as_str()));
    ui.weak("独立勾选批量目标；未勾选时仅修改当前对象。使用局部坐标。");
    ui.horizontal_wrapped(|ui| {
        if ui.button("全选顶层").clicked() {
            state.ids = d
                .objs()
                .iter()
                .filter(|o| st(o, "parentId").is_empty())
                .map(|o| st(o, "id").to_owned())
                .collect();
        }
        if ui.button("清空勾选").clicked() {
            state.ids.clear();
        }
    });
    egui::ScrollArea::vertical()
        .id_salt("batch-targets")
        .max_height(112.)
        .show(ui, |ui| {
            for o in d.objs() {
                let key = st(o, "id");
                let mut yes = state.ids.contains(key);
                if ui
                    .checkbox(&mut yes, format!("{} · {}", st(o, "name"), st(o, "type")))
                    .changed()
                {
                    if yes {
                        state.ids.insert(key.to_owned());
                    } else {
                        state.ids.remove(key);
                    }
                }
            }
        });
    let count = state.ids.len().max(1);
    if ui.button("复制当前对象属性").clicked() {
        let o = &d.objs()[i];
        let data = (st(o, "name").to_owned(), properties(o, [true; 5]));
        ui.data_mut(|m| m.insert_temp(clip, data));
    }
    let mut paste = None;
    if let Some((name, source)) = ui.data(|m| m.get_temp::<(String, V)>(clip)) {
        ui.label(format!("来源：{name}（尺寸仅复制已有值）"));
        ui.horizontal_wrapped(|ui| {
            for ((label, _), enabled) in FIELDS.iter().zip(&mut state.fields) {
                ui.checkbox(enabled, *label);
            }
        });
        let patch = properties(&source, state.fields);
        if ui
            .add_enabled(
                !patch.as_object().unwrap().is_empty(),
                egui::Button::new(format!("粘贴到 {count} 个对象")),
            )
            .clicked()
        {
            paste = Some(patch);
        }
    }
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        for (value, (label, speed)) in state.delta.iter_mut().zip([
            ("ΔX ", 1.),
            ("ΔY ", 1.),
            ("Δ角度° ", 0.5),
            ("缩放倍数 ", 0.01),
            ("Δ不透明度 ", 0.01),
        ]) {
            ui.add(DragValue::new(value).prefix(label).speed(speed));
        }
    });
    let apply = ui.button(format!("调整 {count} 个对象")).clicked();
    if apply || paste.is_some() {
        for (j, o) in d.scene_mut()["setup"]["objects"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .enumerate()
        {
            if !state.targets(o, j == i) {
                continue;
            }
            if let Some(patch) = &paste {
                for (k, v) in patch.as_object().unwrap() {
                    o[k.as_str()] = v.clone();
                }
            } else {
                adjust(o, state.delta);
            }
        }
        state.delta = Batch::default().delta;
    }
    ui.data_mut(|m| m.insert_temp(id, state));
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checked_targets_replace_current() {
        let mut state = Batch::default();
        let a = json!({"id":"a"});
        let b = json!({"id":"b"});
        assert!(state.targets(&a, true));
        assert!(!state.targets(&b, false));
        state.ids.insert("b".into());
        assert!(!state.targets(&a, true));
        assert!(state.targets(&b, false));
    }
    #[test]
    fn patch_is_selective() {
        let o = json!({"id":"a","parentId":"p","x":4,"width":20,"text":"foo"});
        assert_eq!(
            properties(&o, [true, false, false, false, true]),
            json!({"x":4,"y":0.0,"width":20})
        );
    }
    #[test]
    fn relative_edits_preserve_mirror_and_clamp() {
        let mut o = json!({"scaleX":-2,"x":5});
        adjust(&mut o, [2., 0., 90., 2., -2.]);
        assert_eq!(o["scaleX"], -4.);
        assert_eq!(o["x"], 7.);
        assert_eq!(o["alpha"], 0.);
        assert!(o.get("y").is_none());
        assert!((n(&o, "rotation", 0.) - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
    }
}
