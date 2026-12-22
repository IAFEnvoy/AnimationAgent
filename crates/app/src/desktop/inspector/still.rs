use super::*;
use anyhow::Context;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

type Pending = Arc<Mutex<std::sync::mpsc::Receiver<Result<(PathBuf, V)>>>>;
fn job() -> egui::Id {
    egui::Id::unique("video-frame-extract")
}

fn extract(path: PathBuf, ms: f32, name: String, project: PathBuf) -> Result<(PathBuf, V)> {
    let (clip, first) = media::video::Clip::open(&path)?;
    let index = clip.index(ms.into(), false);
    let frame = if index == 0 {
        first
    } else {
        drop(first);
        clip.stream(index)?.read(index)?
    };
    let mut png = std::io::Cursor::new(Vec::new());
    frame.write_to(&mut png, image::ImageFormat::Png)?;
    let url = media::write_asset(&project, png.get_ref(), "png")?;
    Ok((
        project,
        json!({"name":format!("{name} · {:.3}s",ms/1000.),"type":"static","id":uid(),"tags":[],"url":url,"aaSize":[frame.width(), frame.height()],"createdAt":crate::editor::now()}),
    ))
}

pub(in crate::desktop) fn poll_still(ui: &Ui, d: &mut Document, status: &mut String) -> Result<()> {
    let Some(rx) = ui.data(|s| s.get_temp::<Pending>(job())) else {
        return Ok(());
    };
    let result = rx.lock().unwrap_or_else(|p| p.into_inner()).try_recv();
    if matches!(result, Err(std::sync::mpsc::TryRecvError::Empty)) {
        return Ok(());
    }
    ui.data_mut(|s| s.remove::<Pending>(job()));
    let (project, asset) = result.context("视频提帧任务中断")??;
    if project == d.asset_path() {
        *status = format!("已加入道具库：{}", st(&asset, "name"));
        push(&mut d.p["assets"], "props", asset);
    } else {
        *status = format!("工程已切换，提帧仅保存到原工程目录：{}", st(&asset, "url"));
    }
    Ok(())
}

pub(super) fn panel(ui: &mut Ui, d: &mut Document, i: usize, time: f32) -> Result<()> {
    let o = &d.objs()[i];
    let a = crate::render::material(&d.p, o);
    if a["type"] != "video" || o["aaVideoAudioOnly"] == true {
        return Ok(());
    }
    let clip = VideoClip::read(o, a);
    let id = ui.make_persistent_id(("freeze", st(o, "id")));
    let mut seconds = ui
        .data(|s| s.get_temp::<f32>(id))
        .unwrap_or(n(&o["aaVideoFreeze"], "durationMs", 1000.) / 1000.);
    let source = clip.source_time(time);
    let mut freeze = false;
    let mut clear = false;
    let mut save = false;
    let pending = ui.data(|s| s.get_temp::<Pending>(job()).is_some());
    section(ui, "画面定格与提帧", true, |ui| {
        ui.weak("按播放头取帧，定格只覆盖画面，不改变片长和原声。");
        if let Some(ms) = o["aaVideoFreeze"]["sourceMs"].as_f64() {
            ui.label(format!(
                "源 {:.3}s · 定格 {:.3}s",
                ms / 1000.,
                n(&o["aaVideoFreeze"], "durationMs", 0.) / 1000.
            ));
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add(
                    DragValue::new(&mut seconds)
                        .range(0.034..=86400.)
                        .speed(0.05)
                        .suffix(" 秒"),
                )
                .changed()
            {
                ui.data_mut(|s| s.insert_temp(id, seconds));
            }
            freeze = ui
                .add_enabled(source.is_some(), egui::Button::new("从此帧定格"))
                .clicked();
            clear = ui
                .add_enabled(
                    o["aaVideoFreeze"].is_object(),
                    egui::Button::new("清除定格"),
                )
                .clicked();
            save = ui
                .add_enabled(
                    !pending && source.is_some(),
                    egui::Button::new(if pending {
                        "提帧中…"
                    } else {
                        "原帧转道具"
                    }),
                )
                .clicked();
        });
        if source.is_none() {
            ui.weak("请将播放头移入视频片段。");
        }
    });
    if save && let Some(ms) = clip.picture_time(o, time) {
        let path = crate::render::resolve(d.root(), st(a, "url"))?;
        let project = d.asset_path();
        let name = st(a, "name").to_owned();
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ui.ctx().clone();
        std::thread::Builder::new()
            .name("video-still".into())
            .spawn(move || {
                let _ = tx.send(extract(path, ms, name, project));
                ctx.request_repaint();
            })?;
        ui.data_mut(|s| s.insert_temp(job(), Arc::new(Mutex::new(rx))));
    }
    if clear || freeze {
        let o = &mut d.scene_mut()["setup"]["objects"][i];
        clip.write(o);
        if clear {
            o.as_object_mut().unwrap().remove("aaVideoFreeze");
        } else {
            o["aaVideoFreeze"] = json!({"sourceMs":source,"durationMs":seconds*1000.});
        }
    }
    Ok(())
}

#[test]
fn freeze_preserves_audio_time_and_end() {
    let o = json!({"videoClip":{"sourceInMs":500,"sourceOutMs":3500,"playbackRate":2,"startMs":100},"aaVideoFreeze":{"sourceMs":700,"durationMs":500}});
    let c = VideoClip::read(&o, &V::Null);
    assert_eq!(c.picture_time(&o, 199.), Some(698.));
    assert_eq!(c.picture_time(&o, 699.), Some(700.));
    assert_eq!(c.source_time(699.), Some(1698.));
    assert_eq!(c.picture_time(&o, 700.), Some(1700.));
    assert_eq!(c.picture_time(&o, 1600.), None);
    let mut tail = c.clone();
    tail.source_in_ms = 1100.;
    tail.start_ms = 400.;
    assert_eq!(tail.picture_time(&o, 400.), Some(700.));
    assert_eq!(tail.picture_time(&o, 700.), Some(1700.));
}

#[test]
#[ignore = "requires a media-profile FFmpeg"]
fn extract_frame_preserves_transparent_pixels() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("alpha.webm");
    std::fs::write(
        &path,
        include_bytes!("../../engine/media/video-fixtures/alpha.webm"),
    )?;
    let (_, asset) = extract(path, 100., "透明".into(), root.path().join("test.aaproj"))?;
    let image = image::open(root.path().join(st(&asset, "url")))?.into_rgba8();
    assert!(image.pixels().any(|p| p[3] < 10));
    assert!(image.pixels().any(|p| p[3] > 245));
    Ok(())
}
