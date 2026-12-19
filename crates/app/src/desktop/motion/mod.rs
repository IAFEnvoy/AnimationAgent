//! Animation definitions and reusable, name-addressed character motions.
mod tracks;
use crate::{
    document::{Document, push},
    editor::{now, uid},
    inspector::{check, choice, geometry, num, text},
    timeline::*,
};
use anyhow::{Context, Result, ensure};
use egui::Ui;
use serde_json::{Value as V, json};
use std::collections::HashMap;
use tracks::{edit_track, key_strip};

fn definition(name: &str, tracks: Vec<V>) -> V {
    json!({"type":"track","origin":"user","id":uid(),"name":name,"createdAt":now(),"updatedAt":now(),"loop":true,"fillMode":"forwards","tracks":tracks})
}

pub fn bind(objects: &[V], root: &str, preset: &V) -> Result<V> {
    let local = objects
        .iter()
        .filter(|o| within(objects, o, root))
        .collect::<Vec<_>>();
    ensure!(!local.is_empty(), "先选择角色或组合");
    let mut targets = HashMap::new();
    for expected in arr(preset, "expectedTargets") {
        let key = st(expected, "key");
        let label = st(expected, "recommendedName");
        let mut found = None;
        'names: for candidate in std::iter::once(label)
            .chain(arr(expected, "fallbackNames").iter().filter_map(V::as_str))
        {
            if candidate == "_self" {
                found = Some(root);
                break;
            }
            if candidate.is_empty() {
                continue;
            }
            for field in ["alias", "name"] {
                let mut matched = local.iter().filter(|o| o[field] == candidate);
                if let Some(o) = matched.next() {
                    ensure!(
                        matched.next().is_none(),
                        "部件「{candidate}」重名，请设置唯一别名"
                    );
                    found = Some(st(o, "id"));
                    break 'names;
                }
            }
        }
        ensure!(
            found.is_some() || expected["optional"] == true,
            "缺少角色部件「{label}」"
        );
        targets.insert(key, found);
    }
    let mut tracks = vec![];
    for group in arr(preset, "targetTracks") {
        let Some(id) = targets
            .get(st(group, "targetKey"))
            .context("模板轨道没有对应的目标定义")?
        else {
            continue;
        };
        for mut t in arr(group, "tracks").iter().cloned() {
            ensure!(t.is_object(), "无效轨道");
            t["targetObjectId"] = json!(if *id == root { "_self" } else { id });
            tracks.push(t);
        }
    }
    ensure!(!tracks.is_empty(), "没有可用轨道");
    let mut anim = definition(st(preset, "name"), tracks);
    for field in ["duration", "loop", "fillMode"] {
        if let Some(v) = preset.get(field) {
            anim[field] = v.clone()
        }
    }
    Ok(anim)
}
pub fn preset(objects: &[V], root: &str, anim: &V) -> Result<V> {
    let mut result = json!({"id":uid(),"origin":"user","category":"custom","name":anim["name"],"loop":anim["loop"],"fillMode":anim["fillMode"],"expectedTargets":[],"targetTracks":[]});
    if let Some(d) = anim.get("duration") {
        result["duration"] = d.clone()
    }
    let mut groups = std::collections::BTreeMap::new();
    for mut t in arr(anim, "tracks").iter().cloned() {
        let target = st(&t, "targetObjectId");
        let name = if target == "_self" || target == root || target.is_empty() {
            "_self"
        } else {
            let o = objects
                .iter()
                .find(|v| v["id"] == target && within(objects, v, root))
                .context("轨道指向角色外部")?;
            if st(o, "alias").is_empty() {
                st(o, "name")
            } else {
                st(o, "alias")
            }
        };
        t.as_object_mut()
            .context("轨道无效")?
            .remove("targetObjectId");
        groups.entry(name).or_insert_with(Vec::new).push(t);
    }
    for (i, (name, tracks)) in groups.into_iter().enumerate() {
        let key = format!("part{i}");
        push(
            &mut result,
            "expectedTargets",
            json!({"key":key,"recommendedName":name}),
        );
        push(
            &mut result,
            "targetTracks",
            json!({"targetKey":key,"tracks":tracks}),
        );
    }
    bind(objects, root, &result)?;
    Ok(result)
}
pub fn system_presets() -> &'static [V] {
    static PRESETS: std::sync::OnceLock<Vec<V>> = std::sync::OnceLock::new();
    PRESETS.get_or_init(|| {
        serde_json::from_str(include_str!("../../../data/locomotion.json"))
            .expect("built-in motions")
    })
}
fn attach(o: &mut V, mut anim: V) {
    let mut name = st(&anim, "name").to_string();
    let key = st(&anim, "id").to_string();
    if o["animations"]
        .as_object()
        .is_some_and(|a| a.values().any(|v| v["name"] == name))
    {
        name = format!("{} {}", name, arr(o, "initialAnimations").len() + 1);
        anim["name"] = json!(name);
    }
    let repeat = anim["loop"] == true;
    o["animations"][key] = anim;
    push(o, "initialAnimations", json!({"name":name,"loop":repeat}));
}
pub(crate) fn move_track_pivot(t: &mut V, base: &V, x: f32, y: f32) {
    let dx = x - n(&t["pivot"], "x", n(base, "transformOriginX", 0.));
    let dy = y - n(&t["pivot"], "y", n(base, "transformOriginY", 0.));
    let sign = if base["flipX"] == true { -1. } else { 1. };
    if let Some(keys) = t.get_mut("keyframes").and_then(V::as_array_mut) {
        for k in keys {
            let src = k.clone();
            let adjust = |value: &mut V| {
                let field = |f: &str, d| n(value, f, n(&src, f, d));
                let flip = value["flipX"].as_bool().unwrap_or(src["flipX"] == true);
                let sx = sign
                    * n(base, "scaleX", 1.)
                    * field("scaleX", 1.)
                    * if flip { -1. } else { 1. };
                let sy = n(base, "scaleY", 1.) * field("scaleY", 1.);
                let (si, co) = (n(base, "rotation", 0.) + field("rotation", 0.)).sin_cos();
                let shear = n(base, "aaShearX", 0.) + field("aaShearX", 0.);
                let a = field("x", 0.) + dx * (sx * co - sign) + dy * (shear * co - sy * si);
                let b = field("y", 0.) + dx * sx * si + dy * (shear * si + sy * co - 1.);
                value["x"] = json!(a);
                value["y"] = json!(b);
            };
            if k["out"].is_object() {
                adjust(&mut k["out"]);
            }
            adjust(k);
        }
    }
    t["pivot"] = json!({"x":x,"y":y});
}
pub(crate) fn insert_pose(track: &mut V, time: f32, copy: Option<V>) -> Option<usize> {
    let pos = time.clamp(0., 1.);
    if arr(track, "keyframes")
        .iter()
        .any(|k| (n(k, "time", 0.) - pos).abs() < 0.0001)
    {
        return None;
    }
    let mut key = copy.unwrap_or_else(|| {
        let mut pose = json!({});
        sample_track(&mut pose, track, pos);
        pose.as_object_mut()
            .unwrap()
            .retain(|field, _| !field.starts_with('_'));
        pose
    });
    key["time"] = json!(pos);
    push(track, "keyframes", key);
    let keys = track["keyframes"].as_array_mut()?;
    keys.sort_by(|a, b| n(a, "time", 0.).total_cmp(&n(b, "time", 0.)));
    keys.iter().position(|k| n(k, "time", 0.) == pos)
}

