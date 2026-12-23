use super::*;
use anyhow::Context;
use serde_json::json;
use std::{
    fs,
    path::Path,
    sync::atomic::{AtomicBool, AtomicU32},
};
#[derive(Default)]
pub(super) struct State {
    msg: String,
    pose: pose::Viewer,
    pair: Option<[egui::TextureHandle; 2]>,
    split: f32,
    play: Option<(Arc<AtomicBool>, JoinHandle<Result<()>>)>,
    images: Option<JoinHandle<Result<[egui::ColorImage; 2]>>>,
}
impl Drop for State {
    fn drop(&mut self) {
        self.stop()
    }
}
impl State {
    pub(super) fn stop(&mut self) {
        if let Some((flag, _)) = self.play.take() {
            flag.store(true, Ordering::Relaxed)
        }
    }
    fn listen(&mut self, path: PathBuf) {
        self.stop();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        self.play = Some((
            stop,
            std::thread::spawn(move || {
                let (pcm, hz) = local::decode(&path, &flag)?;
                let tmp = tempfile::tempdir()?;
                let ms = pcm.len() as u64 * 500 / hz as u64;
                fs::write(tmp.path().join("preview.wav"), recording::wave(&pcm, hz))?;
                let episode = json!({"scenes":[{"script":[{"type":"narration","text":"试听","ttsConfig":{"audioPath":"preview.wav","duration":ms,"volume":1}}]}]});
                let mix = media::Mix::episode(tmp.path(), &Value::Null, &episode)?;
                if flag.load(Ordering::Relaxed) {
                    return Ok(());
                }
                let _stream = mix
                    .play(0., 1., Arc::new(AtomicU32::new(1f32.to_bits())), None)?
                    .context("无可用音频设备")?;
                let start = std::time::Instant::now();
                while !flag.load(Ordering::Relaxed)
                    && start.elapsed().as_millis() < ms as u128 + 100
                {
                    std::thread::sleep(std::time::Duration::from_millis(30))
                }
                Ok(())
            }),
        ));
    }
    fn compare(&mut self, ui: &mut Ui, a: &Path, b: &Path) -> Result<()> {
        if self.images.is_none() && self.pair.is_none() {
            let paths = [a.to_owned(), b.to_owned()];
            self.images = Some(std::thread::spawn(move || {
                let load = |p: &Path| -> Result<_> {
                    let img = image::open(p)?.thumbnail(900, 480).into_rgba8();
                    Ok(egui::ColorImage::from_rgba_unmultiplied(
                        [img.width() as usize, img.height() as usize],
                        &img,
                    ))
                };
                Ok([load(&paths[0])?, load(&paths[1])?])
            }));
            self.split = 0.5;
        }
        if let Some(h) = &self.images {
            if !h.is_finished() {
                ui.spinner();
                return Ok(());
            }
            let images = self
                .images
                .take()
                .unwrap()
                .join()
                .map_err(|_| anyhow::anyhow!("预览中断"))??;
            self.pair =
                Some(images.map(|im| ui.ctx().load_texture("超分对比", im, Default::default())));
        }
        if let Some([left, right]) = &self.pair {
            let size = right.resolution_vec2();
            let (rect, response) = ui.allocate_exact_size(
                size * (ui.available_width() / size.x).min(280. / size.y),
                egui::Sense::click_and_drag(),
            );
            if let Some(p) = response.interact_pointer_pos() {
                self.split = ((p.x - rect.left()) / rect.width()).clamp(0., 1.)
            }
            let x = rect.left() + rect.width() * self.split;
            let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.));
            for (t, l, r) in [(left, rect.left(), x), (right, x, rect.right())] {
                let mut clip = rect;
                clip.min.x = l;
                clip.max.x = r;
                ui.painter_at(clip).image(t.id(), rect, uv, Color32::WHITE);
            }
            ui.painter().vline(x, rect.y_range(), (1., Color32::WHITE));
            ui.weak("左：原图   |   右：超分 · 拖动比较");
        }
        Ok(())
    }
}
fn same(doc: &Document, url: &str, path: &Path) -> bool {
    !url.is_empty()
        && crate::render::resolve(doc.root(), url)
            .and_then(|p| Ok(p.canonicalize()?))
            .is_ok_and(|a| path.canonicalize().is_ok_and(|b| a == b))
}
pub(super) fn apply(doc: &mut Document, f: impl FnOnce(&mut Document) -> Result<()>) -> Result<()> {
    doc.save()?;
    let old = doc.p.clone();
    let selected = doc.object.clone();
    if let Err(e) = f(doc).and_then(|_| doc.save()) {
        doc.p = old;
        doc.object = selected;
        return Err(e);
    }
    Ok(())
}
fn replace_image(doc: &mut Document, input: &Path, path: &Path) -> Result<()> {
    let idx = doc.selected().context("请选中原图对象")?;
    let o = &doc.objs()[idx];
    let kind = match st(o, "type") {
        "prop" => "props",
        "background" => "backgrounds",
        _ => anyhow::bail!("请选中道具或背景"),
    };
    let mut asset = crate::timeline::asset(&doc.p, o).clone();
    ensure!(same(doc, st(&asset, "url"), input), "当前对象与原图不匹配");
    let (w, h) = image::image_dimensions(path)?;
    let id = crate::editor::uid();
    asset["id"] = json!(id);
    asset["url"] = json!(media::write_asset(
        &doc.asset_path(),
        &fs::read(path)?,
        "png"
    )?);
    asset["aaSize"] = json!([w, h]);
    asset["name"] = json!(format!("{} · 4×", st(&asset, "name")));
    crate::document::push(&mut doc.p["assets"], kind, asset);
    doc.scene_mut()["setup"]["objects"][idx]["refId"] = json!(id);
    Ok(())
}
fn review(ui: &mut Ui, item: &mut Report, doc: &mut Document) -> Result<()> {
    let Some(store::Saved::Local(j)) = &item.job else {
        return Ok(());
    };
    let state = &mut item.review;
    if let Some(src) = &item.source
        && !j.reference.is_empty()
    {
        ui.label(&src.text);
        if ui.button("应用逐字时间到当前台词").clicked()
            && crate::dialog::confirm("应用对齐", "更新当前台词的逐字高亮与字幕时间？")
        {
            apply(doc, |d| {
                let i = d.block;
                let b = &d.scene()["script"][i];
                ensure!(
                    st(b, "text") == j.reference
                        && same(d, st(&b["ttsConfig"], "audioPath"), &j.input),
                    "台词或录音已改变"
                );
                let file = tempfile::NamedTempFile::new()?;
                fs::write(
                    file.path(),
                    serde_json::to_vec(&json!({"characters":src.marks}))?,
                )?;
                let root = d.root().to_owned();
                recording::align_block(
                    &mut d.scene_mut()["script"][i],
                    &root,
                    Some(file.path().to_owned()),
                )
            })?;
            state.msg = "已应用逐字对齐".into();
        }
        return Ok(());
    }
    let Some(first) = item.files.first() else {
        return Ok(());
    };
    if ui.small_button("打开输出目录").clicked() {
        std::process::Command::new("explorer.exe")
            .arg(first.parent().context("无目录")?)
            .spawn()?;
    }
    if j.adapter == "rife" {
        return crate::desktop::interpolate::review_ai(ui, doc, &j.input, first);
    }
    if j.adapter == "pose" {
        return state.pose.show(ui, first, doc);
    }
    if j.adapter == "anime4x" {
        state.compare(ui, &j.input, first)?;
        if ui.button("替换选中图片 · 保持舞台尺寸").clicked()
            && crate::dialog::confirm("替换图片", "仅替换当前选中对象的素材引用？")
        {
            apply(doc, |d| replace_image(d, &j.input, first))?;
            state.msg = "已替换图片".into();
        }
        return Ok(());
    }
    if state.play.as_ref().is_some_and(|(_, h)| h.is_finished()) {
        state
            .play
            .take()
            .unwrap()
            .1
            .join()
            .map_err(|_| anyhow::anyhow!("试听中断"))??;
    }
    if ui.small_button("试听原声").clicked() {
        state.listen(j.input.clone())
    }
    if state.play.is_some() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(120));
        if ui.small_button("停止试听").clicked() {
            state.stop()
        }
    }
    for (i, path) in item.files.iter().enumerate() {
        ui.horizontal(|ui| -> Result<()> {
            let label = if j.adapter == "gtcrn" {
                "降噪"
            } else if i == 0 {
                "人声"
            } else {
                "伴奏"
            };
            if ui.button(format!("试听{label}")).clicked() {
                state.listen(path.clone())
            }
            if ui.button("添加到场景音轨").clicked()
                && crate::dialog::confirm("添加音轨", format!("将{label}添加到当前场景？"))
            {
                apply(doc, |d| {
                    let url = media::write_asset(&d.asset_path(), &fs::read(path)?, "wav")?;
                    let id = crate::editor::uid();
                    crate::document::push(
                        &mut d.p["assets"],
                        "sounds",
                        json!({"id":id,"url":url,"type":"sfx","name":label}),
                    );
                    let mut o = d.make("audio", label);
                    o["refId"] = json!(id);
                    o["playbackState"] = json!("play");
                    d.insert(o);
                    Ok(())
                })?;
                state.msg = "已添加音轨".into();
            }
            if j.adapter == "gtcrn"
                && ui.button("替换当前台词录音").clicked()
                && crate::dialog::confirm("替换录音", "更新音频与口型？原始录音文件会保留。")
            {
                apply(doc, |d| {
                    let i = d.block;
                    ensure!(
                        same(
                            d,
                            st(&d.scene()["script"][i]["ttsConfig"], "audioPath"),
                            &j.input
                        ),
                        "当前台词不是原录音"
                    );
                    let url = media::write_asset(&d.asset_path(), &fs::read(path)?, "wav")?;
                    let (ms, keys) = media::record_timing(d.root(), &url)?;
                    let cfg = &mut d.scene_mut()["script"][i]["ttsConfig"];
                    cfg["audioPath"] = json!(url);
                    cfg["aaLipKeys"] = keys;
                    cfg["duration"] = json!(ms);
                    Ok(())
                })?;
                state.msg = "已替换录音".into();
            }
            Ok(())
        })
        .inner?;
    }
    Ok(())
}
pub(super) fn show(ui: &mut Ui, item: &mut Report, doc: &mut Document) {
    if doc.p.is_null()
        || !matches!(&item.job,Some(store::Saved::Local(j)) if !item.files.is_empty()||item.source.is_some()&&!j.reference.is_empty())
    {
        return;
    }
    let r = ui.collapsing("预览与应用", |ui| review(ui, item, doc));
    if r.body_returned.is_none() {
        item.review.stop();
        item.review.pair = None;
    }
    if let Some(Err(e)) = r.body_returned {
        item.review.msg = format!("{e:#}");
    }
    if !item.review.msg.is_empty() {
        ui.label(&item.review.msg);
    }
}
#[test]
fn replace_preserves_stage_size_and_undo() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("sample.aaproj");
    crate::editor::create(&path)?;
    let mut doc = Document::open(&path)?;
    let input = tmp.path().join("a.png");
    let output = tmp.path().join("b.png");
    image::RgbaImage::new(16, 10).save(&input)?;
    image::RgbaImage::new(64, 40).save(&output)?;
    doc.import(&input, "prop")?;
    doc.save()?;
    let original = doc.p.clone();
    let i = doc.selected().unwrap();
    let mut old = doc.objs()[i].clone();
    apply(&mut doc, |d| replace_image(d, &input, &output))?;
    assert_ne!(old["refId"], doc.objs()[i]["refId"]);
    old["refId"] = doc.objs()[i]["refId"].clone();
    assert_eq!(doc.objs()[i], old);
    doc.history(false)?;
    assert_eq!(doc.p, original);
    Ok(())
}
