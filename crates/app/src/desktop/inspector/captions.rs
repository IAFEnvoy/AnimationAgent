use super::*;

fn presets() -> [(&'static str, V); 7] {
    [
        ("经典沙雕动画", json!({})),
        (
            "搞笑强调",
            json!({"color":"#ffe143","strokeThickness":6,"fontSize":54}),
        ),
        (
            "古风旁白",
            json!({"color":"#fff1ce","fontFamily":"KaiTi","dropShadow":true,"shadowBlur":3,"strokeThickness":1}),
        ),
        (
            "现代短剧",
            json!({"fontWeight":"normal","strokeThickness":2}),
        ),
        (
            "纪录片",
            json!({"fontWeight":"normal","strokeThickness":0,"background":true,"radius":3}),
        ),
        ("内心独白", json!({"color":"#aedaff","fontStyle":"italic"})),
        (
            "系统提示",
            json!({"color":"#86f6ff","background":true,"backgroundColor":"#102133","backgroundOpacity":88,"anchor":"tc"}),
        ),
    ]
}

fn controls(ui: &mut Ui, v: &mut V) {
    ui.collapsing("文字与排版", |ui| {
        super::font_picker(ui, v);
        ui.horizontal_wrapped(|ui| {
            num(ui, v, "fontSize", "字号", 44., 12., 110., 1.);
            choice(
                ui,
                v,
                "fontWeight",
                "字重",
                &[("normal", "常规"), ("bold", "粗体")],
            );
            choice(
                ui,
                v,
                "fontStyle",
                "字形",
                &[("normal", "正体"), ("italic", "斜体")],
            );
            color(ui, v, "color", "文字");
            num(ui, v, "opacity", "不透明度 %", 100., 0., 100., 1.);
            num(ui, v, "letterSpacing", "字距", 0., -4., 30., 0.5);
            num(ui, v, "lineGap", "行距增量", 0., -8., 60., 1.);
            choice(
                ui,
                v,
                "align",
                "对齐",
                &[("left", "左"), ("center", "居中"), ("right", "右")],
            );
            num(ui, v, "widthPct", "最大宽度 %", 90., 10., 100., 1.);
            let mut rows = n(v, "maxLines", 3.) as u32;
            if ui
                .add(DragValue::new(&mut rows).prefix("最大行数 ").range(1..=8))
                .changed()
            {
                v["maxLines"] = json!(rows);
            }
            check(ui, v, "wordWrap", "自动换行", true);
            check(ui, v, "autoShrink", "自动缩小字号", true);
        });
        ui.weak("超出行数自动分页。关闭换行后，过宽文字可能被裁切。");
    });
    ui.collapsing("关键词强调", |ui| {
        let mut terms = st(v, "keywords").to_owned();
        if ui
            .add(
                TextEdit::multiline(&mut terms)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY)
                    .char_limit(512)
                    .hint_text("例如：重要，注意，明天见"),
            )
            .changed()
        {
            v["keywords"] = json!(terms);
        }
        ui.weak("逗号、顿号、分号或换行分隔，最多 32 个词。重复出现均强调，同位置优先长词；清空关闭。逐字高亮时优先显示金色。");
        ui.horizontal_wrapped(|ui| {
            color(ui, v, "keywordColor", "强调色");
            num(ui, v, "keywordSizePct", "字号 %", 125., 80., 180., 1.);
            choice(
                ui,
                v,
                "keywordAnimation",
                "动画",
                &[("none", "静态"), ("pulse", "颜色呼吸"), ("bounce", "轻跳")],
            );
        });
    });
    ui.collapsing("描边与投影", |ui| {
        ui.horizontal_wrapped(|ui| {
            color(ui, v, "stroke", "描边");
            num(ui, v, "strokeThickness", "粗细", 3., 0., 10., 1.);
            num(ui, v, "strokeOpacity", "描边不透明度 %", 100., 0., 100., 1.);
            check(ui, v, "dropShadow", "投影", false);
            if v["dropShadow"] == true {
                color(ui, v, "dropShadowColor", "阴影");
                num(ui, v, "shadowOpacity", "阴影不透明度 %", 85., 0., 100., 1.);
                num(ui, v, "shadowAngle", "方向 °", 45., 0., 360., 1.);
                num(ui, v, "dropShadowDistance", "距离", 4., 0., 40., 1.);
                num(ui, v, "shadowBlur", "模糊", 0., 0., 20., 0.5);
            }
        })
    });
    ui.collapsing("背景与留白", |ui| {
        ui.horizontal_wrapped(|ui| {
            check(ui, v, "background", "显示背景", false);
            if v["background"] == true {
                choice(
                    ui,
                    v,
                    "backgroundMode",
                    "宽度",
                    &[
                        ("fit", "跟随文字"),
                        ("fixed", "固定字幕框"),
                        ("full", "全屏宽"),
                    ],
                );
                color(ui, v, "backgroundColor", "底色");
                num(
                    ui,
                    v,
                    "backgroundOpacity",
                    "背景不透明度 %",
                    65.,
                    0.,
                    100.,
                    1.,
                );
                num(ui, v, "radius", "圆角", 10., 0., 100., 1.);
            }
            num(ui, v, "padX", "水平内边距", 14., 0., 80., 1.);
            num(ui, v, "padY", "垂直内边距", 8., 0., 60., 1.);
        })
    });
    ui.collapsing("位置与偏移", |ui| {
        egui::Grid::new("caption-anchor")
            .num_columns(3)
            .show(ui, |ui| {
                for (id, label) in [
                    ("tl", "左上"),
                    ("tc", "上中"),
                    ("tr", "右上"),
                    ("ml", "左中"),
                    ("mc", "中心"),
                    ("mr", "右中"),
                    ("bl", "左下"),
                    ("bc", "下中"),
                    ("br", "右下"),
                ] {
                    if ui.selectable_label(v["anchor"] == id, label).clicked() {
                        v["anchor"] = json!(id);
                        v["offsetX"] = json!(0);
                        v["offsetY"] = json!(0);
                    }
                    if id.ends_with('r') {
                        ui.end_row();
                    }
                }
            });
        ui.horizontal_wrapped(|ui| {
            num(ui, v, "margin", "顶 / 底留白 %", 5., 0., 60., 0.5);
            num(ui, v, "offsetX", "X %", 0., -100., 100., 0.1);
            num(ui, v, "offsetY", "Y %", 0., -100., 100., 0.1);
        });
        ui.weak("暂停演出后，在画布上拖动字幕可单独调整该句位置。");
    });
}