pub fn panel(
    ui: &mut Ui,
    d: &mut Document,
    path: &mut Option<crate::workbench::PathEditor>,
) -> Result<()> {
    let Some(i) = d.selected() else {
        ui.label("先在画布或图层列表选择一个对象。");
        return Ok(());
    };
    let root = d.object.clone();
    let objects = d.objs().to_vec();
    let list = std::iter::once(("_self", "自身"))
        .chain(
            objects
                .iter()
                .filter(|v| v["id"] != root && within(&objects, v, &root))
                .map(|v| (st(v, "id"), st(v, "name"))),
        )
        .collect::<Vec<_>>();
    let user = arr(&d.p, "customPresetAnimations").to_vec();
    let o = &mut d.scene_mut()["setup"]["objects"][i];
    ui.heading(st(o, "name"));
    text(ui, o, "alias", "动作寻址别名", false);
    let mut save = None;
    ui.collapsing("套用预制动作", |ui| -> Result<()> {
        for p in system_presets().iter().chain(&user) {
            if ui.button(st(p, "name")).clicked() {
                attach(o, bind(&objects, &root, p)?);
            }
        }
        Ok(())
    })
    .body_returned
    .transpose()?;
    if ui.button("＋ 新建动画").clicked() {
        let anim = definition(
            &format!(
                "动画 {}",
                o["animations"].as_object().map_or(1, |m| m.len() + 1)
            ),
            vec![
                json!({"trackType":"transform","targetObjectId":"_self","duration":1000,"keyframes":[{"time":0,"x":0},{"time":1,"x":100}]}),
            ],
        );
        attach(o, anim);
    }
    ui.weak("位置范围 0–1。位移使用相对值，缩放与透明度使用乘数。切到演出模式预览。");
    let mut remove = None;
    let mut starts = arr(o, "initialAnimations").to_vec();
    if let Some(map) = o.get_mut("animations").and_then(V::as_object_mut) {
        for (key, a) in map.iter_mut() {
            let name = st(a, "name").to_string();
            ui.push_id(key,|ui|{
                ui.collapsing(&name,|ui|{
                    let mut active=starts.iter().any(|x|x["name"]==name);
                    if ui.checkbox(&mut active,"进入场景时播放").changed(){
                        starts.retain(|v|v["name"]!=name);
                        if active{starts.push(json!({"name":name,"loop":a["loop"]==true}));}
                    }
                    if let Some(levels)=a.get_mut("aaClock").and_then(V::as_array_mut)&& !levels.is_empty(){
 ui.collapsing("嵌套元件时间",|ui|{
 for (i,level) in levels.iter_mut().enumerate(){ui.push_id(i,|ui|{
 ui.label(format!("第 {} 层 · {} 帧",i+1,level["count"]));
 let last=(n(level,"count",1.)-1.).max(0.);
 num(ui,level,"start","起点 ms",0.,0.,3600000.,1.);
 num(ui,level,"first","起始帧",0.,0.,last,1.);
 choice(ui,level,"mode","播放方式",&[("loop","循环"),("play once","一次"),("single frame","单帧")]);
 });}
 });
 }
                    let old=a["loop"].clone();check(ui,a,"loop","循环播放",false);
                    for v in starts.iter_mut().filter(|v|v["name"]==name){if old!=a["loop"]&&a["loop"].is_boolean(){v["loop"]=a["loop"].clone()}}
                    choice(ui,a,"timingMode","播放时机",&[("continuous","连续"),("tts_speech","仅语音段")]);
                    choice(ui,a,"fillMode","结束",&[("none","恢复"),("forwards","保持")]);
                    ui.horizontal_wrapped(|ui|{
                        for(kind,label)in[("transform","变换"),("visibility","透明度"),("frame_sequence","序列帧"),("effect","特效")]{
                            if ui.button(format!("＋ {label}")).clicked(){let track=match kind{
                            "effect"=>json!({"trackType":kind,"targetObjectId":"_self","effectParams":{"type":"wave"}}),
                            "frame_sequence"=>json!({"trackType":kind,"targetObjectId":"_self"}),
                            _=>json!({"trackType":kind,"targetObjectId":"_self","duration":1000,"keyframes":[{"time":0},{"time":1}]})};
                            push(a,"tracks",track);}
                        }
                    });
                    let mut cut=None;let mut reorder=None;let mut duplicate=None;
                    if let Some(tracks)=a["tracks"].as_array_mut(){
                        let count=tracks.len(); for(j,t)in tracks.iter_mut().enumerate(){
                            ui.push_id(j,|ui|{ui.collapsing(format!("轨道 {} · {}",j+1,st(t,"trackType")),|ui|{
                                ui.horizontal_wrapped(|ui|{
                                    check(ui,t,"aaMuted","静音 / 禁用",false);
                                    if j>0&&ui.small_button("上移").clicked(){reorder=Some((j,j-1));}
                                    if j+1<count&&ui.small_button("下移").clicked(){reorder=Some((j,j+1));}
                                    if ui.small_button("复制轨道").clicked(){duplicate=Some(j);}
                                });
                                if t["trackType"]=="transform" &&ui.button("编辑运动路径与洋葱皮").clicked(){
                                    *path=Some(crate::workbench::PathEditor::new(&root,key,j));
                                }
                                if matches!(st(t,"trackType"),"transform"|"visibility"){
                                    let selected=path.as_mut().filter(|p|p.owner==root&&p.animation==*key&&p.track==j).map(|p|&mut p.selected);
                                    key_strip(ui,t,selected);
                                }
                                edit_track(ui,t,&list,&objects,(&root,key,j));if ui.button("移除轨道").clicked(){cut=Some(j)}
                            });});
                        }
                        if reorder.is_some()||duplicate.is_some()||cut.is_some(){*path=None;}
                        if let Some((i,j))=reorder{tracks.swap(i,j);}
                        if let Some(j)=duplicate{tracks.insert(j+1,tracks[j].clone());}
                        if let Some(j)=cut{tracks.remove(j);}
                    }
                    if ui.button("保存到工程预制动作").clicked(){save=Some(a.clone());}
                    if ui.button("移除动画").clicked(){remove=Some((key.clone(),name.clone()));}
                });
            });
        }
    }
    if let Some((key, name)) = remove {
        o["animations"].as_object_mut().unwrap().remove(&key);
        starts.retain(|v| v["name"] != name);
    }
    if starts != arr(o, "initialAnimations") {
        o["initialAnimations"] = json!(starts);
    }
    if let Some(anim) = save {
        let v = preset(&objects, &root, &anim)?;
        push(&mut d.p, "customPresetAnimations", v);
    }
    Ok(())
}
