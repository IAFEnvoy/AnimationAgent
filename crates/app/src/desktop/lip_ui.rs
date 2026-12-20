use super::*;
const POSES: &[(&str, &str)] = &[
    ("rest", "待机"),
    ("open", "张嘴"),
    ("wide", "横嘴"),
    ("round", "圆嘴"),
    ("closed", "闭唇"),
];

pub(crate) fn frame_count(p: &V, o: &V) -> usize {
    if let Some(count) = o["aaSymbolFrames"].as_u64() {
        return count as usize;
    }
    let a = crate::render::material(p, o);
    arr(
        a,
        if o["type"] == "expression" {
            "speakingFrames"
        } else {
            "frames"
        },
    )
    .len()
}

fn configure(ui: &mut Ui, original: &V, count: usize) -> Option<V> {
    let mut cfg = if original.is_object() {
        original.clone()
    } else {
        json!({"mode":""})
    };
    let old = cfg.clone();
    choice(
        ui,
        &mut cfg,
        "mode",
        "驱动",
        &[
            ("", "继承原设置"),
            ("off", "关闭"),
            ("loop", "循环说话动画"),
            ("simple", "简单开合"),
            ("smart", "智能五嘴型"),
            ("layer", "独立嘴型图层"),
        ],
    );
    let smart = cfg["mode"] == "smart";
    if smart || cfg["mode"] == "simple" {
        if count < 2 {
            ui.colored_label(
                egui::Color32::LIGHT_YELLOW,
                "未检测到多帧。可用独立图层，旧版导入的元件请手填帧号。",
            );
        } else {
            ui.weak(format!("共 {count} 帧 · 帧号从 1 开始"));
        }
        for (i, &(key, label)) in POSES.iter().take(if smart { 5 } else { 2 }).enumerate() {
            let fallback = if i == 4 && count < 5 {
                1
            } else {
                (i + 1).min(count.max(1))
            };
            let mut index = cfg[key].as_u64().unwrap_or(fallback as u64);
            ui.horizontal(|ui| {
                ui.label(label);
                if ui
                    .add(
                        egui::DragValue::new(&mut index)
                            .range(1..=if count == 0 { 100000 } else { count as u64 })
                            .suffix(" 帧"),
                    )
                    .changed()
                    || (!cfg[key].is_number() && cfg["mode"] != old["mode"])
                {
                    cfg[key] = json!(index);
                }
            });
        }
    } else if cfg["mode"] == "layer" {
        if !cfg["pose"].is_string() {
            cfg["pose"] = json!("rest");
        }
        choice(ui, &mut cfg, "pose", "仅显示于", POSES);
        ui.weak("给每张嘴型图指定一个姿势，演出时自动切换显隐。");
    }
    if cfg == old {
        return None;
    }
    Some(if cfg["mode"] == "" { V::Null } else { cfg })
}

pub(crate) fn layer_mouth(ui: &mut Ui, o: &mut V, count: usize) {
    ui.collapsing("自动对口型 · 本场覆盖", |ui| {
        ui.weak("仅在此层或其父组合被选作说话人时驱动。场景设置优先于人物模型。");
        if let Some(cfg) = configure(ui, &o["aaMouth"], count) {
            if cfg.is_null() {
                o.as_object_mut().unwrap().remove("aaMouth");
            } else {
                o["aaMouth"] = cfg;
            }
        }
    });
}

pub(super) fn model_mouth(ui: &mut Ui, model: &mut V, template: &V, p: &V) {
    ui.collapsing("自动对口型", |ui| {
        let layers = arr(template, "objects");
        if layers.is_empty() {
            ui.weak("模型没有可用图层");
            return;
        }
        let id = ui.make_persistent_id("mouth-layer");
        let default = layers
            .iter()
            .position(|o| model["aaMouths"][st(o, "id")].is_object())
            .or_else(|| {
                layers
                    .iter()
                    .position(|o| o["type"] == "expression" || st(o, "name").contains('嘴'))
            })
            .unwrap_or(0);
        let mut i = ui
            .data(|d| d.get_temp::<usize>(id))
            .unwrap_or(default)
            .min(layers.len() - 1);
        egui::ComboBox::from_id_salt("mouth-layer-picker")
            .selected_text(format!("嘴巴图层 · {}", st(&layers[i], "name")))
            .truncate()
            .show_ui(ui, |ui| {
                for (j, o) in layers.iter().enumerate() {
                    let mark = if model["aaMouths"][st(o, "id")].is_object() {
                        " · 已配置"
                    } else {
                        ""
                    };
                    ui.selectable_value(&mut i, j, format!("{} · {}{mark}", j + 1, st(o, "name")));
                }
            });
        ui.data_mut(|d| d.insert_temp(id, i));
        let layer = &layers[i];
        let key = st(layer, "id");
        if let Some(cfg) = configure(ui, &model["aaMouths"][key], frame_count(p, layer)) {
            if cfg.is_null() {
                if let Some(map) = model["aaMouths"].as_object_mut() {
                    map.remove(key);
                }
            } else {
                model["aaMouths"][key] = cfg;
            }
        }
        ui.weak("旧版已上场的模型请在对象属性中设置本场覆盖。");
    });
}