fn edit(ui: &mut Ui, p: &mut V, scope: usize, before: &V, old: &V) -> Option<V> {
    let mut v = before.clone();
    let mut apply = None;
    let custom = arr(&p["meta"], "aaSubtitlePresets");
    let mut remove = None;
    ui.horizontal_wrapped(|ui| {
        ui.menu_button("套用预设 ▾", |ui| {
            for (name, style) in presets() {
                if ui.button(name).clicked() {
                    apply = Some(style);
                    ui.close();
                }
            }
            if !custom.is_empty() {
                ui.separator();
            }
            for (i, row) in custom.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.button(st(row, "name")).clicked() {
                        apply = Some(row["style"].clone());
                        ui.close();
                    }
                    if ui.small_button("删除").clicked() {
                        remove = Some(i);
                        ui.close();
                    }
                });
            }
        });
        if ui
            .button(if scope == 0 {
                "恢复默认"
            } else {
                "恢复继承"
            })
            .clicked()
        {
            apply = Some(V::Null);
        }
    });
    if let Some(i) = remove {
        p["meta"]["aaSubtitlePresets"]
            .as_array_mut()
            .unwrap()
            .remove(i);
    }
    if let Some(value) = apply {
        if value.is_null() {
            return Some(json!({}));
        }
        let mut preset = subtitles::style(&value);
        preset.as_object_mut().unwrap().remove("enabled");
        if !old["enabled"].is_null() {
            preset["enabled"] = old["enabled"].clone();
        }
        return Some(preset);
    }
    controls(ui, &mut v);
    ui.collapsing("保存为工程预设", |ui| {
        let id = ui.scope_id().with("preset-name");
        let mut name = ui.data(|m| m.get_temp::<String>(id)).unwrap_or_default();
        ui.add(
            TextEdit::singleline(&mut name)
                .char_limit(32)
                .desired_width(f32::INFINITY)
                .hint_text("预设名称"),
        );
        let key = name.trim();
        let existing = arr(&p["meta"], "aaSubtitlePresets")
            .iter()
            .position(|row| row["name"] == key);
        if ui
            .add_enabled(
                !key.is_empty(),
                egui::Button::new(if existing.is_some() {
                    "覆盖同名预设"
                } else {
                    "保存预设"
                }),
            )
            .clicked()
        {
            let row = json!({"name":key,"style":v});
            if let Some(i) = existing {
                p["meta"]["aaSubtitlePresets"][i] = row;
            } else {
                push(&mut p["meta"], "aaSubtitlePresets", row);
            }
            name.clear();
        }
        ui.data_mut(|m| m.insert_temp(id, name));
    });
    if &v == before {
        return None;
    }
    let mut patch = if old.is_object() {
        old.clone()
    } else {
        json!({})
    };
    for (key, val) in v.as_object().unwrap() {
        if before[key] != *val {
            patch[key] = val.clone();
        }
    }
    Some(patch)
}
fn write(target: &mut V, v: V) {
    if v.as_object().is_some_and(|o| o.is_empty()) {
        if let Some(o) = target.as_object_mut() {
            o.remove("aaSubtitles");
        }
    } else {
        target["aaSubtitles"] = v;
    }
}
pub(crate) fn actor(ui: &mut Ui, d: &mut Document, i: usize) {
    let old = d.p["actors"][i]["aaSubtitles"].clone();
    let b = json!({"type":"dialogue","actorId":d.p["actors"][i]["id"]});
    let before = subtitles::resolve(&d.p, d.scene(), &b, 2);
    if let Some(v) = edit(ui, &mut d.p, 2, &before, &old) {
        write(&mut d.p["actors"][i], v);
    }
}
pub(super) fn panel(ui: &mut Ui, d: &mut Document, idx: usize) {
    let mut enabled = d.scene()["aaSubtitles"]["enabled"] != false;
    if ui
        .checkbox(&mut enabled, "本场景显示字幕并烧录到视频")
        .changed()
    {
        d.scene_mut()["aaSubtitles"]["enabled"] = json!(enabled);
    }
    let b = &d.scene()["script"][idx];
    let actor_idx = subtitles::actor_index(&d.p, d.scene(), b);
    let id = ui.scope_id().with("caption-scope");
    let mut scope = ui.data(|m| m.get_temp::<usize>(id)).unwrap_or(1);
    if (scope == 2 && actor_idx.is_none()) || (scope == 3 && b["type"] == "action") {
        scope = 1;
    }
    ui.horizontal_wrapped(|ui| {
        for (i, label) in ["工程", "场景", "人物", "本句"].into_iter().enumerate() {
            ui.add_enabled_ui(
                (i != 2 || actor_idx.is_some()) && (i != 3 || b["type"] != "action"),
                |ui| ui.selectable_value(&mut scope, i, label),
            );
        }
    });
    ui.data_mut(|m| m.insert_temp(id, scope));
    ui.weak("同一项设置优先级：本句 > 人物 > 场景 > 工程");
    if scope == 2 {
        let i = actor_idx.unwrap();
        ui.label(format!(
            "人物 · {}（所有阶段）",
            st(&d.p["actors"][i], "name")
        ));
        actor(ui, d, i);
        return;
    }
    let before = subtitles::resolve(&d.p, d.scene(), b, scope);
    let old = match scope {
        0 => &d.p["meta"],
        1 => d.scene(),
        _ => b,
    }["aaSubtitles"]
        .clone();
    if let Some(mut patch) = edit(ui, &mut d.p, scope, &before, &old) {
        if scope == 1 && !enabled {
            patch["enabled"] = json!(false);
        }
        let target = match scope {
            0 => &mut d.p["meta"],
            1 => d.scene_mut(),
            _ => &mut d.scene_mut()["script"][idx],
        };
        write(target, patch);
    }
}
