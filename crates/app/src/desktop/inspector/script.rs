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
            actions_panel(ui, b, &objs, &opts, &selected, &cam)
        });
    });
    Ok(tts)
}

fn subtitle_panel(ui: &mut Ui, d: &mut Document, idx: usize) {
    captions::panel(ui, d, idx);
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

pub(in crate::desktop) fn actions_panel(
    ui: &mut Ui,
    b: &mut V,
    objs: &[V],
    opts: &[(&str, &str)],
    selected: &str,
    cam: &V,
) {
    let obj = objs.iter().find(|o| o["id"] == selected);
    let boundaries = slots(b);
    let last = boundaries.len().saturating_sub(2);
    let slot_id = ui.scope_id().with("add-at-slot");
    let mut slot = ui
        .data(|m| m.get_temp::<usize>(slot_id))
        .unwrap_or(0)
        .min(last);
    if ui
        .add(
            DragValue::new(&mut slot)
                .prefix("新增动作起始槽  ")
                .range(0..=last),
        )
        .changed()
    {
        ui.data_mut(|m| m.insert_temp(slot_id, slot));
    }
    ui.weak(format!(
        "{} ms · {}",
        boundaries[slot].0.round(),
        boundaries[slot].1
    ));
    ui.horizontal_wrapped(|ui|{
        for (kind,name) in [("set_transform","定位"),("tween_transform","补间"),("set_visual","显隐"),("set_mask","遮罩"),("set_composite","组合模式"),("set_scene_structure","改组"),("set_light","切换灯光"),("set_screen_effect","切换转场"),("camera_move","运镜"),("camera_cut","切镜"),("camera_shake","震屏"),("camera_follow","跟随"),("set_text","换字"),("tween_text","文字渐变"),("set_text_reveal","打字"),("set_lifecycle","出生 / 消失"),("set_anim","动画"),("set_material","换素材"),("set_audio","音效"),("tween_light","灯光"),("tween_screen_effect","转场")]{
            let camera=kind.starts_with("camera");let duration=kind.starts_with("tween")||matches!(kind,"camera_move"|"camera_shake"|"camera_follow");
            let category=if duration{"duration"}else{"point"};
            let span=if camera { camera_span(arr(b,"actions"),kind,category,slot,last+1-slot) }else{last+1-slot};
            let conflict=span==0;
            if ui.add_enabled((obj.is_some()||camera)&&!conflict,egui::Button::new(name)).on_disabled_hover_text(if conflict{"目标槽与已有镜头动作冲突"}else{"请先选择对象"}).clicked(){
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
                if arr(b,"actions").is_empty(){b["aaSlotVersion"]=json!(2);}
                push(b,"actions",json!({"id":uid(),"type":kind,"category":if duration{"duration"}else{"point"},"target":if camera{"camera"}else if kind=="set_scene_structure"{"_scene_"}else{selected},"slotIndex":slot,"slotSpan":span,"easing":"linear","params":params}));
            }
        }
    });
    let max = boundaries.len() - 1;
    let marks = arr(&b["ttsConfig"], "aaCharacters").to_vec();
    let mut remove = None;
    if let Some(actions) = b.get_mut("actions").and_then(V::as_array_mut) {
        let mut reorder = None;
        let order = action_controls::filter(ui, actions, objs, selected);
        let mut clear = false;
        if !order.is_empty() {
            ui.menu_button(
                format!("清除显示的 {} 个动作…", order.len()),
                |ui| {
                    if ui.button("确认删除这些动作").clicked() {
                        clear = true;
                        ui.close();
                    }
                },
            );
        }
        if clear {
            let mut i = 0;
            actions.retain(|_| {
                i += 1;
                !order.contains(&(i - 1))
            });
            return;
        }
        for (rank, &i) in order.iter().enumerate() {
            let before = actions[i].clone();
            let a = &mut actions[i];
            ui.push_id(i, |ui| {
                ui.separator();
                let k = st(a, "type").to_string();
                ui.horizontal(|ui| {
                    ui.strong(format!("{} · {}", rank + 1, k));
                    if ui.small_button("删除").clicked() {
                        remove = Some(i)
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    for (label, dir) in [("提前", -1), ("延后", 1), ("同槽恢复默认", 0)] {
                        if ui.small_button(label).clicked() {
                            reorder = Some((i, dir));
                        }
                    }
                });
                if !k.starts_with("camera") && k != "set_scene_structure" {
                    choice(ui, a, "target", "对象", opts)
                }
                if !marks.is_empty() {
                    let mut pos = a["aaCharacter"]
                        .as_u64()
                        .map_or(0, |i| i.saturating_add(1) as usize);
                    if ui
                        .add(
                            DragValue::new(&mut pos)
                                .range(0..=marks.len())
                                .prefix("触发字序（0 用槽） "),
                        )
                        .changed()
                    {
                        if pos == 0 {
                            a.as_object_mut().unwrap().remove("aaCharacter");
                        } else {
                            a["aaCharacter"] = json!(pos - 1);
                        }
                    }
                    if pos > 0
                        && let Some(m) = marks.get(pos - 1)
                    {
                        ui.weak(format!("{} · {} ms", st(m, "text"), m["startMs"]));
                    }
                }
                action_controls::time_bar(ui, a, &boundaries);
                let mut start = n(a, "slotIndex", 0.) as usize;
                if ui
                    .add_enabled(
                        !(a["type"] == "set_lifecycle" && a["params"]["spawned"] == true),
                        DragValue::new(&mut start)
                            .range(0..=max - 1)
                            .prefix("起始槽 "),
                    )
                    .changed()
                {
                    a["slotIndex"] = json!(start);
                    if a["category"] == "duration" {
                        a["slotSpan"] = json!(
                            (n(a, "slotSpan", 1.) as usize)
                                .clamp(1, max.saturating_sub(start).max(1))
                        );
                    }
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
                    "camera_follow" => {
                        choice(ui, q, "followTarget", "目标", opts);
                        text(ui, q, "followTarget", "对象 ID 或唯一别名", false);
                        check(ui, q, "smoothEntry", "平滑入场", false);
                        if q["smoothEntry"] == true {
                            num(
                                ui,
                                q,
                                "smoothEntryDuration",
                                "入场时长 (ms)",
                                300.,
                                1.,
                                60000.,
                                1.,
                            );
                        }
                        action_controls::offsets(ui, q);
                        num(ui, q, "zoom", "变焦", 1., 0.01, 100., 0.01);
                    }
                    "camera_shake" => {
                        check(ui, q, "decay", "强度衰减", false);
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
                            for &(id, label) in opts {
                                if !target.is_some_and(|v| {
                                    objs.iter()
                                        .any(|o| o["id"] == id && mask_target(objs, v, o))
                                }) {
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
                    "set_composite" => {
                        choice(
                            ui,
                            q,
                            "compositeMode",
                            "模式",
                            &[("entity", "实体"), ("union", "联合")],
                        );
                        action_controls::chain(ui, q, target, objs);
                    }
                    "set_scene_structure" => {
                        if ui.small_button("＋ 结构操作").clicked() {
                            push(
                                q,
                                "operations",
                                json!({"id":uid(),"kind":"reparent","objectIds":[]}),
                            );
                        }
                        let mut delete_op = None;
                        if let Some(operations) = q.get_mut("operations").and_then(V::as_array_mut)
                        {
                            for (index, op) in operations.iter_mut().enumerate() {
                                ui.push_id(index, |ui| {
                                    choice(
                                        ui,
                                        op,
                                        "kind",
                                        "结构操作",
                                        &[
                                            ("reparent", "换父级"),
                                            ("group", "成组"),
                                            ("ungroup", "解组"),
                                        ],
                                    );
                                    if ui.small_button("移除此操作").clicked() {
                                        delete_op = Some(index);
                                    }
                                    if op["kind"] != "reparent" {
                                        let groups = objs
                                            .iter()
                                            .filter(|o| o["type"] == "composite")
                                            .map(|o| (st(o, "id"), st(o, "name")))
                                            .collect::<Vec<_>>();
                                        let old = op["groupId"].clone();
                                        choice(ui, op, "groupId", "目标组合", &groups);
                                        if op["kind"] == "group"
                                            && ui.small_button("新建临时组合").clicked()
                                        {
                                            op["groupId"] = json!(uid());
                                        }
                                        if !groups.iter().any(|(id, _)| *id == st(op, "groupId")) {
                                            text(ui, op, "groupId", "临时组合 ID", false);
                                        }
                                        if old != op["groupId"]
                                            && groups.iter().any(|(id, _)| *id == st(op, "groupId"))
                                        {
                                            op["memberIds"] = json!(
                                                objs.iter()
                                                    .filter(|o| o["parentId"] == op["groupId"])
                                                    .map(|o| &o["id"])
                                                    .collect::<Vec<_>>()
                                            );
                                        }
                                    }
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
                                                    within(objs, o, id.as_str().unwrap_or(""))
                                                })
                                        })
                                        .map(|o| (st(o, "id"), st(o, "name")))
                                        .collect::<Vec<_>>();
                                    choice(ui, op, parent, "父组合", &groups);
                                    if ui.small_button("移到根层").clicked() {
                                        op[parent] = V::Null;
                                    }
                                    {
                                        for &(id, label) in opts {
                                            if op["kind"] != "reparent"
                                                && objs.iter().any(|o| {
                                                    o["id"] == op["groupId"] && within(objs, o, id)
                                                })
                                            {
                                                continue;
                                            }
                                            if objs.iter().any(|o| {
                                                o["id"] == op[parent] && within(objs, o, id)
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
                            if let Some(j) = delete_op {
                                operations.remove(j);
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
                        if let Some(items) = q.get_mut("animations").and_then(V::as_array_mut) {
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
                                    ui.horizontal_wrapped(|ui| {
                                        for (label, value) in [
                                            ("沿用循环", V::Null),
                                            ("循环", json!(true)),
                                            ("单次", json!(false)),
                                        ] {
                                            if ui
                                                .selectable_label(v["loop"] == value, label)
                                                .clicked()
                                            {
                                                v["loop"] = value;
                                            }
                                        }
                                    });
                                    check(ui, v, "autoStopOnBlockEnd", "本段结束停止", false);
                                });
                            }
                        }
                        if ui.button("＋ 同槽动画").clicked() {
                            push(q, "animations", json!({"animName":"","action":"play"}))
                        }
                    }
                    "set_text" | "tween_text" => {
                        action_controls::text_style(ui, q, k == "set_text")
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
                    "set_visual" => {
                        check(ui, q, "visible", "显示", true);
                        check(ui, q, "flipX", "镜像", false);
                        num(ui, q, "zIndex", "层级", 1., -99999., 99999., 1.);
                    }
                    "set_audio" => {
                        choice(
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
                        );
                        let layer = target.unwrap_or(&V::Null);
                        check(ui, q, "loop", "循环", layer["loop"] == true);
                        num(
                            ui,
                            q,
                            "volume",
                            "音量",
                            n(layer, "volume", 1.),
                            0.,
                            2.,
                            0.01,
                        );
                        num(
                            ui,
                            q,
                            "fadeIn",
                            "淡入 ms",
                            n(layer, "fadeIn", 0.),
                            0.,
                            60000.,
                            5.,
                        );
                        num(
                            ui,
                            q,
                            "fadeOut",
                            "淡出 ms",
                            n(layer, "fadeOut", 0.),
                            0.,
                            60000.,
                            5.,
                        );
                    }
                    "tween_light" | "set_light" => action_controls::light(ui, q, k == "set_light"),
                    "tween_screen_effect" | "set_screen_effect" => {
                        action_controls::screen(ui, q, opts, k == "set_screen_effect")
                    }
                    _ => {
                        ui.label(q.to_string());
                    }
                }
            });
            if (before["slotIndex"] != actions[i]["slotIndex"]
                || before["slotSpan"] != actions[i]["slotSpan"])
                && actions
                    .iter()
                    .enumerate()
                    .any(|(j, b)| i != j && camera_conflict(&actions[i], b))
            {
                actions[i] = before;
                ui.colored_label(egui::Color32::LIGHT_RED, "镜头动作冲突，已保留原槽位");
            }
        }
        if let Some((i, dir)) = reorder {
            action_controls::reorder(actions, i, dir);
        }
        if let Some(i) = remove {
            actions.remove(i);
        }
    }
}
#[test]
fn action_inspector_does_not_write_defaults() {
    let mut b = json!({"id":"b","type":"action","duration":1000,"actions":[]});
    for kind in [
        "camera_cut",
        "camera_shake",
        "camera_move",
        "camera_follow",
        "set_light",
        "tween_light",
        "set_text",
        "tween_text",
        "set_audio",
        "set_anim",
        "set_screen_effect",
        "tween_screen_effect",
        "set_composite",
        "set_scene_structure",
        "set_visual",
        "set_lifecycle",
        "set_transform",
    ] {
        push(
            &mut b,
            "actions",
            json!({"id":kind,"type":kind,"target":"obj","slotIndex":0,"category":"point","params":{}}),
        );
    }
    let old = b.clone();
    let ctx = egui::Context::default();
    let _ = ctx.run_ui(Default::default(), |ui| {
        ui.set_max_width(310.);
        actions_panel(
            ui,
            &mut b,
            &[json!({"id":"obj","type":"prop"})],
            &[("obj", "对象")],
            "obj",
            &V::Null,
        );
    });
    assert_eq!(b, old);
}
