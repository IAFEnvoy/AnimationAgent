use super::*;
mod batch;
mod grading;
mod video;
pub fn object_panel(ui: &mut Ui, d: &mut Document, time: f32) -> Result<()> {
    use crate::desktop::appearance;
    let Some(i) = d.selected() else {
        ui.heading("场景设置");
        ui.weak("在画布或图层列表中选择对象查看图层属性。");
        section(ui, "镜头", true, |ui| {
            camera(ui, &mut d.scene_mut()["setup"]["camera"]);
            framing(ui, d);
        });
        section(ui, "工程与视频", true, |ui| {
            let meta = &mut d.p["meta"];
            text(ui, meta, "name", "工程名", false);
            ui.horizontal_wrapped(|ui| {
                num(ui, &mut meta["resolution"], "w", "宽", 1920., 2., 7680., 2.);
                num(ui, &mut meta["resolution"], "h", "高", 1080., 2., 4320., 2.);
                num(ui, meta, "fps", "FPS", 25., 1., 120., 1.);
            });
        });
        return Ok(());
    };
    let layer = &d.objs()[i];
    let kind = st(layer, "type").to_owned();
    let name = st(layer, "name").to_owned();
    if layer["aaVideoAudioOnly"] == true {
        ui.strong(name);
        video::panel(ui, d, i);
        return Ok(());
    }
    let type_name = match kind.as_str() {
        "text" => "文字",
        "composite" => "组合",
        "audio" => "音频",
        "background" => "背景",
        "expression" => "表情",
        "prop" => "道具",
        "light" => "灯光",
        "screen_effect" => "转场",
        _ => "图层",
    };
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(type_name)
                .small()
                .color(appearance::ACCENT),
        );
        ui.add(egui::Label::new(egui::RichText::new(&name).size(17.).strong()).truncate())
            .on_hover_text(&name);
    });
    let tab_id = ui.scope_id().with("layer-property-page");
    let mut tab = ui.data(|data| data.get_temp::<usize>(tab_id).unwrap_or_default());
    ui.add(elegance::TabBar::new(&mut tab, ["基础", "内容", "高级"]));
    ui.data_mut(|data| data.insert_temp(tab_id, tab));
    ui.separator();

    if tab == 0 {
        section(ui, "属性粘贴与批量调整", false, |ui| {
            batch::panel(ui, d, i)
        });
        section(ui, "变换", true, |ui| {
            layer_transform(ui, &mut d.scene_mut()["setup"]["objects"][i]);
        });
        section(ui, "图层", true, |ui| -> Result<()> {
            let mut parent = st(&d.objs()[i], "parentId").to_string();
            let prev = parent.clone();
            let groups = d
                .objs()
                .iter()
                .filter(|o| o["type"] == "composite" && !within(d.objs(), o, &d.object))
                .collect::<Vec<_>>();
            if !groups.is_empty() || !parent.is_empty() {
                let label = groups
                    .iter()
                    .find(|g| g["id"] == parent)
                    .map_or("根层", |v| st(v, "name"));
                ComboBox::from_id_salt("layer_parent")
                    .selected_text(format!("父组合  {label}"))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut parent, String::new(), "根层");
                        for g in groups {
                            ui.selectable_value(
                                &mut parent,
                                st(g, "id").to_string(),
                                st(g, "name"),
                            );
                        }
                    });
                if prev != parent {
                    d.reparent(i, &parent)?;
                }
            }
            let o = &mut d.scene_mut()["setup"]["objects"][i];
            text(ui, o, "name", "名称", false);
            ui.horizontal_wrapped(|ui| {
                check(ui, o, "visible", "可见", true);
                check(ui, o, "flipX", "镜像", false);
                check(ui, o, "receiveLighting", "受光", true);
            });
            Ok(())
        })
        .transpose()?;
        let o = &mut d.scene_mut()["setup"]["objects"][i];
        section(ui, "尺寸与层级", true, |ui| {
            ui.horizontal_wrapped(|ui| {
                num(ui, o, "width", "宽", 300., 1., 30000., 1.);
                num(ui, o, "height", "高", 200., 1., 30000., 1.);
                num(ui, o, "zIndex", "层级", 1., -99999., 99999., 1.);
            });
        });
        if let Some(cfg) = crate::library::layer_mouth(ui, &d.objs()[i], &d.p, d.root()) {
            let o = &mut d.scene_mut()["setup"]["objects"][i];
            if cfg.is_null() {
                o.as_object_mut().unwrap().remove("aaMouth");
            } else {
                o["aaMouth"] = cfg;
            }
        }
    } else if tab == 1 {
        let names = d
            .objs()
            .iter()
            .map(|a| (st(a, "id").to_string(), st(a, "name").to_string()))
            .collect::<Vec<_>>();
        let mask_targets = if kind == "mask" {
            d.objs()
                .iter()
                .filter(|candidate| mask_target(d.objs(), &d.objs()[i], candidate))
                .map(|o| st(o, "id").to_owned())
                .collect::<std::collections::HashSet<_>>()
        } else {
            Default::default()
        };
        let diagnostics: Vec<_> = if kind == "mask" {
            arr(&d.objs()[i], "targetIds")
                .iter()
                .filter_map(|id| {
                    let key = id.as_str()?;
                    if mask_targets.contains(key) {
                        return None;
                    }
                    let o = d.objs().iter().find(|o| o["id"] == key);
                    let reason = match o {
                        None => "对象已不存在",
                        Some(o)
                            if matches!(st(o, "type"), "audio" | "light" | "camera" | "mask") =>
                        {
                            "该类型不能被遮罩"
                        }
                        Some(o)
                            if within(d.objs(), o, &d.object)
                                || within(d.objs(), &d.objs()[i], key) =>
                        {
                            "父子关系冲突"
                        }
                        _ => "不在同一隔离组，移回后可恢复",
                    };
                    Some(format!("{}：{}", o.map_or(key, |o| st(o, "name")), reason))
                })
                .collect()
        } else {
            vec![]
        };
        let catalog = d.p["assets"].clone();
        let expressions = d.p["expressions"].clone();
        let o = &mut d.scene_mut()["setup"]["objects"][i];
        section(ui, "内容与样式", true, |ui| {
            if o["aaVector"].is_object() {
                vector::panel(ui, &mut o["aaVector"], &catalog);
            }
            match kind.as_str() {
                "text" => {
                    text(ui, o, "content", "文字", true);
                    action_controls::sizes(ui, o);
                    color(ui, o, "color", "字色");
                    num(ui, o, "fontSize", "字号", 48., 4., 500., 1.);
                    choice(
                        ui,
                        o,
                        "align",
                        "对齐",
                        &[("left", "左"), ("center", "居中"), ("right", "右")],
                    );
                    choice(
                        ui,
                        o,
                        "fontWeight",
                        "字重",
                        &[("normal", "常规"), ("bold", "粗体")],
                    );
                    choice(
                        ui,
                        o,
                        "writingMode",
                        "方向",
                        &[("horizontal", "横排"), ("vertical", "竖排")],
                    );
                    choice(
                        ui,
                        o,
                        "revealInitialState",
                        "显示",
                        &[("complete", "完整"), ("typewriter", "打字机")],
                    );
                    num(ui, o, "revealSpeed", "字 / 秒", 10., 1., 100., 1.);
                    ui.collapsing("字体和样式", |ui| {
                super::font_picker(ui, o);
                check(ui,o,"wordWrap","自动换行",true);
                num(ui,o,"letterSpacing","字距",0.,-10.,50.,0.2);
                num(ui,o,"lineHeight","行高",n(o,"fontSize",48.)*1.2,1.,600.,1.);
                choice(ui,o,"fontStyle","字形",&[("normal","常规"),("italic","斜体")]);
                let mut gradient=o["fillType"]=="linear_gradient";
                if ui.checkbox(&mut gradient,"渐变填充").changed(){
                    if gradient{o["fillType"]=json!("linear_gradient");if arr(o,"gradientStops").is_empty(){o["gradientStops"]=json!([{"offset":0,"color":"#ffffff"},{"offset":1,"color":"#60dbed"}]);}}
                    else{o.as_object_mut().unwrap().remove("fillType");}
                }
                if gradient{
                    num(ui,o,"gradientAngle","渐变角度",0.,-360.,360.,1.);
                    if let Some(stops)=o["gradientStops"].as_array_mut(){
                        for(i,stop)in stops.iter_mut().enumerate(){ui.push_id(i,|ui|{color(ui,stop,"color","颜色");num(ui,stop,"offset","位置",0.,0.,1.,0.01);});}
                    }
                }
                num(ui,o,"textBackgroundPaddingX","水平内边距",0.,0.,150.,1.);
                num(ui,o,"textBackgroundPaddingY","垂直内边距",0.,0.,150.,1.);
                num(ui,o,"textBackgroundRadius","背景圆角",0.,0.,200.,1.);
                check(ui, o, "textBackgroundEnabled", "背景", false);
                color(ui, o, "textBackgroundColor", "背景色");
                num(
                    ui,
                    o,
                    "textBackgroundAlpha",
                    "背景不透明度",
                    1.,
                    0.,
                    1.,
                    0.01,
                );
                color(ui, o, "stroke", "描边");
                num(ui, o, "strokeThickness", "描边粗细", 0., 0., 10., 1.);
                check(ui, o, "dropShadow", "投影", false);
                color(ui, o, "dropShadowColor", "阴影色");
                num(ui,o,"dropShadowBlur","阴影模糊",0.,0.,32.,0.5);
                num(ui,o,"dropShadowDistance","投影距离",4.,0.,120.,1.);
            });
                }
                "light" => action_controls::light(ui, o, true),
                "screen_effect" => {
                    let opts = names
                        .iter()
                        .filter(|(id, _)| o["id"] != *id)
                        .map(|(id, label)| (id.as_str(), label.as_str()))
                        .collect::<Vec<_>>();
                    action_controls::screen(ui, &mut o["params"], &opts, true);
                }
                "mask" => {
                    if !o["aaVector"].is_object() {
                        choice(
                            ui,
                            o,
                            "shape",
                            "形状",
                            &[("rectangle", "矩形"), ("ellipse", "椭圆")],
                        );
                    }
                    ui.label("裁切图层");
                    for row in &diagnostics {
                        ui.colored_label(ui.visuals().warn_fg_color, row);
                    }
                    let invalid = arr(o, "targetIds")
                        .iter()
                        .filter(|v| !mask_targets.contains(v.as_str().unwrap_or("")))
                        .count();
                    if invalid > 0 && ui.button(format!("移除 {invalid} 个失效目标")).clicked()
                    {
                        o["targetIds"]
                            .as_array_mut()
                            .unwrap()
                            .retain(|v| mask_targets.contains(v.as_str().unwrap_or("")));
                    }
                    for (key, name) in names {
                        if !mask_targets.contains(&key) {
                            continue;
                        }
                        let mut on = arr(o, "targetIds").iter().any(|v| v == &key);
                        if ui.checkbox(&mut on, name).changed() {
                            if on {
                                push(o, "targetIds", json!(key))
                            } else {
                                o["targetIds"].as_array_mut().unwrap().retain(|v| v != &key)
                            }
                        }
                    }
                }
                "audio" => {
                    choice(
                        ui,
                        o,
                        "playbackState",
                        "启动",
                        &[("play", "播放"), ("stop", "停止")],
                    );
                    check(ui, o, "loop", "循环", false);
                    num(ui, o, "volume", "音量", 1., 0., 2., 0.01);
                    num(ui, o, "fadeIn", "淡入 ms", 0., 0., 60000., 5.);
                    num(ui, o, "fadeOut", "淡出 ms", 0., 0., 60000., 5.);
                    ui.weak("淡出在音源结束或停止前完成，循环时不重复淡入。");
                }
                "symbol" => {
                    let mats = arr(o, "materials").to_vec();
                    let list = mats
                        .iter()
                        .map(|m| (st(m, "id"), st(m, "name")))
                        .collect::<Vec<_>>();
                    choice(ui, o, "currentMaterialId", "元件素材", &list);
                }
                "camera" => camera(ui, o),
                "composite" => {
                    ui.label(format!("{} 个子图层", arr(o, "childIds").len()));
                }
                _ => {
                    if st(o, "refId").is_empty() && !o["aaVector"].is_object() {
                        color(ui, o, "color", "填充");
                        choice(
                            ui,
                            o,
                            "shape",
                            "形状",
                            &[("rectangle", "矩形"), ("ellipse", "圆形")],
                        );
                    }
                }
            }
            if !o["aaVector"].is_object()
                && matches!(
                    kind.as_str(),
                    "background" | "expression" | "audio" | "prop"
                )
            {
                let entries = if kind == "expression" {
                    expressions
                        .as_object()
                        .into_iter()
                        .flat_map(|a| a.values())
                        .collect::<Vec<_>>()
                } else {
                    arr(
                        &catalog,
                        match kind.as_str() {
                            "audio" => "sounds",
                            "background" => "backgrounds",
                            _ => "props",
                        },
                    )
                    .iter()
                    .collect()
                };
                let opts = entries
                    .iter()
                    .map(|a| (st(a, "id"), st(a, "name")))
                    .collect::<Vec<_>>();
                if !opts.is_empty() {
                    let old = o["refId"].clone();
                    choice(ui, o, "refId", "替换素材", &opts);
                    if kind == "expression" {
                        let changed = o["refId"] != old;
                        crate::desktop::motion::expression::inspector(ui, o, &expressions, changed);
                    }
                    if o["refId"] != old {
                        for field in [
                            "videoClip",
                            "aaVideoFreeze",
                            "aaPreservePitch",
                            "aaVideoFadeIn",
                            "aaVideoFadeOut",
                        ] {
                            o.as_object_mut().unwrap().remove(field);
                        }
                        if let Some(new) = entries
                            .iter()
                            .find(|a| a["id"] == o["refId"] && a["type"] == "video")
                        {
                            VideoClip::read(o, new).write(o);
                        }
                    }
                }
            }
        });
        video::panel(ui, d, i);
        if matches!(
            kind.as_str(),
            "prop" | "background" | "symbol" | "expression" | "image" | "video"
        ) {
            grading::panel(ui, &mut d.scene_mut()["setup"]["objects"][i]);
        }
        still::panel(ui, d, i, time)?;
        crate::library::selected_media(ui, d, i)?;
    } else {
        let o = &mut d.scene_mut()["setup"]["objects"][i];
        section(ui, "变换中心与剪切", true, |ui| {
            let mut pivot = json!({"x":n(o,"transformOriginX",0.),"y":n(o,"transformOriginY",0.)});
            let old = pivot.clone();
            num(ui, &mut pivot, "x", "中心 X", 0., -99999., 99999., 0.5);
            num(ui, &mut pivot, "y", "中心 Y", 0., -99999., 99999., 0.5);
            if ui.button("回到图层中心").clicked() {
                pivot = json!({"x":0,"y":0});
            }
            if old != pivot {
                crate::render::Aff::move_pivot(o, n(&pivot, "x", 0.), n(&pivot, "y", 0.));
            }
            num(ui, o, "aaShearX", "水平剪切", 0., -100., 100., 0.01);
            ui.weak("剪切为原生扩展，旧版编辑器可能忽略。");
        });
        section(ui, "循环动作预设", false, |ui| {
            ui.horizontal_wrapped(|ui| crate::desktop::plugins::shortcuts(ui, o));
            if ui.button("停止初始动画").clicked() {
                o["initialAnimations"] = json!([]);
            }
        });
    }
    ui.separator();
    ui.horizontal(|ui| -> Result<()> {
        if ui.button("复制").clicked() {
            d.duplicate(i)
        } else if ui.button("删除图层").clicked() {
            d.remove_object(i)?
        } else if kind == "composite" && ui.button("解组").clicked() {
            d.ungroup(i)?
        }
        Ok(())
    })
    .inner
}

