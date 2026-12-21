mod acting;
use super::*;
use crate::project::cast::{bind, on_stage, speaker_actor};
pub fn script_panel(
    ui: &mut Ui,
    d: &mut Document,
    center: &mut crate::desktop::models::Center,
    voice: &mut u32,
    endpoint: &mut String,
) -> Result<bool> {
    add_menu(ui, d);
    script_detail(ui, d, center, voice, endpoint)
}

pub(super) fn kind_label(block: &V) -> &'static str {
    match st(block, "type") {
        "dialogue" => "对白",
        "action" => "演出",
        _ => "旁白",
    }
}

pub(super) fn add_menu(ui: &mut Ui, d: &mut Document) -> bool {
    let mut added = false;
    ui.menu_button("＋ 新建片段", |ui| {
        for (kind, name) in [
            ("narration", "旁白"),
            ("dialogue", "对白"),
            ("action", "演出"),
        ] {
            if ui.button(name).clicked() {
                let mut block = json!({"type":kind,"id":uid(),"actions":[]});
                if kind == "action" {
                    block["duration"] = json!(2000);
                } else {
                    block["text"] = json!("");
                }
                if kind == "dialogue" {
                    block["instanceId"] = json!(d.object);
                    let actor = speaker_actor(d.scene(), &block).to_owned();
                    bind(&mut block, &actor, &d.object);
                }
                push(d.scene_mut(), "script", block);
                d.block = arr(d.scene(), "script").len() - 1;
                added = true;
                ui.close();
            }
        }
    });
    added
}

