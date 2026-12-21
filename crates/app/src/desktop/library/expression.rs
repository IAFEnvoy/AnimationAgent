use super::*;
use egui::{Color32, ColorImage, Rect, Sense, TextureHandle, pos2, vec2};
use std::{collections::VecDeque, path::PathBuf};

#[derive(Clone, Default)]
struct Cache(VecDeque<(PathBuf, String, Option<(TextureHandle, egui::Vec2)>)>);

fn texture(ui: &Ui, root: &Path, url: &str) -> Option<(TextureHandle, egui::Vec2)> {
    if url.is_empty() {
        return None;
    }
    let id = egui::Id::unique("aa-library-image-cache");
    let mut cache = ui
        .ctx()
        .data_mut(|d| d.get_temp::<Cache>(id).unwrap_or_default());
    if let Some(i) = cache
        .0
        .iter()
        .position(|(dir, key, _)| dir == root && key == url)
    {
        let entry = cache.0.remove(i).unwrap();
        let tex = entry.2.clone();
        cache.0.push_back(entry);
        ui.ctx().data_mut(|d| d.insert_temp(id, cache));
        return tex;
    }
    let tex = (|| {
        let path = crate::render::resolve(root, url).ok()?;
        let image = image::open(path).ok()?;
        let native = vec2(image.width() as f32, image.height() as f32);
        let rgba = if native.x.max(native.y) > 1024. {
            image.thumbnail(1024, 1024).to_rgba8()
        } else {
            image.to_rgba8()
        };
        let image = ColorImage::from_rgba_unmultiplied(
            [rgba.width() as usize, rgba.height() as usize],
            rgba.as_raw(),
        );
        Some((
            ui.ctx()
                .load_texture(url, image, egui::TextureOptions::LINEAR),
            native,
        ))
    })();
    cache.0.push_back((root.into(), url.into(), tex.clone()));
    if cache.0.len() > 64 {
        cache.0.pop_front();
    }
    ui.ctx().data_mut(|d| d.insert_temp(id, cache));
    tex
}

pub(super) fn thumb(ui: &mut Ui, root: &Path, url: &str, side: f32) {
    if let Some((tex, native)) = texture(ui, root, url) {
        ui.image((tex.id(), native * (side / native.x.max(native.y))));
    } else {
        ui.weak("无缩略图");
    }
}

fn preview_frame(v: &V, speaking: Option<f32>) -> String {
    let p = json!({"expressions":{"preview":v}});
    let o = json!({"type":"expression","refId":"preview","_speaking":speaking.is_some(),"_frameTime":speaking.unwrap_or_default()});
    crate::render::source(
        &p,
        &o,
        &Frame {
            setup: false,
            objects: vec![],
            camera: V::Null,
            subtitle: String::new(),
            subtitle_style: V::Null,
            time: 0.,
        },
    )
    .to_owned()
}

fn anchor_at(rect: Rect, p: egui::Pos2, flip: bool) -> V {
    let x = ((p.x - rect.min.x) / rect.width()).clamp(0., 1.);
    let y = ((p.y - rect.min.y) / rect.height()).clamp(0., 1.);
    json!({"x":if flip { 1.-x } else { x },"y":y})
}

