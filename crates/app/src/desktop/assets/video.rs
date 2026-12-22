use super::*;
use crate::timeline::VideoClip;

pub(super) fn menu(ui: &mut Ui, app: &mut Studio, asset: &V) {
    if asset["type"] != "video" {
        return;
    }
    ui.menu_button("插入视频", |ui| {
        ui.weak("高分辨率视频播放预览自动使用低清代理，导出使用原片。");
        for (label, role) in [
            ("独立场景（当前场景后，含原声）", "scene"),
            ("画中画（右下角）", "pip"),
            ("背景", "background"),
            ("道具", "prop"),
        ] {
            if ui.button(label).clicked() {
                ui.close();
                let mut clip = VideoClip::read(&V::Null, asset);
                let result = if role == "scene" {
                    clip.audio_enabled = true;
                    insert_video_scene(&mut app.doc, asset, &clip)
                } else {
                    place(&mut app.doc, asset, &clip, role)
                };
                app.status = match result {
                    Ok(()) => {
                        app.stop();
                        if role == "scene" {
                            app.reset();
                        }
                        app.invalidate_stage();
                        app.setup = true;
                        app.workspace.request(PanelId::Properties);
                        format!("已插入视频：{label}")
                    }
                    Err(err) => err.to_string(),
                };
            }
        }
    });
}

pub(super) fn insert_scene(d: &mut Document, asset: &V, clip: &VideoClip) -> Result<()> {
    ensure!(
        asset["type"] == "video" && !st(asset, "id").is_empty(),
        "请选择视频素材"
    );
    ensure!(
        clip.duration_ms().is_finite() && clip.duration_ms() > 0.,
        "视频片段时长无效"
    );
    ensure!(!d.scene().is_null(), "请先选择当前场景");
    let index = d.sc + 1;
    let scenes = d.p["episodes"][d.ep]["scenes"]
        .as_array_mut()
        .context("缺少场景列表")?;
    let mut scene =
        crate::project::editor::blank(&uid(), &format!("视频插播 · {}", st(asset, "name")));
    scene["aaVideoInsert"] = json!(true);
    scenes.insert(index, scene);
    d.select(d.ep, index);
    let mut local = clip.clone();
    local.start_ms = 0.;
    place(d, asset, &local, "scene")
}

fn place(d: &mut Document, asset: &V, clip: &VideoClip, role: &str) -> Result<()> {
    ensure!(!d.scene().is_null(), "请先选择当前场景");
    let assets = &mut d.p["assets"];
    let background = role == "background"
        || (role == "scene"
            && arr(assets, "backgrounds")
                .iter()
                .any(|a| a["id"] == asset["id"]));
    let (field, kind) = if background {
        ("backgrounds", "background")
    } else {
        ("props", "prop")
    };
    // 素材按对象类型分库查找。跨库只复制元数据，同一文件重复插入复用目标库记录。
    let target = arr(assets, field);
    let reference = if target.iter().any(|a| a["id"] == asset["id"]) {
        asset["id"].clone()
    } else if let Some(a) = target
        .iter()
        .find(|a| a["type"] == "video" && !st(asset, "url").is_empty() && a["url"] == asset["url"])
    {
        a["id"].clone()
    } else {
        let mut copy = asset.clone();
        copy["id"] = json!(uid());
        let id = copy["id"].clone();
        push(assets, field, copy);
        id
    };
    let mut o = d.make(kind, st(asset, "name"));
    o["refId"] = reference;
    if role == "prop" {
        crate::project::imports::fit(&mut o, asset);
    } else {
        let camera = &d.scene()["setup"]["camera"];
        let zoom = n(camera, "zoom", 1.).max(0.01);
        let w = n(camera, "width", 1456.) / zoom;
        let h = n(camera, "height", 819.) / zoom;
        let sw = asset["aaSize"][0].as_f64().unwrap_or(16.) as f32;
        let sh = asset["aaSize"][1].as_f64().unwrap_or(9.) as f32;
        let (sw, sh) = (sw.max(1.), sh.max(1.));
        let mut scale = if role == "background" {
            (w / sw).max(h / sh)
        } else {
            (w / sw).min(h / sh)
        };
        if role == "pip" {
            scale *= 0.32;
            o["x"] = json!(n(&o, "x", 0.) + w * 0.46 - sw * scale / 2.);
            o["y"] = json!(n(&o, "y", 0.) + h * 0.46 - sh * scale / 2.);
        }
        o["width"] = json!(sw * scale);
        o["height"] = json!(sh * scale);
    }
    clip.write(&mut o);
    d.insert(o);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_between_scenes_uses_local_clip_clock() -> Result<()> {
        let asset = json!({"id":"v","type":"video","durationMs":8000,"url":"assets/v.mp4"});
        let mut d = Document::default();
        d.p = json!({"assets":{"props":[asset]},"episodes":[{"scenes":[{"id":"a"},{"id":"b"}]}]});
        let mut clip = VideoClip::read(&V::Null, &asset);
        clip.start_ms = 500.;
        clip.source_in_ms = 2000.;
        clip.playback_rate = 2.;
        clip.audio_enabled = true;
        insert_video_scene(&mut d, &asset, &clip)?;
        assert_eq!(d.sc, 1);
        assert_eq!(d.p["episodes"][0]["scenes"][2]["id"], "b");
        assert_eq!(d.scene()["aaVideoInsert"], true);
        assert_eq!(d.scene()["script"], json!([]));
        assert_eq!(crate::timeline::length(d.scene()), 3000.);
        clip.start_ms = 0.;
        assert_eq!(VideoClip::read(&d.objs()[0], &asset), clip);
        for _ in 0..2 {
            place(&mut d, &asset, &clip, "background")?;
        }
        assert_eq!(arr(&d.p["assets"], "backgrounds").len(), 1);
        assert_eq!(
            crate::timeline::asset(&d.p, &d.objs()[2])["url"],
            asset["url"]
        );
        Ok(())
    }
}
