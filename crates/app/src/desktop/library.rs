use crate::{
    document::{Document, push},
    editor::{now, uid},
    inspector::{check, choice, num, text},
    media::write_asset,
    timeline::*,
};
use anyhow::{Context, Result, ensure};
use egui::Ui;
use serde_json::{Value as V, json};
use std::{fs, path::Path};

#[path = "lip_ui.rs"]
mod lip_ui;
pub(crate) use lip_ui::{layer_mouth, lip_track};

fn images(project: &Path) -> Result<Vec<V>> {
    let Some(mut files) = rfd::FileDialog::new()
        .add_filter("帧图片", &["png", "jpg", "jpeg", "gif", "webp"])
        .pick_files()
    else {
        return Ok(vec![]);
    };
    files.sort();
    files
        .iter()
        .map(|file| {
            image::image_dimensions(file)?;
            let ext = file
                .extension()
                .and_then(|v| v.to_str())
                .context("缺少扩展名")?;
            let url = write_asset(project, &fs::read(file)?, ext)?;
            Ok(json!({"id":uid(),"url":url}))
        })
        .collect()
}
fn frames(ui: &mut Ui, project: &Path, v: &mut V, expression: bool) -> Result<()> {
    let key = if expression {
        "speakingFrames"
    } else {
        "frames"
    };
    if expression {
        ui.horizontal_wrapped(|ui| {
            let mut anchor = v["anchor"].clone();
            num(ui, &mut anchor, "x", "锚点 X", 0.5, 0., 1., 0.01);
            num(ui, &mut anchor, "y", "Y", 0.5, 0., 1., 0.01);
            if anchor != v["anchor"] {
                v["anchor"] = anchor;
            }
            num(ui, v, "defaultScale", "默认缩放", 1., 0.1, 5., 0.01);
            check(ui, v, "flipHorizontal", "镜像", false);
        });
        choice(
            ui,
            v,
            "blendMode",
            "混合",
            &[("normal", "正常"), ("multiply", "正片叠底")],
        );
    }
    if ui
        .button(if expression {
            "＋ 导入说话帧"
        } else {
            "＋ 导入序列帧"
        })
        .clicked()
    {
        for f in images(project)? {
            push(v, key, f);
        }
        if !expression && !arr(v, key).is_empty() {
            v["type"] = json!("animation");
        }
    }
    if arr(v, key).is_empty() {
        return Ok(());
    }
    num(
        ui,
        v,
        if expression { "speakingFps" } else { "fps" },
        "帧率",
        25.,
        1.,
        120.,
        1.,
    );
    check(
        ui,
        v,
        if expression { "speakingLoop" } else { "loop" },
        "循环",
        true,
    );
    let mut cut = None;
    let mut still = None;
    let mut swap = None;
    let base = n(v, "aaBaseFps", 0.);
    if base > 0. {
        ui.weak("每帧可编辑原始时长。调整帧率会按比例改变播放速度。");
    }
    let list = v[key].as_array_mut().unwrap();
    for (i, f) in list.iter_mut().enumerate() {
        ui.push_id(i, |ui| {
            ui.horizontal(|ui| {
                ui.label(format!("帧 {}", i + 1))
                    .on_hover_text(st(f, "url"));
                if ui.small_button("静止帧").clicked() {
                    still = Some(f.clone());
                }
                if ui.small_button("上移").clicked() && i > 0 {
                    swap = Some(i);
                }
                if ui.small_button("删除").clicked() {
                    cut = Some(i);
                }
            });
            if base > 0. {
                num(
                    ui,
                    f,
                    "aaDurationMs",
                    "毫秒",
                    1000. / base,
                    0.01,
                    3600000.,
                    1.,
                );
            }
        });
    }
    if let Some(i) = swap {
        list.swap(i, i - 1)
    }
    if let Some(i) = cut {
        list.remove(i);
    }
    if let Some(f) = still {
        let index = list
            .iter()
            .position(|other| other["url"] == f["url"])
            .unwrap_or_default();
        if expression {
            v["defaultFrame"] = f;
        } else {
            v["url"] = f["url"].clone();
        }
        v["stillFrameSource"] = json!("frame");
        v["stillFrameIndex"] = json!(index);
    }
    if (swap.is_some() || cut.is_some()) && v["stillFrameSource"] == "frame" {
        let url = if expression {
            &v["defaultFrame"]["url"]
        } else {
            &v["url"]
        };
        if let Some(i) = arr(v, key).iter().position(|f| &f["url"] == url) {
            v["stillFrameIndex"] = json!(i);
        } else {
            v["stillFrameSource"] = json!("custom");
        }
    }
    if !expression && arr(v, key).is_empty() {
        v["type"] = json!("static");
    }
    Ok(())
}
pub fn selected_media(ui: &mut Ui, d: &mut Document, i: usize) -> Result<()> {
    let path = d.asset_path();
    let o = &d.objs()[i];
    let k = st(o, "type").to_string();
    let key = st(o, "refId").to_string();
    if k == "symbol" {
        let sym = &mut d.scene_mut()["setup"]["objects"][i];
        if ui.button("＋ 添加元件图片").clicked() {
            for image in images(&path)? {
                let id = uid();
                let count = arr(sym, "materials").len() + 1;
                push(
                    sym,
                    "materials",
                    json!({"name":format!("素材 {count}"),"type":"static","id":id,"url":image["url"]}),
                );
                sym["currentMaterialId"] = json!(id);
            }
        }
        let id = sym["currentMaterialId"].clone();
        if let Some(mat) = sym
            .get_mut("materials")
            .and_then(V::as_array_mut)
            .and_then(|a| a.iter_mut().find(|m| m["id"] == id))
        {
            text(ui, mat, "name", "元件素材名称", false);
            frames(ui, &path, mat, false)?;
        }
    } else if !key.is_empty() && matches!(k.as_str(), "prop" | "background" | "expression") {
        let field = if k == "prop" { "props" } else { "backgrounds" };
        let a = if k == "expression" {
            d.p.get_mut("expressions").and_then(|e| e.get_mut(&key))
        } else {
            d.p["assets"][field]
                .as_array_mut()
                .and_then(|a| a.iter_mut().find(|e| e["id"] == key))
        };
        if let Some(a) = a {
            ui.collapsing("共享素材与帧序列", |ui| -> Result<()> {
                ui.weak("本工程内引用该素材的图层同步更新");
                text(ui, a, "name", "素材名称", false);
                frames(ui, &path, a, k == "expression")
            })
            .body_returned
            .transpose()?;
        }
    }
    Ok(())
}

