#[path = "lip_ui/picker.rs"]
mod picker;
#[path = "lip_ui/rules.rs"]
mod rules;
use super::*;
use picker::{Confidence, FrameSource, Outcome, State as PickerState};
const POSES: &[(&str, &str)] = &[
    ("rest", "待机"),
    ("open", "张嘴"),
    ("wide", "横嘴"),
    ("round", "圆嘴"),
    ("closed", "闭嘴"),
];
const ALL_POSES: &[usize] = &[0, 1, 2, 3, 4];
const SIMPLE_POSES: &[usize] = &[0, 1];

fn confidence_color(ui: &Ui, confidence: Confidence) -> egui::Color32 {
    match confidence {
        Confidence::High => ui.visuals().selection.stroke.color,
        Confidence::Tie => ui.visuals().warn_fg_color,
        _ => ui.visuals().weak_text_color(),
    }
}

fn frame_confidence_text(confidence: Confidence) -> &'static str {
    match confidence {
        Confidence::High => "高 · 唯一明确标签",
        Confidence::Tie => "并列 · 重名或冲突",
        Confidence::Medium => "中 · 名称提示",
        Confidence::Low => "低 · 仅类型提示",
    }
}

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

fn configure(ui: &mut Ui, original: &V, source: &FrameSource) -> Option<V> {
    let count = source.entries.len();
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
    let mode = st(&cfg, "mode").to_owned();
    let active_poses: &[usize] = match mode.as_str() {
        "smart" => ALL_POSES,
        "simple" => SIMPLE_POSES,
        _ => &[],
    };
    let state_id = ui.make_persistent_id(("mouth-picker", source.state_key()));
    let mut state = ui
        .data(|data| data.get_temp::<PickerState>(state_id))
        .unwrap_or_default();
    if active_poses.is_empty()
        || count == 0
        || state.open.is_some_and(|pose| !active_poses.contains(&pose))
    {
        state.open = None;
    }
    if active_poses.is_empty() {
        if mode.is_empty() && count == 2 {
            ui.weak("共 2 帧：两帧建议选择“简单开合”；不会自动猜测帧序。");
        }
    } else if count == 0 {
        ui.colored_label(
            egui::Color32::LIGHT_YELLOW,
            "未检测到可用帧。可用独立图层，旧版导入的元件请手填帧号。",
        );
    } else {
        if count < 2 {
            ui.colored_label(
                egui::Color32::LIGHT_YELLOW,
                "仅检测到 1 帧，无法区分嘴型；可选择独立图层或手选可用帧。",
            );
        } else {
            ui.weak(format!("共 {count} 帧 · 帧号从 1 开始"));
        }
        if count == 2
            && mode.as_str() == "simple"
            && cfg.get("rest").is_none()
            && cfg.get("open").is_none()
        {
            if ui
                .button("补全两帧开合（只写空缺，不覆盖手工帧号）")
                .clicked()
            {
                picker::fill_two_frame(&mut cfg, count);
            }
        } else if count == 2 && mode.as_str() == "smart" {
            ui.weak("只有 2 帧：建议改用“简单开合”；不要为五嘴型猜测帧序。");
        }
        let warn = ui.visuals().warn_fg_color;
        for &pose in active_poses {
            let (key, label) = POSES[pose];
            let raw = cfg[key]
                .as_u64()
                .and_then(|number| usize::try_from(number).ok());
            let current = raw.filter(|number| picker::frame_index(*number, count).is_some());
            let out_of_range = raw.is_some() && current.is_none();
            ui.horizontal_wrapped(|ui| {
                ui.label(label);
                let button = if current.is_some() {
                    "更换帧"
                } else {
                    "选择帧"
                };
                if ui.add(egui::Button::new(button)).clicked() {
                    state.begin(pose, source, current);
                }
                if out_of_range {
                    ui.colored_label(
                        warn,
                        format!("#{} · 超出 1–{count} 帧，未改写", raw.unwrap_or_default()),
                    );
                } else if let Some(number) = raw {
                    ui.weak(format!("#{number}"));
                } else {
                    ui.weak("未选择");
                }
            });
        }
        let suggestions = picker::suggestions(source);
        let active_suggestions = suggestions
            .iter()
            .filter(|suggestion| active_poses.contains(&suggestion.pose))
            .collect::<Vec<_>>();
        let manual = active_poses
            .iter()
            .any(|&pose| cfg.get(POSES[pose].0).is_some());
        let mut preview = None;
        if active_suggestions.is_empty() {
            if source.entries.iter().all(|entry| entry.labels.is_empty()) {
                ui.weak("帧没有标签：不猜测帧序。请手动选帧；两帧可用“简单开合”。");
            } else {
                ui.weak("帧标签没有命中嘴型词表：不猜测帧序，请手动选帧。");
            }
        } else {
            egui::CollapsingHeader::new("中文推荐 · 帧标签匹配")
                .id_salt(("mouth-suggestions", source.state_key()))
                .default_open(true)
                .show(ui, |ui| {
                    ui.weak(format!("路径：{}", source.layer_path));
                    if manual {
                        ui.weak("已有手工条目保持锁定；自动补全只写空缺。");
                    }
                    for suggestion in &active_suggestions {
                        let color = confidence_color(ui, suggestion.confidence);
                        ui.horizontal_wrapped(|ui| {
                            ui.colored_label(color, frame_confidence_text(suggestion.confidence));
                            ui.strong(POSES[suggestion.pose].1);
                        });
                        for candidate in &suggestion.candidates {
                            ui.push_id(
                                ("mouth-candidate", suggestion.pose, candidate.frame),
                                |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        let labels = if candidate.labels.is_empty() {
                                            "无标签".to_owned()
                                        } else {
                                            candidate.labels.join(" / ")
                                        };
                                        ui.add(
                                            egui::Label::new(format!(
                                                "帧 #{} · {labels}",
                                                candidate.frame
                                            ))
                                            .truncate(),
                                        );
                                        if ui.small_button("预览").clicked() {
                                            preview = Some((suggestion.pose, candidate.frame));
                                        }
                                    });
                                    ui.weak(format!("命中：{}", candidate.matched.join(" / ")));
                                },
                            );
                        }
                    }
                    let high_missing = active_poses.iter().any(|&pose| {
                        cfg.get(POSES[pose].0).is_none()
                            && suggestions.iter().any(|suggestion| {
                                suggestion.pose == pose && suggestion.confidence == Confidence::High
                            })
                    });
                    if high_missing && ui.button("补全空缺（不覆盖已有条目）").clicked()
                    {
                        let added = picker::merge_suggestions(&mut cfg, source, active_poses);
                        if added > 0 {
                            ui.weak(format!("已补 {added} 项；已有手工条目保持不变。"));
                        } else {
                            ui.weak("没有可补的空缺。");
                        }
                    }
                });
        }
        if let Some((pose, frame)) = preview {
            state.begin(pose, source, Some(frame));
        }
        let refs = picker::references(&cfg, active_poses, count);
        if let Some(pose) = state.open
            && active_poses.contains(&pose)
        {
            let key = POSES[pose].0;
            if let Outcome::Applied(number) = picker::show_modal(ui, source, &mut state, &refs) {
                picker::apply_frame(&mut cfg, key, number, count);
            }
        }
    }
    if mode.as_str() == "layer" {
        if !cfg["pose"].is_string() {
            cfg["pose"] = json!("rest");
        }
        choice(ui, &mut cfg, "pose", "仅显示于", POSES);
        ui.weak("给每张嘴型图指定一个姿势，演出时自动切换显隐。");
    }
    ui.data_mut(|data| data.insert_temp(state_id, state));
    if cfg == old {
        return None;
    }
    Some(if cfg["mode"] == "" { V::Null } else { cfg })
}