pub(in crate::desktop) fn script_detail(
    ui: &mut Ui,
    d: &mut Document,
    center: &mut crate::desktop::models::Center,
    voice: &mut u32,
    endpoint: &mut String,
) -> Result<bool> {
    let mut tts = false;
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
    let actors = arr(&d.p, "actors")
        .iter()
        .map(|actor| {
            let id = st(actor, "id");
            let instance = on_stage(d.scene(), id).map_or("", |obj| st(obj, "id"));
            (
                id.to_owned(),
                st(actor, "name").to_owned(),
                instance.to_owned(),
            )
        })
        .collect::<Vec<_>>();
    let selected_actor = speaker_actor(d.scene(), &d.scene()["script"][idx]).to_owned();
    egui::CollapsingHeader::new("字幕 · 自动生成与样式")
        .default_open(std::env::var("ANIMATION_AGENT_SMOKE").as_deref() == Ok("inspector-script"))
        .show(ui, |ui| subtitle_panel(ui, d, idx));
    let blocks = d.scene_mut()["script"].as_array_mut().unwrap();
    let mut edited = false;
    let mut destination = idx;
    ui.horizontal(|ui| {
        ui.strong(kind_label(&blocks[idx]));
        ui.weak(format!("{:.2} 秒", duration(&blocks[idx]) / 1000.));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.menu_button("⋯", |ui| {
                if ui
                    .add_enabled(idx > 0, egui::Button::new("上移片段"))
                    .clicked()
                {
                    destination = idx - 1;
                    blocks.swap(idx, destination);
                    edited = true;
                    ui.close();
                }
                if ui
                    .add_enabled(idx + 1 < count, egui::Button::new("下移片段"))
                    .clicked()
                {
                    destination = idx + 1;
                    blocks.swap(idx, destination);
                    edited = true;
                    ui.close();
                }
                if ui.button("删除片段").clicked() {
                    blocks.remove(idx);
                    edited = true;
                    ui.close();
                }
            })
            .response
            .on_hover_text("移动或删除片段");
        });
    });
    if edited {
        d.block = destination;
        d.normalize();
        return Ok(false);
    }
    let b = &mut blocks[idx];
    if b["type"] == "action" {
        num(ui, b, "duration", "时长 ms", 2000., 10., 600000., 10.);
    } else {
        if b["type"] == "dialogue" {
            let old = st(b, "instanceId").to_owned();
            let display = actors
                .iter()
                .find(|(id, _, _)| id == &selected_actor)
                .map(|(_, name, _)| name.as_str())
                .or_else(|| {
                    opts.iter()
                        .find(|(id, _)| *id == old)
                        .map(|(_, name)| *name)
                })
                .unwrap_or("未指定");
            let mut picked = None;
            ui.label("说话人");
            egui::ComboBox::from_id_salt("dialogue-speaker")
                .selected_text(display)
                .width(ui.available_width().min(220.))
                .truncate()
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(selected_actor.is_empty() && old.is_empty(), "未指定")
                        .clicked()
                    {
                        picked = Some(("", ""));
                    }
                    if !actors.is_empty() {
                        ui.separator();
                        ui.weak("项目人物");
                        for (actor, name, instance) in &actors {
                            let label = if instance.is_empty() {
                                format!("{name}（待选模型）")
                            } else {
                                name.clone()
                            };
                            if ui
                                .selectable_label(*actor == selected_actor, label)
                                .clicked()
                            {
                                picked = Some((actor.as_str(), instance.as_str()));
                            }
                        }
                    }
                    ui.separator();
                    ui.weak("场景对象");
                    for o in &objs {
                        let id = st(o, "id");
                        if o["extraInfo"]["actorId"].is_string() {
                            continue;
                        }
                        if ui
                            .selectable_label(selected_actor.is_empty() && id == old, st(o, "name"))
                            .clicked()
                        {
                            picked = Some(("", id));
                        }
                    }
                });
            if let Some((actor, instance)) = picked {
                if actor != selected_actor || (actor.is_empty() && instance != old) {
                    b.as_object_mut().unwrap().remove("ttsConfig");
                }
                bind(b, actor, instance);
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
            if ui.add(elegance::Button::new("合成配音")).clicked() {
                tts = true;
            }
            ui.weak(if b["ttsConfig"]["audioPath"].is_string() {
                "已有配音"
            } else {
                "待配音"
            });
        });
        section(ui, "配音设置", false, |ui| -> Result<()> {
            center.controls(ui, endpoint, voice);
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
                let (ms, keys) = media::record_timing(&root, &url)?;
                let previous = b["ttsConfig"]["aaPerformance"].clone();
                b["ttsConfig"] = json!({"duration":ms,"audioPath":url,"aaLipKeys":keys});
                if previous.is_object() {
                    b["ttsConfig"]["aaPerformance"] = previous;
                }
            }
            if let Some(s) = b["ttsConfig"]["audioPath"].as_str() {
                let file = root.join(s).display().to_string();
                ui.add(egui::Label::new(&file).truncate())
                    .on_hover_text(&file);
                crate::library::lip_track(ui, &root, &mut b["ttsConfig"])?;
                if ui.button("移除录音").clicked() {
                    b.as_object_mut().unwrap().remove("ttsConfig");
                }
            }
            if b["type"] == "dialogue" {
                acting::panel(ui, b, &root, &objs);
            }
            Ok(())
        })
        .transpose()?;
    }
    ui.push_id(st(b, "id").to_owned(), |ui| {
    section(ui, "动作与运镜", false, |ui| {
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
    let marks=arr(&b["ttsConfig"],"aaCharacters").to_vec();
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
                if !marks.is_empty(){
                    let mut pos=a["aaCharacter"].as_u64().map_or(0,|i|i.saturating_add(1) as usize);
                    if ui.add(DragValue::new(&mut pos).range(0..=marks.len()).prefix("触发字序（0 用槽） ")).changed(){
                        if pos==0{a.as_object_mut().unwrap().remove("aaCharacter");}else{a["aaCharacter"]=json!(pos-1);}
                    }
                    if pos>0 && let Some(m)=marks.get(pos-1){ui.weak(format!("{} · {} ms",st(m,"text"),m["startMs"]));}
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
    });
    });
    Ok(tts)
}