pub(super) fn editor(ui: &mut Ui, root: &Path, v: &mut V) {
    let key = ui.scope_id().with("expression-calibration");
    let now = ui.input(|i| i.time);
    let mut native = ui
        .ctx()
        .data_mut(|d| d.get_temp::<bool>(key).unwrap_or(false));
    let mut time = None;
    ui.horizontal_wrapped(|ui| {
        let talk = ui.add_enabled(
            !arr(v, "speakingFrames").is_empty(),
            egui::Button::new("按住模拟说话").sense(Sense::click_and_drag()),
        );
        let clock = key.with("talk");
        if talk.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down()) {
            let start = ui.ctx().data_mut(|d| {
                let t = d.get_temp::<f64>(clock).unwrap_or(now);
                d.insert_temp(clock, t);
                t
            });
            time = Some(((now - start) * 1000.) as f32);
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(8));
        } else {
            ui.ctx().data_mut(|d| d.remove::<f64>(clock));
        }
        if ui.small_button("锚点居中").clicked() {
            v["anchor"] = json!({"x":0.5,"y":0.5});
        }
        if ui.small_button("原尺寸对齐").clicked() {
            v["defaultScale"] = json!(1);
            native = true;
        }
        ui.checkbox(&mut native, "100% 显示");
    });
    ui.ctx().data_mut(|d| d.insert_temp(key, native));
    let url = preview_frame(v, time);
    let Some((tex, size)) = texture(ui, root, &url) else {
        ui.weak("预览图片不可用");
        return;
    };
    let (canvas, response) = ui.allocate_exact_size(
        vec2(ui.available_width().max(32.), 170.),
        Sense::click_and_drag(),
    );
    let scale = n(v, "defaultScale", 1.).clamp(0.1, 5.);
    let fit = if native {
        1.
    } else {
        (canvas.width() / size.x).min(canvas.height() / size.y) * 0.9
    };
    let rect = Rect::from_center_size(canvas.center(), size * fit * scale);
    let flip = v["flipHorizontal"] == true;
    if (response.clicked() || response.is_pointer_button_down_on())
        && let Some(p) = response.interact_pointer_pos()
    {
        v["anchor"] = anchor_at(rect, p, flip);
    }
    let painter = ui
        .painter()
        .with_clip_rect(canvas.intersect(ui.clip_rect()));
    painter.rect_filled(canvas, 3., ui.visuals().faint_bg_color);
    // Mirrored UVs keep the logical anchor coordinates in the source image.
    let uv = if flip {
        Rect {
            min: pos2(1., 0.),
            max: pos2(0., 1.),
        }
    } else {
        Rect::from_min_max(pos2(0., 0.), pos2(1., 1.))
    };
    painter.image(tex.id(), rect, uv, Color32::WHITE);
    let x = n(&v["anchor"], "x", 0.5);
    let pos =
        rect.min + rect.size() * vec2(if flip { 1. - x } else { x }, n(&v["anchor"], "y", 0.5));
    let stroke = egui::Stroke::new(2., Color32::YELLOW);
    painter.line_segment([pos - vec2(7., 0.), pos + vec2(7., 0.)], stroke);
    painter.line_segment([pos - vec2(0., 7.), pos + vec2(0., 7.)], stroke);
    ui.weak("点按或拖动十字锚点；坐标以未镜像的原图为准。");
}

fn matches(asset: &V, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    [st(asset, "name"), st(asset, "id")]
        .into_iter()
        .chain(arr(asset, "tags").iter().filter_map(V::as_str))
        .any(|s| s.to_lowercase().contains(&query))
}

pub(super) fn picker(ui: &mut Ui, p: &V, root: &Path, selected: &str) -> Option<String> {
    let assets = p["expressions"].as_object()?;
    let label = if selected.is_empty() {
        "使用图层默认"
    } else {
        assets.get(selected).map_or("表情缺失", |v| st(v, "name"))
    };
    let mut next = None;
    ui.menu_button(label, |ui| {
        let id = ui.scope_id().with("expression-search");
        let mut query = ui
            .ctx()
            .data_mut(|d| d.get_temp::<String>(id).unwrap_or_default());
        ui.add(egui::TextEdit::singleline(&mut query).hint_text("按名称、标签或 ID 筛选"));
        ui.ctx().data_mut(|d| d.insert_temp(id, query.clone()));
        if ui
            .selectable_label(selected.is_empty(), "使用图层默认")
            .clicked()
        {
            next = Some(String::new());
            ui.close();
        }
        egui::ScrollArea::vertical()
            .max_height(240.)
            .show(ui, |ui| {
                let mut count = 0;
                for (key, asset) in assets.iter().filter(|(key, v)| {
                    matches(v, &query) || key.to_lowercase().contains(&query.trim().to_lowercase())
                }) {
                    count += 1;
                    ui.horizontal(|ui| {
                        thumb(ui, root, &preview_frame(asset, None), 36.);
                        if ui
                            .selectable_label(selected == key, st(asset, "name"))
                            .clicked()
                        {
                            next = Some(key.clone());
                            ui.close();
                        }
                    });
                }
                if count == 0 {
                    ui.weak("无匹配表情");
                }
            });
    });
    next
}

#[test]
fn anchor_and_hold_use_the_renderer_frames() {
    let v = json!({"defaultFrame":{"url":"rest"},"speakingFrames":[{"url":"a"},{"url":"b"}],"speakingFps":10,"speakingLoop":true});
    assert_eq!(preview_frame(&v, None), "rest");
    assert_eq!(preview_frame(&v, Some(0.)), "a");
    assert_eq!(preview_frame(&v, Some(150.)), "b");
    assert_eq!(preview_frame(&v, Some(210.)), "a");
    assert_eq!(preview_frame(&v, None), "rest");
    let r = Rect::from_min_size(pos2(10., 10.), vec2(100., 100.));
    assert_eq!(
        anchor_at(r, pos2(35., 60.), true),
        json!({"x":0.75,"y":0.5})
    );
    assert!(matches(
        &json!({"name":"日本語","tags":["Smile"]}),
        " smile "
    ));
}

