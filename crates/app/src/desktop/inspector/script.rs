use super::*;
pub fn script_panel(
    ui: &mut Ui,
    d: &mut Document,
    voice: &mut u32,
    endpoint: &mut String,
) -> Result<bool> {
    let mut tts = false;
    ui.horizontal_wrapped(|ui| {
        for (k, name) in [
            ("narration", "旁白"),
            ("dialogue", "对白"),
            ("action", "演出"),
        ] {
            if ui.button(format!("＋ {name}")).clicked() {
                let mut b = json!({"type":k,"id":uid(),"actions":[]});
                if k == "action" {
                    b["duration"] = json!(2000)
                } else {
                    b["text"] = json!("");
                }
                if k == "dialogue" {
                    b["instanceId"] = json!(d.object)
                }
                push(d.scene_mut(), "script", b);
                d.block = arr(d.scene(), "script").len() - 1;
            }
        }
    });
    let idx = d.block;
    let count = arr(d.scene(), "script").len();
    if idx >= count {
        return Ok(false);
    }
    let objs = d.objs().to_vec();
    let opts = objs
        .iter()
        .map(|o| (st(o, "id"), st(o, "name")))
        .collect::<Vec<_>>();
    let expr = d.p["expressions"].clone();
    let selected = d.object.clone();
    let root = d.root().to_owned();
    let path = d.asset_path();
    let cam = d.scene()["setup"]["camera"].clone();
    let blocks = d.scene_mut()["script"].as_array_mut().unwrap();
    let mut del = false;
    ui.horizontal(|ui| {
        ui.label(format!("第 {} 段", idx + 1));
        if ui.button("上移").clicked() && idx > 0 {
            blocks.swap(idx, idx - 1);
            del = true;
        }
        if ui.button("下移").clicked() && idx + 1 < count {
            blocks.swap(idx, idx + 1);
            del = true;
        }
        if ui.button("删除").clicked() {
            blocks.remove(idx);
            del = true;
        }
    });
    if del {
        d.normalize();
        return Ok(false);
    }
    let b = &mut blocks[idx];
    if b["type"] == "action" {
        num(ui, b, "duration", "时长 ms", 2000., 10., 600000., 10.);
    } else {
        if b["type"] == "dialogue" {
            let old = b["instanceId"].clone();
            choice(ui, b, "instanceId", "说话人", &opts);
            if old != b["instanceId"] {
                b.as_object_mut().unwrap().remove("ttsConfig");
            }
            let exprs = expr
                .as_object()
                .into_iter()
                .flat_map(|m| m.values())
                .map(|a| (st(a, "id"), st(a, "name")))
                .collect::<Vec<_>>();
            if !exprs.is_empty() {
                choice(ui, b, "expression", "表情", &exprs);
            }
        }
        if text(ui, b, "text", "台词", true) {
            b.as_object_mut().unwrap().remove("ttsConfig");
        }
        ui.horizontal(|ui| {
            ui.label(format!("{:.2} 秒", duration(b) / 1000.));
            if ui.button("合成配音").clicked() {
                tts = true;
            }
        });
        ui.collapsing("配音设置", |ui| -> Result<()> {
            ui.label("HTTP TTS 地址");
            ui.text_edit_singleline(endpoint);
            ui.add(DragValue::new(voice).prefix("音色 ID "));
            num(ui, b, "speed", "语速", 1., 0.25, 3., 0.05);
            if ui.button("导入录音").clicked()
                && let Some(src) = rfd::FileDialog::new()
                    .add_filter("音频", &["wav", "mp3", "ogg", "flac", "m4a"])
                    .pick_file()
            {
                let url = media::write_asset(
                    &path,
                    &std::fs::read(&src)?,
                    src.extension().unwrap().to_str().unwrap_or("wav"),
                )?;
                let ms = media::record_timing(&root, &url)?;
                b["ttsConfig"] = json!({"duration":ms,"audioPath":url});
            }
            if let Some(s) = b["ttsConfig"]["audioPath"].as_str() {
                ui.label(root.join(s).display().to_string());
                if ui.button("移除录音").clicked() {
                    b.as_object_mut().unwrap().remove("ttsConfig");
                }
            }
            Ok(())
        })
        .body_returned
        .transpose()?;
    }
    ui.separator();
    ui.strong("动作与运镜");
    let obj = objs.iter().find(|o| o["id"] == selected);
    ui.horizontal_wrapped(|ui|{
        for (kind,name) in [("set_transform","定位"),("tween_transform","补间"),("set_visual","显隐"),("set_mask","遮罩"),("set_composite","组合模式"),("set_scene_structure","改组"),("set_light","切换灯光"),("set_screen_effect","切换转场"),("camera_move","运镜"),("camera_cut","切镜"),("camera_shake","震屏"),("camera_follow","跟随"),("set_text","换字"),("tween_text","文字渐变"),("set_text_reveal","打字"),("set_lifecycle","出生 / 消失"),("set_anim","动画"),("set_material","换素材"),("set_audio","音效"),("tween_light","灯光"),("tween_screen_effect","转场")]{
            let camera=kind.starts_with("camera");let duration=kind.starts_with("tween")||matches!(kind,"camera_move"|"camera_shake"|"camera_follow");
            if ui.add_enabled(obj.is_some()||camera,egui::Button::new(name)).clicked(){
                let params=match kind{
                    "camera_move"|"camera_cut"=>json!({"x":cam["x"],"y":cam["y"],"zoom":cam["zoom"]}),
                    "camera_shake"=>json!({"intensity":12,"frequency":12,"decay":true}),
                    "camera_follow"=>json!({"followTarget":selected}),
                    "set_mask"=>json!({"shape":"ellipse"}),
                    "set_composite"=>json!({"compositeMode":"entity"}),
                    "set_scene_structure"=>json!({"operations":[{"id":uid(),"kind":"reparent","objectIds":[selected],"parentId":null}]}),
                    "set_visual"=>json!({"visible":false}),
                    "set_text"=>json!({"content":"文字"}),
                    "set_anim"=>json!({"animations":[{"animName":obj.and_then(|o|o["animations"].as_object()?.values().next()).map(|a|st(a,"name")).unwrap_or(""),"action":"play"}]}),
                    "set_text_reveal"=>json!({"action":"play","mode":"typewriter"}),
                    "tween_text"=>json!({"color":"#ffffff","fontSize":56}),
                    "set_lifecycle"=>json!({"spawned":true,"autoDespawnOnBlockEnd":true}),
                    "set_material"=>json!({"materialId":obj.map(|o|st(o,"currentMaterialId")).unwrap_or("")}),
                    "set_audio"=>json!({"action":"play"}),
                    "tween_light"|"set_light"=>json!({"lightIntensity":1.5}),
                    "tween_screen_effect"|"set_screen_effect"=>json!({"openRatio":0}),
                    _=>{let o=obj.unwrap();json!({"x":o["x"],"y":o["y"],"scaleX":o["scaleX"],"scaleY":o["scaleY"],"rotation":o["rotation"],"alpha":o["alpha"]})}
                };
                push(b,"actions",json!({"id":uid(),"type":kind,"category":if duration{"duration"}else{"point"},"target":if camera{"camera"}else if kind=="set_scene_structure"{"_scene_"}else{&selected},"slotIndex":0,"slotSpan":slots(b).len()-1,"easing":"linear","params":params}));
            }
        }
    });
    let max = slots(b).len() - 1;
    let mut remove = None;
    if let Some(actions) = b["actions"].as_array_mut() {
        for (i, a) in actions.iter_mut().enumerate() {
            ui.push_id(i, |ui| {
                ui.separator();
                let k = st(a, "type").to_string();
                ui.horizontal(|ui| {
                    ui.strong(&k);
                    if ui.small_button("删除").clicked() {
                        remove = Some(i)
                    }
                });
                if !k.starts_with("camera") && k != "set_scene_structure" {
                    choice(ui, a, "target", "对象", &opts)
                }
                let mut start = n(a, "slotIndex", 0.) as usize;
                if ui
                    .add(
                        DragValue::new(&mut start)
                            .range(0..=max - 1)
                            .prefix("起始槽 "),
                    )
                    .changed()
                {
                    a["slotIndex"] = json!(start)
                }
                if a["category"] == "duration" {
                    let mut span = n(a, "slotSpan", 1.) as usize;
                    if ui
                        .add(
                            DragValue::new(&mut span)
                                .prefix("跨度 ")
                                .range(1..=max.saturating_sub(start).max(1)),
                        )
                        .changed()
                    {
                        a["slotSpan"] = json!(span)
                    }
                    easing(ui, a);
                }
                let target = objs.iter().find(|v| v["id"] == a["target"]);
                let q = &mut a["params"];
                match k.as_str() {
                    "camera_move" | "camera_cut" => camera(ui, q),
                    "camera_follow" => choice(ui, q, "followTarget", "目标", &opts),
                    "camera_shake" => {
                        num(ui, q, "intensity", "强度", 12., 0., 100., 0.1);
                        num(ui, q, "frequency", "频率", 12., 0., 100., 0.1);
                    }
                    "set_mask" => {
                        choice(
                            ui,
                            q,
                            "shape",
                            "形状",
                            &[("ellipse", "椭圆"), ("rectangle", "矩形")],
                        );
                        num(ui, q, "width", "宽", 200., 1., 10000., 1.);
                        num(ui, q, "height", "高", 200., 1., 10000., 1.);
                        ui.collapsing("替换遮罩目标", |ui| {
                            for &(id, label) in &opts {
                                if target.is_some_and(|v| v["id"] == id) {
                                    continue;
                                }
                                let mut checked = arr(q, "targetIds").iter().any(|v| v == id);
                                if ui.checkbox(&mut checked, label).changed() {
                                    if checked {
                                        push(q, "targetIds", json!(id))
                                    } else if let Some(ids) = q["targetIds"].as_array_mut() {
                                        ids.retain(|v| v != id)
                                    }
                                }
                            }
                        });
                    }
                    "set_composite" => choice(
                        ui,
                        q,
                        "compositeMode",
                        "模式",
                        &[("entity", "实体"), ("union", "联合")],
                    ),
                    "set_scene_structure" => {
                        if let Some(operations) = q.get_mut("operations").and_then(V::as_array_mut)
                        {
                            for (index, op) in operations.iter_mut().enumerate() {
                                ui.push_id(index, |ui| {
                                    let field = if op["kind"] == "reparent" {
                                        "objectIds"
                                    } else {
                                        "memberIds"
                                    };
                                    ui.label(format!(
                                        "{} · {} 个成员",
                                        st(op, "kind"),
                                        arr(op, field).len()
                                    ));
                                    if op["kind"] == "group" {
                                        check(ui, op, "autoRestoreOnBlockEnd", "段末还原", true);
                                    }
                                    let parent = if op["kind"] == "ungroup" {
                                        "restoreParentId"
                                    } else {
                                        "parentId"
                                    };
                                    let groups = objs
                                        .iter()
                                        .filter(|o| {
                                            o["type"] == "composite"
                                                && o["id"] != op["groupId"]
                                                && !arr(op, field).iter().any(|id| {
                                                    within(&objs, o, id.as_str().unwrap_or(""))
                                                })
                                        })
                                        .map(|o| (st(o, "id"), st(o, "name")))
                                        .collect::<Vec<_>>();
                                    choice(ui, op, parent, "父组合", &groups);
                                    if ui.small_button("移到根层").clicked() {
                                        op[parent] = V::Null;
                                    }
                                    if op["kind"] == "reparent" {
                                        for &(id, label) in &opts {
                                            if objs.iter().any(|o| {
                                                o["id"] == op[parent] && within(&objs, o, id)
                                            }) {
                                                continue;
                                            }
                                            let mut checked =
                                                arr(op, field).iter().any(|v| v == id);
                                            if ui.checkbox(&mut checked, label).changed() {
                                                if checked {
                                                    push(op, field, json!(id))
                                                } else if let Some(ids) = op[field].as_array_mut() {
                                                    ids.retain(|v| v != id)
                                                }
                                            }
                                        }
                                    }
                                });
                            }
                        }
                    }
                    "set_transform" | "tween_transform" => geometry(ui, q),
                    "set_anim" => {
                        let names = target
                            .and_then(|v| v["animations"].as_object())
                            .into_iter()
                            .flat_map(|m| m.values())
                            .map(|a| (st(a, "name"), st(a, "name")))
                            .collect::<Vec<_>>();
                        if let Some(items) = q["animations"].as_array_mut() {
                            for (i, v) in items.iter_mut().enumerate() {
                                ui.push_id(i, |ui| {
                                    if names.is_empty() {
                                        text(ui, v, "animName", "动作名称", false);
                                    } else {
                                        choice(ui, v, "animName", "动画", &names);
                                    }
                                    choice(
                                        ui,
                                        v,
                                        "action",
                                        "操作",
                                        &[("play", "播放"), ("stop", "停止")],
                                    );
                                    choice(
                                        ui,
                                        v,
                                        "timingMode",
                                        "播放时机",
                                        &[("continuous", "连续"), ("tts_speech", "仅语音段")],
                                    );
                                    check(ui, v, "autoStopOnBlockEnd", "本段结束停止", false);
                                });
                            }
                        }
                        if ui.button("＋ 同槽动画").clicked() {
                            push(q, "animations", json!({"animName":"","action":"play"}))
                        }
                    }
                    "tween_text" => {
                        color(ui, q, "color", "颜色");
                        num(ui, q, "fontSize", "字号", 48., 1., 500., 1.);
                    }
                    "set_lifecycle" => {
                        check(ui, q, "spawned", "存在", true);
                        check(ui, q, "autoDespawnOnBlockEnd", "段末消失", true);
                    }
                    "set_text_reveal" => choice(
                        ui,
                        q,
                        "action",
                        "打字",
                        &[("play", "开始"), ("stop", "完成")],
                    ),
                    "set_material" => {
                        if let Some(o) = target {
                            let opts = arr(o, "materials")
                                .iter()
                                .map(|m| (st(m, "id"), st(m, "name")))
                                .collect::<Vec<_>>();
                            choice(ui, q, "materialId", "素材", &opts);
                        }
                    }
                    "set_text" => {
                        text(ui, q, "content", "内容", true);
                    }
                    "set_visual" => check(ui, q, "visible", "显示", true),
                    "set_audio" => choice(
                        ui,
                        q,
                        "action",
                        "控制",
                        &[
                            ("play", "播放"),
                            ("stop", "停止"),
                            ("pause", "暂停"),
                            ("resume", "继续"),
                        ],
                    ),
                    "tween_light" | "set_light" => {
                        num(ui, q, "lightIntensity", "强度", 1., 0., 2., 0.01)
                    }
                    "tween_screen_effect" | "set_screen_effect" => {
                        num(ui, q, "openRatio", "开合", 1., 0., 2., 0.01)
                    }
                    _ => {
                        ui.label(q.to_string());
                    }
                }
            });
        }
        if let Some(i) = remove {
            actions.remove(i);
        }
    }
    Ok(tts)
}