fn referenced(v: &V, key: &str) -> bool {
    match v {
        V::Object(m) => m.iter().any(|(k, c)| {
            matches!(
                k.as_str(),
                "refId"
                    | "assetId"
                    | "defaultRefId"
                    | "characterId"
                    | "templateId"
                    | "expression"
                    | "actorId"
            ) && c == key
                || referenced(c, key)
        }),
        V::Array(a) => a.iter().any(|c| referenced(c, key)),
        _ => false,
    }
}
pub fn remove(p: &mut V, field: &str, key: &str) -> Result<()> {
    ensure!(
        !referenced(p, key),
        "素材仍被引用，请先解除图层、配乐或模板引用"
    );
    if field == "expressions" {
        p[field].as_object_mut().context("无表情")?.remove(key);
    } else {
        let root = if matches!(field, "compositeCharacters" | "sceneTemplates" | "actors") {
            p
        } else {
            &mut p["assets"]
        };
        root[field]
            .as_array_mut()
            .context("无素材")?
            .retain(|v| v["id"] != key);
    }
    Ok(())
}

fn voice(ui: &mut Ui, v: &mut V, center: &mut super::models::Center) {
    if center.voice_binding(ui, v) {
        text(ui, v, "voiceId", "音色 ID", false);
    }
    num(ui, v, "speed", "默认语速", 1., 0.5, 2., 0.05);
    num(ui, v, "volume", "音量", 0., -10., 10., 1.);
}
pub fn actors(ui: &mut Ui, d: &mut Document, center: &mut super::models::Center) -> Result<bool> {
    use crate::project::cast::{models, on_stage, speaker_actor};

    if ui.button("＋ 新建人物").clicked() {
        let count = arr(&d.p, "actors").len() + 1;
        push(
            &mut d.p,
            "actors",
            json!({"id":uid(),"name":format!("人物 {count}"),"models":[],"voice":{}}),
        );
    }
    let templates = arr(&d.p, "compositeCharacters").to_vec();
    let actors = arr(&d.p, "actors").to_vec();
    if actors.is_empty() {
        ui.weak("创建人物后，可在剧本里选作说话人。");
    }
    let mut placement = None;
    let mut visibility = None;
    for (i, person) in actors.iter().enumerate() {
        let actor_id = st(person, "id");
        let stage = on_stage(d.scene(), actor_id);
        let stage_id = stage.map(|o| st(o, "id").to_owned());
        let active = stage.map(|o| st(&o["extraInfo"], "modelId").to_owned());
        let visible = stage.is_some_and(|o| o["visible"] != false);
        let lines = arr(d.scene(), "script")
            .iter()
            .filter(|b| b["type"] == "dialogue" && speaker_actor(d.scene(), b) == actor_id)
            .count();
        let variants = models(person);
        let state = if visible { "已上场" } else { "未上场" };
        egui::CollapsingHeader::new(format!("{} · {state}", st(person, "name")))
            .id_salt(actor_id)
            .default_open(actors.len() == 1)
            .show(ui, |ui| {
                let mut updated = variants.clone();
                let actor = &mut d.p["actors"][i];
                text(ui, actor, "name", "人物名称", false);
                if lines > 0 {
                    ui.weak(format!("本场 {lines} 段对白"));
                }
                if visible
                    && let Some(id) = &stage_id
                    && ui.small_button("从本场隐藏").clicked()
                {
                    visibility = Some(id.clone());
                }
                if variants.is_empty() {
                    ui.weak("暂无模型。可在素材页把选中的图层存为模型。");
                }
                for model in &mut updated {
                    let id = st(model, "id").to_owned();
                    ui.push_id(&id, |ui| {
                        text(ui, model, "name", "模型名称", false);
                        ui.horizontal_wrapped(|ui| {
                            let current = active.as_deref() == Some(&id) && visible;
                            let label = if current {
                                "本场使用中"
                            } else if visible {
                                "切换到此模型"
                            } else {
                                "放入本场"
                            };
                            let source = templates.iter().find(|t| t["id"] == model["characterId"]);
                            if ui
                                .add_enabled(!current && source.is_some(), egui::Button::new(label))
                                .clicked()
                            {
                                placement = Some((actor_id.to_owned(), id.clone()));
                            }
                            ui.weak(source.map_or("模型模板缺失", |t| st(t, "name")));
                        });
                        if let Some(template) =
                            templates.iter().find(|t| t["id"] == model["characterId"])
                        {
                            lip_ui::model_mouth(ui, model, template, &d.p, d.root());
                        }
                    });
                }
                let actor = &mut d.p["actors"][i];
                ui.add_enabled_ui(!templates.is_empty(), |ui| {
                    ui.menu_button("＋ 绑定模型", |ui| {
                        for template in &templates {
                            if ui.button(st(template, "name")).clicked() {
                                let name = format!("阶段 {}", updated.len() + 1);
                                updated.push(
                                    json!({"id":uid(),"name":name,"characterId":template["id"]}),
                                );
                                ui.close();
                            }
                        }
                    });
                });
                if updated != variants {
                    actor["models"] = json!(updated);
                    actor.as_object_mut().unwrap().remove("characterId");
                }
                ui.collapsing("人物配音", |ui| {
                    text(ui, actor, "alias", "别名", false);
                    voice(ui, &mut actor["voice"], center);
                });
            });
    }
    ui.separator();
    ui.collapsing("旁白配音", |ui| {
        voice(ui, &mut d.p["narrator"]["voice"], center)
    });
    if let Some(id) = visibility
        && let Some(layer) = d.scene_mut()["setup"]["objects"]
            .as_array_mut()
            .and_then(|objects| objects.iter_mut().find(|o| o["id"] == id))
    {
        layer["visible"] = json!(false);
    }
    if let Some((actor, model)) = placement {
        d.cast_model(&actor, &model)?;
        return Ok(true);
    }
    Ok(false)
}