fn layer_transform(ui: &mut Ui, object: &mut V) {
    egui::Grid::new("layer-transform")
        .num_columns(3)
        .spacing([8., 6.])
        .show(ui, |ui| {
            ui.weak("位置");
            num(ui, object, "x", "X", 0., -99999., 99999., 1.);
            num(ui, object, "y", "Y", 0., -99999., 99999., 1.);
            ui.end_row();
            ui.weak("缩放");
            num(ui, object, "scaleX", "X", 1., -100., 100., 0.01);
            num(ui, object, "scaleY", "Y", 1., -100., 100., 0.01);
            ui.end_row();
            ui.weak("旋转");
            let mut degrees = n(object, "rotation", 0.).to_degrees();
            if ui
                .add(DragValue::new(&mut degrees).speed(0.5).suffix("°"))
                .changed()
            {
                object["rotation"] = json!(degrees.to_radians());
            }
            ui.end_row();
            ui.weak("不透明度");
            num(ui, object, "alpha", "", 1., 0., 1., 0.01);
            ui.end_row();
        });
}

fn framing(ui: &mut Ui, d: &mut Document) {
    use egui::{Color32, Rect, Sense, Stroke, StrokeKind, pos2, vec2};
    let c = &d.scene()["setup"]["camera"];
    let center = pos2(n(c, "x", 3360.), n(c, "y", 1400.));
    let native = vec2(n(c, "width", 1456.).max(1.), n(c, "height", 819.).max(1.));
    let size = native / n(c, "zoom", 1.).max(0.001);
    let view = Rect::from_center_size(center, size);
    let mut bounds = Rect::NOTHING;
    let mut items = Vec::new();
    for (i, o) in d.objs().iter().enumerate() {
        if o["visible"] == false
            || o["spawned"] == false
            || matches!(
                st(o, "type"),
                "audio" | "camera" | "light" | "mask" | "screen_effect" | "composite"
            )
        {
            continue;
        }
        let m = world_transform(d.objs(), i);
        let w = n(o, "width", 1.).abs();
        let h = n(o, "height", 1.).abs();
        let rect = Rect::from_center_size(
            pos2(m.2, m.5),
            vec2(m.0.abs() * w + m.1.abs() * h, m.3.abs() * w + m.4.abs() * h),
        );
        bounds = bounds.union(rect);
        items.push(rect);
    }
    ui.weak(format!(
        "取景 {:.0} × {:.0} · 左上角 ({:.0}, {:.0})",
        size.x,
        size.y,
        view.left(),
        view.top()
    ));
    let extent = view.union(bounds);
    let (panel, r) =
        ui.allocate_exact_size(vec2(ui.available_width().max(1.), 112.), Sense::click());
    let scale = (panel.width() / extent.width().max(1.))
        .min(panel.height() / extent.height().max(1.))
        * 0.9;
    let map = |rect: Rect| {
        Rect::from_center_size(
            panel.center() + (rect.center() - extent.center()) * scale,
            rect.size() * scale,
        )
    };
    let paint = ui.painter_at(panel);
    paint.rect_filled(panel, 3., Color32::from_gray(25));
    for item in items {
        paint.rect_stroke(
            map(item),
            0.,
            Stroke::new(1., Color32::GRAY),
            StrokeKind::Inside,
        );
    }
    paint.rect_stroke(
        map(view),
        0.,
        Stroke::new(2., crate::desktop::appearance::ACCENT),
        StrokeKind::Inside,
    );
    let c = &mut d.scene_mut()["setup"]["camera"];
    if r.clicked()
        && let Some(pt) = r.interact_pointer_pos()
    {
        let pos = extent.center() + (pt - panel.center()) / scale;
        c["x"] = json!(pos.x);
        c["y"] = json!(pos.y);
    }
    r.on_hover_text("蓝框为初始取景，灰框为对象几何范围。点击设置镜头中心。");
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(bounds.is_positive(), egui::Button::new("框选全部"))
            .clicked()
        {
            c["x"] = json!(bounds.center().x);
            c["y"] = json!(bounds.center().y);
            c["zoom"] = json!(
                ((native.x / bounds.width()).min(native.y / bounds.height()) * 0.95)
                    .clamp(0.01, 30.)
            );
        }
        if ui.button("重置镜头").clicked() {
            c["x"] = json!(3360);
            c["y"] = json!(1400);
            c["zoom"] = json!(1);
        }
    });
}
