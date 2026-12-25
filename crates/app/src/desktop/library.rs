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
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
};

#[path = "cast.rs"]
mod cast_ui;
mod character;
mod config;
mod expression;
mod job;
mod sync;
pub(super) mod voice;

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
        if ui.button("更换默认静止帧").clicked()
            && let Some(file) = rfd::FileDialog::new()
                .add_filter("图片", &["png", "jpg", "jpeg", "gif", "webp"])
                .pick_file()
        {
            v["defaultFrame"] = json!({"id":uid(),"url": character::copy_image(project,&file)?});
            v["stillFrameSource"] = json!("custom");
            v["stillFrameCustomUrl"] = v["defaultFrame"]["url"].clone();
            v.as_object_mut().unwrap().remove("stillFrameIndex");
        }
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
        if expression {
            expression::editor(ui, project.parent().unwrap_or(project), v);
        }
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
        if expression {
            v.as_object_mut().unwrap().remove("stillFrameCustomUrl");
        }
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
    if expression {
        expression::editor(ui, project.parent().unwrap_or(project), v);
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
    if field == "actors" {
        return crate::project::cast::remove_actor(p, key);
    }
    if field == "expressions" {
        p[field].as_object_mut().context("无表情")?.remove(key);
    } else {
        let root = if matches!(field, "compositeCharacters" | "sceneTemplates") {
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
    voice::controls(ui, v, center);
}
pub fn model_panel(ui: &mut Ui, d: &mut Document) {
    character::panel(ui, d);
}
pub fn actors(ui: &mut Ui, d: &mut Document, center: &mut super::models::Center) -> Result<bool> {
    use crate::project::cast::{actor_use, models, on_stage, speaker_actor};

    expression::project_panel(ui, d);
    ui.separator();

    if ui.button("＋ 新建人物").clicked() {
        let count = arr(&d.p, "actors").len() + 1;
        push(
            &mut d.p,
            "actors",
            json!({"id":uid(),"name":format!("人物 {count}"),"models":[],"voice":{}}),
        );
    }
    let mut preview_switch = None;
    let actors = arr(&d.p, "actors").to_vec();
    if actors.is_empty() {
        ui.weak("创建人物后，可在剧本里选作说话人。");
    }
    let mut placement = None;
    let mut visibility = None;
    let mut deletion = None;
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
        let uses = actor_use(&d.p, actor_id);
        let state = if visible { "已上场" } else { "未上场" };
        egui::CollapsingHeader::new(format!("{} · {state}", st(person, "name")))
            .id_salt(actor_id)
            .default_open(actors.len() == 1)
            .show(ui, |ui| {
                ui.collapsing("人物字幕样式", |ui| {
                    crate::inspector::captions::actor(ui, d, i)
                });
                let mut updated = variants.clone();
                let actor = &mut d.p["actors"][i];
                text(ui, actor, "name", "人物名称", false);
                if lines > 0 {
                    ui.weak(format!("本场 {lines} 段对白"));
                }
                ui.weak(format!(
                    "全工程：{} 段对白、{} 个上场图层",
                    uses.lines, uses.stages
                ));
                if uses.lines != 0 || uses.stages != 0 {
                    ui.collapsing("删除前先解除引用", |ui| {
                        for (scene, n) in &uses.scenes {
                            ui.label(format!("{scene}：{n} 段对白"));
                        }
                        if uses.stages != 0 {
                            ui.weak("隐藏不等于解除引用，请移除相应场景中的演员图层。");
                        }
                    });
                } else {
                    ui.menu_button("删除演员…", |ui| {
                        if ui.button("确认删除（模型模板保留）").clicked() {
                            deletion = Some(actor_id.to_owned());
                            ui.close();
                        }
                    });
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
                let templates = arr(&d.p, "compositeCharacters");
                for model in &mut updated {
                    let id = st(model, "id").to_owned();
                    ui.push_id(&id, |ui| {
                        text(ui, model, "name", "模型名称", false);
                        ui.horizontal_wrapped(|ui| {
                            let current = active.as_deref() == Some(&id) && visible;
                            let label = if current {
                                "本场使用中"
                            } else if visible {
                                "直接切换（自动映射）"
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
                            if let Some(current) = active.as_deref()
                                && current != id
                                && let Some(next) =
                                    cast_ui::panel(ui, d, person, &id, template, current)
                            {
                                preview_switch = Some(next);
                            }
                            let cover = st(template, "thumbnailPath");
                            if !cover.is_empty() {
                                expression::thumb(ui, d.root(), cover, 60.);
                            }
                            lip_ui::model_mouth(ui, model, template, &d.p, d.root());
                        }
                    });
                }
                ui.add_enabled_ui(!templates.is_empty(), |ui| {
                    ui.menu_button("＋ 绑定模型", |ui| {
                        for template in templates {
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
                let actor = &mut d.p["actors"][i];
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
    if let Some(id) = deletion {
        remove(&mut d.p, "actors", &id)?;
    }
    if let Some(id) = visibility
        && let Some(layer) = d.scene_mut()["setup"]["objects"]
            .as_array_mut()
            .and_then(|objects| objects.iter_mut().find(|o| o["id"] == id))
    {
        layer["visible"] = json!(false);
    }
    if let Some((scene, object)) = preview_switch {
        *d.scene_mut() = scene;
        d.object = object;
        return Ok(true);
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

fn character_layers<'a>(objects: &'a [V], root: &'a str) -> Vec<&'a V> {
    if root.is_empty() {
        return Vec::new();
    }
    let mut children = HashMap::<_, Vec<_>>::new();
    let mut ids = HashSet::with_capacity(objects.len());
    for object in objects {
        let id = st(object, "id");
        // Legacy projects with duplicate IDs resolve a parent to the first match.
        if !id.is_empty() && !ids.insert(id) {
            return objects
                .iter()
                .filter(|o| within(objects, o, root))
                .collect();
        }
        let parent = st(object, "parentId");
        if !parent.is_empty() {
            children.entry(parent).or_default().push(object);
        }
    }

    let mut reachable = HashSet::from([root]);
    let mut pending = vec![root];
    while let Some(parent) = pending.pop() {
        for child in children.get(parent).into_iter().flatten() {
            let id = st(child, "id");
            if !id.is_empty() && reachable.insert(id) {
                pending.push(id);
            }
        }
    }
    objects
        .iter()
        .filter(|o| reachable.contains(st(o, "id")) || reachable.contains(st(o, "parentId")))
        .collect()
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
    let mut layers = character_layers(objs, key)
        .into_iter()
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

#[test]
fn character_layers_keep_source_order_in_deep_graph_with_detached_cycle() {
    let mut objects = vec![
        json!({"id":"outside-a","parentId":"outside-b"}),
        json!({"id":"outside-b","parentId":"outside-a"}),
        json!({"id":"orphan","parentId":"missing"}),
    ];
    objects.extend(
        (1..=4096)
            .rev()
            .map(|i| json!({"id":format!("layer-{i}"),"parentId":format!("layer-{}", i - 1)})),
    );
    objects.push(json!({"id":"layer-0","parentId":"layer-4096"}));
    objects.push(json!({"parentId":"layer-4096"}));
    assert_eq!(
        character_layers(&objects, "layer-0"),
        objects[3..].iter().collect::<Vec<_>>()
    );
}

#[test]
fn character_layers_resolve_duplicate_parent_ids_like_the_stage() {
    let objects = [
        json!({"id":"root"}),
        json!({"id":"parent"}),
        json!({"id":"parent","parentId":"root"}),
        json!({"id":"child","parentId":"parent"}),
    ];
    assert_eq!(
        character_layers(&objects, "root"),
        vec![&objects[0], &objects[2]]
    );
}

#[test]
fn character_selection_roundtrip_remaps_child_order_and_animation_targets() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("character.aaproj");
    crate::editor::create(&path)?;
    let mut d = Document::open(&path)?;
    let mut root = crate::document::object("composite", "人物", 0., 0.);
    let mut child = crate::document::object("symbol", "手", 12., 8.);
    let root_id = st(&root, "id").to_owned();
    let child_id = st(&child, "id").to_owned();
    child["parentId"] = json!(root_id);
    root["childIds"] = json!([child_id]);
    root["renderChain"] = json!([child_id]);
    root["animations"] = json!({"wave":{"name":"挥手","tracks":[{"trackType":"transform","targetObjectId":child_id}]}});
    push(&mut d.scene_mut()["setup"], "objects", root);
    push(&mut d.scene_mut()["setup"], "objects", child);
    let t = character_template(d.scene(), &root_id)?;
    d.instantiate(&t);
    let new = d
        .objs()
        .iter()
        .find(|o| o["id"] == d.object)
        .context("未找到新人物")?;
    let child = new["childIds"][0].as_str().context("新人物缺少子图层")?;
    assert_ne!(d.object, root_id);
    assert_ne!(child, child_id);
    assert_eq!(new["renderChain"], json!([child]));
    assert_eq!(
        new["animations"]["wave"]["tracks"][0]["targetObjectId"],
        child
    );
    assert!(
        d.objs()
            .iter()
            .any(|o| o["id"] == child && o["parentId"] == d.object)
    );
    Ok(())
}
