use super::*;
use crate::inspector::{check, choice, geometry, num};
use egui::Ui;
pub(super) fn edit_track(
    ui: &mut Ui,
    t: &mut V,
    options: &[(&str, &str)],
    objects: &[V],
    address: (&str, &str, usize),
) {
    let root = address.0;
    choice(ui, t, "targetObjectId", "部件", options);
    if matches!(st(t, "trackType"), "transform" | "visibility") {
        num(ui, t, "duration", "时长 ms", 1000., 1., 600000., 10.);
    }
    match st(t, "trackType") {
        "frame_sequence" => {
            num(ui, t, "fps", "帧率", 25., 1., 120., 1.);
            check(ui, t, "loop", "循环", true);
        }
        "effect" => {
            let previous = t["effectParams"]["type"].clone();
            if ui
                .push_id(root, |ui| {
                    crate::desktop::plugins::choose_effect(ui, t, objects, address)
                })
                .inner
            {
                return;
            }
            let duration = n(
                t,
                "duration",
                if t["effectParams"]["type"] == "shatter" {
                    1500.
                } else {
                    1000.
                },
            );
            let q = &mut t["effectParams"];
            // Seed new effects only. Imported tracks use the player's fallback values.
            if previous != q["type"] {
                let defaults = match st(q, "type") {
                    "glow" => json!({"size":15,"intensity":2,"color":"#ffff00"}),
                    "motion_blur" => json!({"velocity":20,"angle":0,"kernelSize":5}),
                    _ => V::Null,
                };
                if let Some(fields) = defaults.as_object() {
                    for (key, value) in fields {
                        if q[key].is_null() {
                            q[key] = value.clone();
                        }
                    }
                }
            }
            if matches!(st(q, "type"), "petrify" | "shatter" | "jelly" | "squash") {
                num(ui, q, "duration", "时长 ms", duration, 1., 600000., 10.);
            }
            match st(q, "type") {
                "shake" => {
                    choice(
                        ui,
                        q,
                        "axis",
                        "轴向",
                        &[("x", "水平"), ("y", "垂直"), ("rotation", "旋转")],
                    );
                    num(ui, q, "range", "范围", 10., 0., 500., 0.5);
                }
                "wave" | "ribbon" => {
                    let ribbon = q["type"] == "ribbon";
                    choice(
                        ui,
                        q,
                        "direction",
                        "方向",
                        &[
                            ("horizontal", "水平"),
                            ("vertical", "垂直"),
                            ("both", "双向"),
                        ],
                    );
                    num(ui, q, "amplitude", "幅度", 10., 0., 500., 0.5);
                    num(
                        ui,
                        q,
                        "frequency",
                        "频率",
                        if ribbon { 0.5 } else { 2. },
                        0.,
                        50.,
                        0.05,
                    );
                    num(ui, q, "segments", "网格段数", 10., 1., 100., 1.);
                    if ribbon {
                        num(ui, q, "damping", "衰减", 2., 0.01, 10., 0.05);
                        num(ui, q, "phaseScale", "相位", 0.2, 0., 5., 0.01);
                    }
                }
                "jelly" | "breathe" | "squash" | "petrify" | "glow" => {
                    let intensity = match st(q, "type") {
                        "jelly" => {
                            num(ui, q, "stiffness", "刚度", 8., 0., 100., 0.1);
                            num(ui, q, "damping", "阻尼", 0.3, 0., 10., 0.01);
                            0.3
                        }
                        "breathe" => 0.05,
                        "squash" => 0.2,
                        "glow" => {
                            num(ui, q, "size", "半径", 4., 0., 64., 1.);
                            crate::inspector::color(ui, q, "color", "光色");
                            2.
                        }
                        _ => {
                            check(ui, q, "grayScale", "灰度", true);
                            num(ui, q, "seed", "纹理种子", 17., 0., 10000., 1.);
                            1.
                        }
                    };
                    num(ui, q, "intensity", "强度", intensity, 0., 5., 0.01);
                }
                "motion_blur" => {
                    num(ui, q, "angle", "角度", 0., -360., 360., 1.);
                    if q["velocityX"].is_number() || q["velocityY"].is_number() {
                        num(ui, q, "velocityX", "水平速度", 0., -500., 500., 1.);
                        num(ui, q, "velocityY", "垂直速度", 0., -500., 500., 1.);
                    } else {
                        num(ui, q, "velocity", "速度", 0., 0., 500., 1.);
                    }
                    num(ui, q, "kernelSize", "采样数", 5., 3., 31., 2.);
                }
                "shatter" => {
                    let mut fragments = q["aaFragments"] == true;
                    if ui
                        .checkbox(&mut fragments, "碎片飞散（关闭时按原版淡出）")
                        .changed()
                    {
                        q["aaFragments"] = json!(fragments);
                    }
                    ui.add_enabled_ui(fragments, |ui| {
                        num(ui, q, "pieceCount", "密度", 5., 1., 20., 1.);
                        num(ui, q, "explodeForce", "力度", 10., 0., 100., 1.);
                        num(ui, q, "aaSeed", "随机种子", 1., 0., 65535., 1.);
                    });
                }
                _ => num(ui, q, "amplitude", "幅度", 10., 0., 500., 0.5),
            }
            let speed = match st(q, "type") {
                "shake" => 5.,
                "squash" => 2.,
                "ribbon" => 0.5,
                "wave" | "float" | "breathe" => 1.,
                _ => return,
            };
            num(ui, q, "speed", "速度", speed, 0., 10., 0.05);
        }
        _ => {
            crate::inspector::easing(ui, t);
            let visibility = t["trackType"] == "visibility";
            let imported = t["aaXfl"] == true;
            if !visibility {
                let id = match st(t, "targetObjectId") {
                    "" | "_self" => root,
                    k => k,
                };
                if let Some(base) = objects.iter().find(|o| o["id"] == id) {
                    let mut pivot = json!({"x":n(&t["pivot"],"x",n(base,"transformOriginX",0.)),"y":n(&t["pivot"],"y",n(base,"transformOriginY",0.))});
                    let old = pivot.clone();
                    num(ui, &mut pivot, "x", "轨道中心 X", 0., -99999., 99999., 0.5);
                    num(ui, &mut pivot, "y", "轨道中心 Y", 0., -99999., 99999., 0.5);
                    if old != pivot {
                        move_track_pivot(t, base, n(&pivot, "x", 0.), n(&pivot, "y", 0.));
                    }
                }
            }
            if ui.button("＋ 关键帧").clicked() {
                let mut times = arr(t, "keyframes")
                    .iter()
                    .map(|v| n(v, "time", 0.))
                    .collect::<Vec<_>>();
                times.extend([0., 1.]);
                times.sort_by(f32::total_cmp);
                let at = times
                    .windows(2)
                    .max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])))
                    .map(|v| (v[0] + v[1]) / 2.)
                    .unwrap_or(0.5);
                insert_pose(t, at, None);
            }
            let mut cut = None;
            if let Some(keys) = t["keyframes"].as_array_mut() {
                for (i, key) in keys.iter_mut().enumerate() {
                    ui.push_id(i, |ui| {
                        ui.horizontal(|ui| {
                            num(ui, key, "time", "位置", 0., 0., 1., 0.01);
                            if ui.small_button("删帧").clicked() {
                                cut = Some(i)
                            }
                        });
                        if visibility {
                            num(ui, key, "alpha", "透明度", 1., 0., 1., 0.01);
                        } else {
                            geometry(ui, key);
                            check(ui, key, "flipX", "相对镜像", false);
                        }
                        if imported {
                            if !visibility {
                                num(ui, key, "aaShearX", "相对剪切", 0., -100., 100., 0.01);
                                num(ui, key, "alpha", "透明度倍数", 1., 0., 100., 0.01);
                            }
                            if key["aaGuide"].is_object() {
                                ui.collapsing("运动引导路径", |ui| {
                                    for branch in 0..arr(key, "aaBranches").len() {
                                        if ui
                                            .small_button(format!("切换到备选路径 {}", branch + 1))
                                            .clicked()
                                        {
                                            let old = key["aaGuide"].take();
                                            key["aaGuide"] = key["aaBranches"][branch].take();
                                            key["aaBranches"][branch] = old;
                                        }
                                    }
                                    check(ui, key, "aaOrient", "沿切线调整朝向", false);
                                    check(ui, key, "aaReverse", "反向", false);
                                    crate::inspector::vector::path(ui, &mut key["aaGuide"]);
                                });
                            }
                            check(ui, key, "aaHold", "保持到下一帧", false);
                            if key["aaHold"] != true {
                                if key["aaCurve"].is_array() {
                                    if ui.button("移除自定义缓动曲线").clicked() {
                                        key.as_object_mut().unwrap().remove("aaCurve");
                                    }
                                } else {
                                    num(ui, key, "aaEase", "补间加速度", 0., -100., 100., 1.);
                                }
                            }
                        }
                        let mut split = key["out"].is_object();
                        if ui.checkbox(&mut split, "独立出帧").changed() {
                            if split {
                                key["out"] = json!({})
                            } else {
                                key.as_object_mut().unwrap().remove("out");
                            }
                        }
                        if split {
                            if visibility {
                                num(ui, &mut key["out"], "alpha", "出帧透明度", 1., 0., 1., 0.01)
                            } else {
                                geometry(ui, &mut key["out"]);
                            }
                        }
                        ui.separator();
                    });
                }
                if let Some(i) = cut {
                    keys.remove(i);
                }
                if !ui.input(|i| i.pointer.any_down()) {
                    keys.sort_by(|a, b| n(a, "time", 0.).total_cmp(&n(b, "time", 0.)));
                }
            }
        }
    }
}