fn subtitle_panel(ui: &mut Ui, d: &mut Document, idx: usize) {
    let mut v = subtitles::style(&d.scene()["aaSubtitles"]);
    let before = v.clone();
    check(ui, &mut v, "enabled", "本场景显示字幕并烧录到视频", true);
    text(
        ui,
        &mut v,
        "fontFamily",
        "系统字体名称（留空自动选择）",
        false,
    );
    ui.horizontal_wrapped(|ui| {
        num(ui, &mut v, "fontSize", "字号", 44., 12., 110., 1.);
        choice(
            ui,
            &mut v,
            "fontWeight",
            "字重",
            &[("normal", "常规"), ("bold", "粗体")],
        );
    });
    ui.horizontal_wrapped(|ui| {
        color(ui, &mut v, "color", "文字");
        color(ui, &mut v, "stroke", "描边");
    });
    ui.horizontal_wrapped(|ui| {
        num(ui, &mut v, "strokeThickness", "描边宽度", 3., 0., 10., 1.);
        check(ui, &mut v, "dropShadow", "投影", false);
    });
    num(ui, &mut v, "margin", "底部留白 %", 5., 0., 60., 0.5);
    if ui.small_button("恢复默认样式").clicked() {
        v = subtitles::style(&V::Null);
        v["enabled"] = before["enabled"].clone();
    }
    if v != before {
        d.scene_mut()["aaSubtitles"] = v;
    }
    if ui.button("导出本场景 SRT…").clicked()
        && let Some(path) = rfd::FileDialog::new()
            .add_filter("SubRip", &["srt"])
            .set_file_name("字幕.srt")
            .save_file()
    {
        let result = std::fs::write(path, subtitles::srt(d.root(), d.scene()));
        if let Err(err) = result {
            rfd::MessageDialog::new()
                .set_title("字幕导出失败")
                .set_description(err.to_string())
                .show();
        }
    }
    ui.separator();
    let b = &mut d.scene_mut()["script"][idx];
    if !arr(&b["ttsConfig"], "aaCharacters").is_empty() {
        let mut show = b["ttsConfig"]["aaHighlight"] == true;
        if ui.checkbox(&mut show, "逐字高亮").changed() {
            b["ttsConfig"]["aaHighlight"] = json!(show);
        }
    }
    let b = &d.scene()["script"][idx];
    if b["type"] == "action" {
        ui.weak("演出片段不生成字幕");
        return;
    }
    let manual = b["aaSubtitleCues"].is_array();
    if b["ttsConfig"]["audioPath"].is_string() && !manual {
        let estimate = ui.button("根据录音停顿估算逐字时间").clicked();
        let path = if ui.button("精确对齐 · 导入逐字 JSON…").clicked() {
            rfd::FileDialog::new()
                .add_filter("逐字时间戳", &["json"])
                .pick_file()
        } else {
            None
        };
        if estimate || path.is_some() {
            let root = d.root().to_owned();
            if let Err(e) = crate::desktop::models::recording::align_block(
                &mut d.scene_mut()["script"][idx],
                &root,
                path,
            ) {
                rfd::MessageDialog::new()
                    .set_title("对齐失败")
                    .set_description(e.to_string())
                    .show();
            }
            return;
        }
    }
    let timing = if manual {
        None
    } else {
        speech_timing(d.root(), b)
    };
    let data = timing.as_deref().unwrap_or(&V::Null);
    let mut cues = subtitles::cues(b, data);
    let dur = duration(b);
    if !manual {
        ui.strong(if b["ttsConfig"]["aaAlignment"] == "provided" {
            "逐字 · 已导入时间戳"
        } else if b["ttsConfig"]["aaAlignment"] == "estimated" {
            "逐字 · 估算时间"
        } else if arr(data, "speechSegments").is_empty() {
            "自动 · 按台词和时长估算"
        } else {
            "自动 · 按配音停顿对齐"
        });
        for c in &cues {
            ui.label(format!(
                "{:.2} – {:.2} s   {}",
                n(c, "startMs", 0.) / 1000.,
                n(c, "endMs", 0.) / 1000.,
                st(c, "text")
            ));
        }
        if ui.button("转为手动编辑").clicked() {
            d.scene_mut()["script"][idx]["aaSubtitleCues"] = V::Array(cues);
        }
    } else {
        ui.weak("手动字幕 · 相对片段起点（毫秒），不跟随配音更新");
        if ui.button("清除手动修改，恢复自动").clicked() {
            d.scene_mut()["script"][idx]
                .as_object_mut()
                .unwrap()
                .remove("aaSubtitleCues");
            return;
        }
        let mut prev = 0.;
        let mut remove = None;
        for i in 0..cues.len() {
            let next = cues
                .get(i + 1)
                .map_or(dur, |c| n(c, "startMs", dur).min(dur));
            let c = &mut cues[i];
            ui.push_id(i, |ui| {
                text(ui, c, "text", &format!("字幕 {}", i + 1), false);
                ui.horizontal_wrapped(|ui| {
                    num(
                        ui,
                        c,
                        "startMs",
                        "起",
                        0.,
                        prev,
                        (n(c, "endMs", dur).min(dur) - 1.).max(prev),
                        10.,
                    );
                    let min = n(c, "startMs", 0.) + 1.;
                    num(ui, c, "endMs", "止", dur, min, next.max(min), 10.);
                    if ui.small_button("删除").clicked() {
                        remove = Some(i);
                    }
                });
            });
            prev = n(c, "endMs", dur);
        }
        if let Some(i) = remove {
            cues.remove(i);
        }
        if ui
            .add_enabled(prev < dur, egui::Button::new("末尾添加字幕"))
            .clicked()
        {
            cues.push(json!({"text":"","startMs":prev,"endMs":dur}));
        }
        if arr(b, "aaSubtitleCues") != cues {
            d.scene_mut()["script"][idx]["aaSubtitleCues"] = V::Array(cues);
        }
    }
}
