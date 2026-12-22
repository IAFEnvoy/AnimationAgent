use super::*;
use crate::{render::Aff, timeline::VideoClip};

fn seconds(ui: &mut Ui, label: &str, ms: &mut f32, min: f32, max: f32) -> bool {
    let mut value = *ms / 1000.;
    let changed = ui
        .add(
            DragValue::new(&mut value)
                .prefix(label)
                .suffix(" 秒")
                .speed(0.01)
                .fixed_decimals(3)
                .range(min / 1000. ..=max / 1000.),
        )
        .changed();
    if changed {
        *ms = (value * 1000.).clamp(min, max);
    }
    changed
}

pub(super) fn panel(ui: &mut Ui, d: &mut Document, i: usize) {
    let o = &d.objs()[i];
    let asset = crate::render::material(&d.p, o);
    if asset["type"] != "video" {
        return;
    }
    let mut clip = VideoClip::read(o, asset);
    let length = n(asset, "durationMs", 0.);
    let mut changed = false;
    section(ui, "视频剪辑", true, |ui| {
        ui.weak("仅修改当前实例，不改变源文件。");
        let previous_duration = clip.duration_ms();
        changed |= seconds(ui, "时间线起点 ", &mut clip.start_ms, 0., 86_400_000.);
        ui.horizontal_wrapped(|ui| {
            let upper = if length >= 1. { length } else { f32::MAX };
            let last = (clip.source_out_ms.min(upper) - 1.).max(0.);
            changed |= seconds(ui, "入点 ", &mut clip.source_in_ms, 0., last);
            changed |= seconds(
                ui,
                "出点 ",
                &mut clip.source_out_ms,
                (clip.source_in_ms + 1.).min(upper),
                upper,
            );
            if length >= 1. && ui.small_button("恢复全片").clicked() {
                clip.source_in_ms = 0.;
                clip.source_out_ms = length;
                changed = true;
            }
        });
        changed |= ui
            .add(
                DragValue::new(&mut clip.playback_rate)
                    .prefix("速度 ")
                    .suffix("×")
                    .speed(0.01)
                    .range(0.25..=4.),
            )
            .changed();
        changed |= ui
            .checkbox(&mut clip.reverse, "倒放")
            .on_hover_text("从出点向入点播放，入点和出点仍按素材时间填写")
            .changed();
        let duration = clip.duration_ms();
        ui.weak(format!(
            "片长 {:.3} 秒 · 结束于 {:.3} 秒",
            duration / 1000.,
            (clip.start_ms + duration) / 1000.
        ));
        ui.horizontal_wrapped(|ui| {
            ui.label("结束后");
            for (key, label) in [("hide", "隐藏"), ("hold", "停在末帧"), ("loop", "循环")] {
                changed |= ui
                    .selectable_value(&mut clip.end_mode, key.to_owned(), label)
                    .changed();
            }
        });
        if duration < previous_duration {
            clip.fade_in_ms = clip.fade_in_ms.min(duration.max(0.));
            clip.fade_out_ms = clip.fade_out_ms.min(duration.max(0.));
        }
    });
    let mut preserve = o["aaPreservePitch"] == true;
    let audio_only = o["aaVideoAudioOnly"] == true;
    let mut detach = false;
    section(ui, "视频原声", true, |ui| {
        let label = if clip.reverse {
            "倒放原声（取消则静音）"
        } else {
            "播放原声"
        };
        changed |= ui.checkbox(&mut clip.audio_enabled, label).changed();
        ui.add_enabled_ui(clip.audio_enabled, |ui| {
            changed |= ui.checkbox(&mut preserve, "变速不变调（atempo）").changed();
            let mut volume = clip.volume * 100.;
            if ui
                .add(
                    egui::Slider::new(&mut volume, 0. ..=200.)
                        .suffix("%")
                        .text("音量"),
                )
                .changed()
            {
                clip.volume = volume / 100.;
                changed = true;
            }
            let duration = clip.duration_ms().max(0.);
            ui.horizontal_wrapped(|ui| {
                changed |= seconds(ui, "淡入 ", &mut clip.fade_in_ms, 0., duration);
                changed |= seconds(ui, "淡出 ", &mut clip.fade_out_ms, 0., duration);
            });
        });
        if !audio_only {
            detach = ui
                .button("分离原声")
                .on_hover_text("生成可独立修剪的原声轨道，原画面静音，不复制文件")
                .clicked();
        }
    });
    if detach || audio_only {
        if preserve != (o["aaPreservePitch"] == true) {
            d.scene_mut()["setup"]["objects"][i]["aaPreservePitch"] = json!(preserve);
        }
        if detach {
            detach_audio(d, i, clip);
        } else if changed {
            clip.write(&mut d.scene_mut()["setup"]["objects"][i]);
        }
        return;
    }
    let size = &asset["aaSize"];
    let w = size[0].as_f64().unwrap_or(n(o, "width", 300.) as f64) as f32;
    let h = size[1].as_f64().unwrap_or(n(o, "height", 200.) as f64) as f32;
    let camera = Aff::camera(&d.scene()["setup"]["camera"]).inv();
    let parent = st(o, "parentId");
    let local = d
        .objs()
        .iter()
        .position(|p| !parent.is_empty() && p["id"] == parent)
        .map(|j| world_transform(d.objs(), j).inv())
        .unwrap_or(Aff(1., 0., 0., 0., 1., 0.));
    let o = &mut d.scene_mut()["setup"]["objects"][i];
    if preserve != (o["aaPreservePitch"] == true) {
        o["aaPreservePitch"] = json!(preserve);
    }
    section(ui, "视频裁切与构图", true, |ui| {
        ui.horizontal_wrapped(|ui| {
            num(
                ui,
                o,
                "aaVideoFadeIn",
                "画面淡入 ms",
                0.,
                0.,
                clip.duration_ms(),
                5.,
            );
            num(
                ui,
                o,
                "aaVideoFadeOut",
                "画面淡出 ms",
                0.,
                0.,
                clip.duration_ms(),
                5.,
            );
        });
        ui.horizontal_wrapped(|ui| {
            for (k, label) in ["左 ", "上 ", "右 ", "下 "].into_iter().enumerate() {
                let mut percent = clip.crop[k] * 100.;
                let limit = (99.0 - clip.crop[(k + 2) % 4] * 100.).max(0.);
                if ui
                    .add(
                        DragValue::new(&mut percent)
                            .prefix(label)
                            .suffix("%")
                            .speed(0.1)
                            .range(0. ..=limit),
                    )
                    .changed()
                {
                    clip.crop[k] = percent / 100.;
                    changed = true;
                }
            }
            if ui.small_button("清除裁切").clicked() {
                clip.crop = [0.; 4];
                changed = true;
            }
        });
        ui.horizontal_wrapped(|ui| {
            check(ui, o, "flipX", "水平翻转", false);
            let sy = n(o, "scaleY", 1.);
            let mut flipped = sy < 0.;
            if ui.checkbox(&mut flipped, "垂直翻转").changed() {
                o["scaleY"] = json!(-sy);
                o["aaShearX"] = json!(-n(o, "aaShearX", 0.));
            }
        });
        let [l, t, r, b] = clip.crop;
        let width = (w * (1. - l - r)).max(1.);
        let height = (h * (1. - t - b)).max(1.);
        ui.horizontal_wrapped(|ui| {
            if ui.button("原始尺寸").clicked() {
                o["width"] = json!(width);
                o["height"] = json!(height);
                o["scaleX"] = json!(n(o, "scaleX", 1.).signum());
                o["scaleY"] = json!(n(o, "scaleY", 1.).signum());
            }
            for (label, fill) in [("适配画布", false), ("填满画布", true)] {
                if ui
                    .add_enabled(
                        local.0 * local.4 != local.1 * local.3,
                        egui::Button::new(label),
                    )
                    .on_hover_text("按裁切后比例居中，重置画面旋转和缩放")
                    .clicked()
                {
                    let sx = camera.0 / width;
                    let sy = camera.4 / height;
                    let scale = if fill { sx.max(sy) } else { sx.min(sy) };
                    let [x, y] = camera.xy(0.5, 0.5);
                    let parent_mirrored = local.0 * local.4 < local.1 * local.3;
                    let flip = if (o["flipX"] == true) != parent_mirrored {
                        -1.
                    } else {
                        1.
                    };
                    let vertical = n(o, "scaleY", 1.) < 0.;
                    o["width"] = json!(width * scale);
                    o["height"] = json!(height * scale);
                    local.mul(Aff(flip, 0., x, 0., 1., y)).apply_to(o);
                    if vertical {
                        o["scaleY"] = json!(-n(o, "scaleY", 1.));
                        o["aaShearX"] = json!(-n(o, "aaShearX", 0.));
                        let oy = n(o, "transformOriginY", 0.);
                        let transform = Aff::local(o);
                        o["x"] = json!(n(o, "x", 0.) + 2. * oy * transform.1);
                        o["y"] = json!(n(o, "y", 0.) + 2. * oy * transform.4);
                    }
                }
            }
        });
    });
    if changed {
        clip.write(o);
    }
}