pub(crate) fn layer_mouth(ui: &mut Ui, o: &V, p: &V, root: &Path) -> Option<V> {
    ui.push_id(st(o, "id"), |ui| {
        ui.collapsing("自动对口型 · 本场覆盖", |ui| {
            ui.weak("场景设置优先于人物模型。");
            let template_id = st(o, "aaTemplateLayer");
            if template_id.is_empty() {
                ui.colored_label(
                    egui::Color32::LIGHT_YELLOW,
                    "缺少 aaTemplateLayer：不能继承模型配置；缺 ID 请先人工关联。本场覆盖仍会生效。",
                );
            } else {
                ui.weak(format!("模板图层 ID：{template_id}"));
            }
            if o["aaMouth"].is_object() {
                ui.weak("已有本场配置：自动推荐只补空缺，不覆盖手工条目。");
            }
            let identity = if st(o, "id").is_empty() {
                format!("name:{}", st(o, "name"))
            } else {
                st(o, "id").to_owned()
            };
            let path = if st(o, "name").is_empty() {
                "场景".to_owned()
            } else {
                format!("场景 / {}", st(o, "name"))
            };
            let source = FrameSource::new(
                root,
                p,
                o,
                frame_count(p, o),
                format!("scene:{identity}"),
                path,
            );
            configure(ui, &o["aaMouth"], &source)
        })
        .body_returned
        .flatten()
    })
    .inner
}
pub(super) fn model_mouth(ui: &mut Ui, model: &mut V, template: &V, p: &V, root: &Path) {
    ui.collapsing("自动对口型", |ui| {
        let layers = arr(template, "objects");
        if layers.is_empty() {
            ui.weak("模型没有可用图层");
            return;
        }
        let recommendations = picker::locate_mouth_layers(template, p);
        let id = ui.make_persistent_id(("mouth-layer", st(model, "id"), st(template, "id")));
        let default = layers
            .iter()
            .position(|o| model["aaMouths"][st(o, "id")].is_object())
            .or_else(|| recommendations.first().map(|candidate| candidate.index))
            .or_else(|| {
                layers
                    .iter()
                    .position(|o| rules::is_mouth(st(o,"name")) || rules::is_mouth(st(o,"aaSymbol")))
            })
            .or_else(||layers.iter().position(|o|o["type"]=="expression"))
            .unwrap_or(0);
        let mut i: usize = ui
            .data(|d| d.get_temp::<usize>(id))
            .unwrap_or(default)
            .min(layers.len() - 1);
        egui::ComboBox::from_id_salt((
            "mouth-layer-picker",
            st(model, "id"),
            st(template, "id"),
        ))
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
        let mut chosen = None;
        if !recommendations.is_empty() {
            egui::CollapsingHeader::new("中文推荐 · 嘴部图层")
                .id_salt((
                    "mouth-layer-suggestions",
                    st(model, "id"),
                    st(template, "id"),
                ))
                .show(ui, |ui| {
                    for candidate in &recommendations {
                        let color = confidence_color(ui, candidate.confidence);
                        ui.horizontal_wrapped(|ui| {
                            ui.colored_label(
                                color,
                                format!("{} · 名称/路径", candidate.confidence.label()),
                            );
                            if ui.small_button("选择").clicked() {
                                chosen = Some(candidate.index);
                            }
                        });
                        ui.add(
                            egui::Label::new(format!(
                                "{} · {} 帧 · 命中：{}",
                                candidate.path, candidate.frames, candidate.matched
                            ))
                            .truncate(),
                        );
                    }
                });
        }
        if let Some(index) = chosen {
            i = index.min(layers.len() - 1);
        }
        ui.data_mut(|d| d.insert_temp(id, i));
        let layer = &layers[i];
        let key = st(layer, "id");
        if key.is_empty() {
            ui.colored_label(
                egui::Color32::LIGHT_YELLOW,
                "模板图层缺少 ID，无法写入模型口型配置；请先人工关联。",
            );
            return;
        }
        let scope = format!(
            "model:{}:{}:{}",
            st(model, "id"),
            st(template, "id"),
            key
        );
        let path = picker::layer_path(layers, layer);
        let source = FrameSource::new(root, p, layer, frame_count(p, layer), scope, path);
        let original = if model["aaMouths"].is_object() {
            model["aaMouths"][key].clone()
        } else {
            V::Null
        };
        if let Some(cfg) = configure(ui, &original, &source) {
            if cfg.is_null() {
                if let Some(map) = model["aaMouths"].as_object_mut() {
                    map.remove(key);
                }
            } else {
                if !model["aaMouths"].is_object() {
                    model["aaMouths"] = json!({});
                }
                model["aaMouths"][key] = cfg;
            }
        }
        ui.weak("写入模型 aaMouths[模板图层 ID]；场景 aaMouth 优先。旧版已上场的模型请在对象属性中设置本场覆盖。");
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
