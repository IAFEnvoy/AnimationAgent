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

pub fn voice(ui: &mut Ui, v: &mut V) {
    text(ui, v, "voiceId", "音色 ID", false);
    num(ui, v, "speed", "默认语速", 1., 0.5, 2., 0.05);
    num(ui, v, "volume", "音量", 0., -10., 10., 1.);
}
pub fn actors(ui: &mut Ui, d: &mut Document) {
    ui.collapsing("旁白配音", |ui| {
        let mut v = d.p["narrator"]["voice"].clone();
        let before = v.clone();
        voice(ui, &mut v);
        if v != before {
            d.p["narrator"]["voice"] = v;
        }
    });
    let actors = arr(&d.p, "actors").to_vec();
    for (i, a) in actors.iter().enumerate() {
        ui.push_id(st(a, "id"), |ui| {
            ui.collapsing(format!("演员 · {}", st(a, "name")), |ui| {
                let actor = &mut d.p["actors"][i];
                text(ui, actor, "name", "演员名称", false);
                text(ui, actor, "alias", "别名", false);
                let mut v = actor["voice"].clone();
                let before = v.clone();
                voice(ui, &mut v);
                if v != before {
                    actor["voice"] = v;
                }
                if ui.button("放入本场景").clicked()
                    && let Some(ch) = arr(&d.p, "compositeCharacters")
                        .iter()
                        .find(|ch| ch["id"] == a["characterId"])
                        .cloned()
                {
                    d.instantiate(&ch);
                    if let Some(index) = d.selected() {
                        let o = &mut d.scene_mut()["setup"]["objects"][index];
                        o["extraInfo"] = json!({"kind":"actor","actorId":a["id"]});
                        o["name"] = a["name"].clone();
                    }
                }
            });
        });
    }
}
pub fn add_actor(p: &mut V, a: &V) {
    push(
        p,
        "actors",
        json!({"id":uid(),"name":a["name"],"characterId":a["id"],"voice":{}}),
    );
}
pub fn character_template(scene: &V, selected: &str) -> Result<V> {
    let objs = arr(&scene["setup"], "objects");
    let key = objs
        .iter()
        .find(|v| v["id"] == selected && v["type"] == "composite" && st(v, "parentId").is_empty())
        .context("请先选中人物的根组合")?;
    let children = objs
        .iter()
        .filter(|o| within(objs, o, st(key, "id")))
        .collect::<Vec<_>>();
    ensure!(
        children.iter().any(|o| o["type"] == "expression"),
        "人物需要一个表情图层"
    );
    Ok(
        json!({"name":key["name"],"id":uid(),"objects":children,"tags":[],"gender":"other","createdAt":now(),"rootCompositeId":key["id"],"renderChain":[key["id"]]}),
    )
}