#[test]
fn dialogue_expression_is_isolated_by_instance_and_reverts() {
    let s = json!({"setup":{"objects":[{"id":"a","type":"composite","visible":true},{"id":"b","type":"composite","visible":true},
        {"id":"ae","parentId":"a","type":"expression","refId":"rest","visible":true},{"id":"be","parentId":"b","type":"expression","refId":"rest","visible":true}]},
        "script":[{"type":"dialogue","instanceId":"a","expression":"smile","ttsConfig":{"duration":100}},
        {"type":"dialogue","instanceId":"b","expression":"sad","ttsConfig":{"duration":100}}]});
    let get = |t, id: &str| {
        evaluate(Path::new("."), &json!({}), &s, t, false)
            .objects
            .into_iter()
            .find(|o| o["id"] == id)
            .unwrap()["refId"]
            .clone()
    };
    assert_eq!(get(10., "ae"), "smile");
    assert_eq!(get(10., "be"), "rest");
    assert_eq!(get(110., "ae"), "rest");
    assert_eq!(get(110., "be"), "sad");
}

pub(super) fn project_panel(ui: &mut Ui, d: &mut Document) {
    ui.collapsing("表情素材与本场对白表情", |ui| {
        let root = d.root().to_owned();
        let project = d.asset_path();
        let id = ui.scope_id().with(("expression-asset", d.asset_path()));
        let mut selected = ui
            .ctx()
            .data_mut(|data| data.get_temp::<String>(id).unwrap_or_default());
        ui.horizontal_wrapped(|ui| {
            ui.label("校准素材");
            if let Some(next) = picker(ui, &d.p, &root, &selected) {
                selected = next;
            }
        });
        ui.ctx()
            .data_mut(|data| data.insert_temp(id, selected.clone()));
        if let Some(v) =
            d.p.get_mut("expressions")
                .and_then(|v| v.get_mut(&selected))
        {
            let result = ui
                .push_id(&selected, |ui| {
                    text(ui, v, "name", "表情名称", false);
                    frames(ui, &project, v, true)
                })
                .inner;
            if let Err(e) = result {
                ui.colored_label(ui.visuals().error_fg_color, e.to_string());
            }
        }
        ui.separator();
        ui.weak("仅切换所选台词的表情，不修改实例默认表情。");
        let scene = d.scene();
        let lines = arr(scene, "script");
        let key = ui
            .scope_id()
            .with(("expression-dialogue", d.asset_path(), d.ep, d.sc));
        let mut line = ui
            .ctx()
            .data_mut(|data| data.get_temp::<usize>(key).unwrap_or_default());
        let label = |i: usize, b: &V| {
            format!(
                "{} · {}",
                i + 1,
                st(b, "text").chars().take(24).collect::<String>()
            )
        };
        let mut choices = lines
            .iter()
            .enumerate()
            .filter(|(_, b)| b["type"] == "dialogue")
            .peekable();
        if let Some(&(i, _)) = choices.peek() {
            if lines.get(line).is_none_or(|b| b["type"] != "dialogue") {
                line = i;
            }
        } else {
            ui.weak("本场没有对白。");
            return;
        }
        egui::ComboBox::from_id_salt("dialogue-expression-line")
            .selected_text(label(line, &lines[line]))
            .show_ui(ui, |ui| {
                for (i, b) in choices {
                    ui.selectable_value(&mut line, i, label(i, b));
                }
            });
        ui.ctx().data_mut(|data| data.insert_temp(key, line));
        let block = &lines[line];
        let speaker = st(block, "instanceId");
        let objects = arr(&scene["setup"], "objects");
        let count = objects
            .iter()
            .filter(|o| {
                !speaker.is_empty() && o["type"] == "expression" && within(objects, o, speaker)
            })
            .count();
        if count == 0 {
            ui.weak("此台词未绑定带表情层的实例；需在剧本选角后才能看见切换。");
        } else {
            ui.weak(format!("绑定实例：{speaker}（{count} 个表情层）"));
        }
        if let Some(next) = ui
            .push_id(line, |ui| picker(ui, &d.p, &root, st(block, "expression")))
            .inner
        {
            let block = &mut d.scene_mut()["script"][line];
            if next.is_empty() {
                block.as_object_mut().unwrap().remove("expression");
            } else {
                block["expression"] = json!(next);
            }
        }
    });
}