fn detach_audio(d: &mut Document, i: usize, mut clip: VideoClip) {
    let src = &d.objs()[i];
    let name = format!("原声 · {}", st(src, "name"));
    let kind = st(src, "type").to_owned();
    let reference = src["refId"].clone();
    let pitch = src.get("aaPreservePitch").cloned();
    let mut audio = d.make(&kind, &name);
    audio["refId"] = reference;
    if let Some(value) = pitch {
        audio["aaPreservePitch"] = value;
    }
    audio["aaVideoAudioOnly"] = json!(true);
    clip.audio_enabled = true;
    clip.write(&mut audio);
    clip.audio_enabled = false;
    clip.write(&mut d.scene_mut()["setup"]["objects"][i]);
    d.insert(audio);
}

#[cfg(test)]
#[test]
fn video_detach_preserves_clip_without_duplicate_picture() {
    let mut d = Document::default();
    d.p = json!({"episodes":[{"scenes":[{"setup":{"objects":[{"id":"v","refId":"src","type":"prop","name":"样片"}]}}]}]});
    let asset = json!({"durationMs":5000});
    let mut clip = VideoClip::read(&V::Null, &asset);
    clip.reverse = true;
    clip.source_in_ms = 500.;
    clip.audio_enabled = true;
    d.scene_mut()["setup"]["objects"][0]["aaPreservePitch"] = json!(true);
    detach_audio(&mut d, 0, clip.clone());
    assert_eq!(d.objs().len(), 2);
    assert_eq!(d.objs()[1]["aaPreservePitch"], true);
    assert_eq!(d.objs()[0]["videoClip"]["audioEnabled"], false);
    assert_eq!(d.objs()[1]["aaVideoAudioOnly"], true);
    assert_eq!(VideoClip::read(&d.objs()[1], &asset), clip);
}