pub fn add_actor(p: &mut V, template: &V) {
    push(
        p,
        "actors",
        json!({"id":uid(),"name":template["name"],"models":[{"id":uid(),"name":"默认模型","characterId":template["id"]}],"voice":{}}),
    );
}

pub fn character_template(scene: &V, selected: &str) -> Result<V> {
    let objs = arr(&scene["setup"], "objects");
    let selected = objs
        .iter()
        .find(|v| v["id"] == selected)
        .context("请先选中要保存的模型图层")?;
    let key = st(selected, "id");
    ensure!(
        !matches!(
            st(selected, "type"),
            "audio" | "background" | "mask" | "light" | "screen_effect"
        ) && selected["extraInfo"]["kind"] != "actor_cast",
        "请选择人物模型的组合或可见图层"
    );
    let mut layers = objs
        .iter()
        .filter(|o| within(objs, o, key))
        .cloned()
        .collect::<Vec<_>>();
    let root = layers
        .iter_mut()
        .find(|o| o["id"] == key)
        .context("找不到模型根图层")?;
    root.as_object_mut().unwrap().remove("parentId");
    if root["extraInfo"]["kind"] == "cast_model" {
        root.as_object_mut().unwrap().remove("extraInfo");
    }
    root["visible"] = json!(true);
    root["spawned"] = json!(true);
    Ok(
        json!({"name":selected["name"],"id":uid(),"objects":layers,"tags":[],"gender":"other","createdAt":now(),"rootCompositeId":key,"renderChain":[key]}),
    )
}