pub(crate) fn lip_track(ui: &mut Ui, root: &Path, cfg: &mut V) -> Result<()> {
    let count = arr(cfg, "aaLipKeys").len();
    egui::CollapsingHeader::new(format!("口型轨道 · {count} 个关键帧"))
        .id_salt(("lip-track", st(cfg, "audioPath").to_owned()))
        .show(ui, |ui| -> Result<()> {
            let id = ui.make_persistent_id(("lip-options", st(cfg, "audioPath")));
            let (mut threshold, mut hold) = ui.data(|d| d.get_temp::<(f32, u32)>(id)).unwrap_or((
                n(cfg, "aaLipThreshold", 0.08),
                n(cfg, "aaLipHold", 2.) as u32,
            ));
            ui.add(egui::Slider::new(&mut threshold, 0.0..=0.99).text("静音阈值"));
            ui.add(egui::Slider::new(&mut hold, 1..=12).text("保持帧数"));
            ui.data_mut(|d| d.insert_temp(id, (threshold, hold)));
            if ui.button("重新分析并替换口型轨道").clicked() {
                cfg["aaLipKeys"] =
                    crate::media::reanalyze_lips(root, st(cfg, "audioPath"), threshold, hold)?;
                cfg["aaLipThreshold"] = json!(threshold);
                cfg["aaLipHold"] = json!(hold);
            }
            let duration = n(cfg, "duration", 1.).max(1.) as u64;
            if let Some(keys) = cfg["aaLipKeys"].as_array_mut() {
                ui.weak("25 帧/秒 · 修改嘴型后从该时间起生效");
                let mut edit = None;
                egui::ScrollArea::vertical()
                    .id_salt("mouth-keys")
                    .max_height(152.)
                    .show_rows(ui, 26., keys.len(), |ui, range| {
                        for i in range {
                            let next = keys
                                .get(i + 1)
                                .and_then(|k| k[0].as_u64())
                                .unwrap_or(duration);
                            let min = if i == 0 {
                                0
                            } else {
                                keys[i - 1][0].as_u64().unwrap_or(0).saturating_add(1)
                            };
                            let k = &mut keys[i];
                            if !k.is_array() || k.as_array().unwrap().len() != 2 {
                                continue;
                            }
                            ui.horizontal(|ui| {
                                let mut ms = k[0].as_u64().unwrap_or(0);
                                if ui
                                    .add_enabled(
                                        i > 0,
                                        egui::DragValue::new(&mut ms)
                                            .suffix(" ms")
                                            .range(min..=next.saturating_sub(1).max(min)),
                                    )
                                    .changed()
                                {
                                    k[0] = json!(ms);
                                }
                                ui.spacing_mut().combo_width = 52.;
                                let name = POSES
                                    .iter()
                                    .find(|(key, _)| k[1] == *key)
                                    .map_or("未知", |(_, name)| *name);
                                egui::ComboBox::from_id_salt(("pose", i))
                                    .selected_text(name)
                                    .show_ui(ui, |ui| {
                                        for &(key, label) in POSES {
                                            ui.selectable_value(&mut k[1], json!(key), label);
                                        }
                                    });
                                if ui
                                    .add_enabled(
                                        next.saturating_sub(ms) > 1,
                                        egui::Button::new("＋"),
                                    )
                                    .on_hover_text("在本段中间插入关键帧")
                                    .clicked()
                                {
                                    edit = Some((i, Some(json!([ms + (next - ms) / 2, k[1]]))));
                                }
                                if ui
                                    .add_enabled(i > 0, egui::Button::new("－"))
                                    .on_hover_text("移除关键帧")
                                    .clicked()
                                {
                                    edit = Some((i, None));
                                }
                            });
                        }
                    });
                if let Some((i, key)) = edit {
                    if let Some(k) = key {
                        keys.insert(i + 1, k);
                    } else {
                        keys.remove(i);
                    }
                }
            }
            Ok(())
        })
        .body_returned
        .transpose()?;
    Ok(())
}
