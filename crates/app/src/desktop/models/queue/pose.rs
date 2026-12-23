use super::*;
use anyhow::Context;
use serde_json::json;
use std::{io::Write, path::Path, sync::atomic::AtomicBool};
mod rig;
type Frame = [[f32; 3]; 17];
const BONES: [(usize, usize, &str); 11] = [
    (5, 7, "左上臂"),
    (7, 9, "左前臂"),
    (6, 8, "右上臂"),
    (8, 10, "右前臂"),
    (11, 13, "左大腿"),
    (13, 15, "左小腿"),
    (12, 14, "右大腿"),
    (14, 16, "右小腿"),
    (5, 6, "肩线"),
    (11, 12, "胯线"),
    (1, 2, "头部"),
];
const MIN: f32 = 0.32;
pub(super) fn extract(
    m: &Model,
    dir: &Path,
    path: &Path,
    cancel: &AtomicBool,
    progress: &dyn Fn(&str),
) -> Result<PathBuf> {
    let info = media::video::probe(path)?;
    ensure!(info.duration_ms <= 120000., "最长 120 秒");
    let (clip, _) = media::video::Clip::open(path)?;
    let mut stream = clip.stream(0)?;
    let mut input = tempfile::NamedTempFile::new()?;
    let out = tempfile::NamedTempFile::new()?;
    let count = (info.duration_ms / 100.).ceil() as usize;
    for i in 0..count {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let index = clip.index(i as f64 * 100., false);
        if !stream.can_read(index) {
            stream = clip.stream(index)?
        }
        let frame = stream.read(index)?;
        let img = image::DynamicImage::ImageRgba8(frame)
            .resize(192, 192, image::imageops::FilterType::Triangle)
            .to_rgb8();
        let mut square = image::RgbImage::new(192, 192);
        image::imageops::replace(
            &mut square,
            &img,
            ((192 - img.width()) / 2) as i64,
            ((192 - img.height()) / 2) as i64,
        );
        input.write_all(&square)?;
        progress(&format!("采样 {}/{}", i + 1, count));
    }
    input.flush()?;
    resident::run(
        m,
        json!({"op":"run","path":dir,"adapter":"pose","input":input.path(),"output":out.path()}),
        cancel,
        progress,
    )?;
    let mut frames: Vec<Frame> = serde_json::from_reader(out.reopen()?)?;
    ensure!(frames.len() == count, "帧数不匹配");
    for i in 1..count {
        for j in 0..17 {
            if frames[i][j][2] >= MIN && frames[i - 1][j][2] >= MIN {
                for k in 0..2 {
                    frames[i][j][k] = frames[i][j][k] * 0.65 + frames[i - 1][j][k] * 0.35;
                }
            }
        }
    }
    let rows:Vec<_>=frames.iter().enumerate().map(|(i,f)|json!({"ms":i*100,"points":f,"missing":f.iter().filter(|p|p[2]>=MIN).count()<4,"occluded":f.iter().enumerate().filter_map(|(i,p)|(p[2]<MIN).then_some(i)).collect::<Vec<_>>()})).collect();
    local::publish(
        path,
        "姿态.json",
        &serde_json::to_vec(
            &json!({"version":1,"space":"192x192 letterbox normalized x,y,confidence","durationMs":info.duration_ms,"frames":rows}),
        )?,
    )
}
#[derive(Default)]
pub(super) struct Viewer {
    frames: Vec<Frame>,
    index: usize,
    bone: usize,
    ms: f64,
    save_preset: bool,
    rig: rig::Rig,
}
fn keys(frames: &[Frame], bone: usize, ms: f64) -> Vec<Value> {
    let (a, b, _) = BONES[bone];
    let mut previous = None;
    let mut angle = 0f32;
    let mut result = vec![];
    for (i, f) in frames.iter().enumerate() {
        let (p, q) = (f[a], f[b]);
        if p[2].min(q[2]) < MIN || (q[0] - p[0]).hypot(q[1] - p[1]) < 0.005 {
            continue;
        }
        let theta = (q[1] - p[1]).atan2(q[0] - p[0]);
        if let Some(last) = previous {
            let delta: f32 = theta - last;
            angle += delta.sin().atan2(delta.cos());
        }
        previous = Some(theta);
        result.push(json!({"time":i as f64*100./ms,"rotation":angle}));
    }
    result
}
impl Viewer {
    pub(super) fn show(&mut self, ui: &mut Ui, path: &Path, doc: &mut Document) -> Result<()> {
        if self.frames.is_empty() {
            ensure!(path.metadata()?.len() < 4_000_000, "姿态文件过大");
            let v: Value = serde_json::from_slice(&std::fs::read(path)?)?;
            self.ms = v["durationMs"].as_f64().context("缺少时长")?;
            ensure!(self.ms > 0. && self.ms <= 120000., "时长错误");
            let frames = arr(&v, "frames");
            ensure!(
                frames.len() == (self.ms / 100.).ceil() as usize,
                "姿态帧数错误"
            );
            self.frames = frames
                .iter()
                .map(|f| serde_json::from_value(f["points"].clone()))
                .collect::<serde_json::Result<_>>()?;
        }
        ui.add(egui::Slider::new(&mut self.index, 0..=self.frames.len() - 1).text("采样帧"));
        let f = &self.frames[self.index];
        let visible = f.iter().filter(|p| p[2] >= MIN).count();
        ui.label(format!(
            "{} ms · {} 个低置信点 {}",
            self.index * 100,
            17 - visible,
            if visible < 4 { "疑似丢帧" } else { "" }
        ));
        let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(180.), egui::Sense::hover());
        let painter = ui.painter_at(rect);
        let at = |p: [f32; 3]| rect.min + egui::vec2(p[0], p[1]) * 180.;
        for (i, (a, b, _)) in BONES.iter().copied().enumerate() {
            if f[a][2].min(f[b][2]) >= MIN {
                painter.line_segment(
                    [at(f[a]), at(f[b])],
                    (
                        2.,
                        if i == self.bone {
                            Color32::YELLOW
                        } else {
                            Color32::LIGHT_BLUE
                        },
                    ),
                );
            }
        }
        for p in f {
            if p[2] >= MIN {
                painter.circle_filled(at(*p), 2., Color32::WHITE);
            }
        }
        let Some(idx) = doc.selected() else {
            ui.weak("选中人物分件后可映射旋转");
            return Ok(());
        };
        ui.checkbox(&mut self.save_preset, "同时保存为可复用工程动作预设");
        if doc.objs().iter().any(|o| o["parentId"] == doc.object) {
            ui.collapsing("整套动作 · 自动匹配分件", |ui| -> Result<()> {
                if let Some(tracks) = self.rig.show(ui, doc, &self.frames, self.ms)? {
                    install(doc, idx, "全身姿态", self.ms, tracks, self.save_preset)?;
                }
                Ok(())
            })
            .body_returned
            .transpose()?;
        }
        ui.separator();
        ui.label("单部位映射");
        egui::ComboBox::from_id_salt("bone")
            .selected_text(BONES[self.bone].2)
            .show_ui(ui, |ui| {
                for (i, (_, _, s)) in BONES.iter().enumerate() {
                    ui.selectable_value(&mut self.bone, i, *s);
                }
            });
        let name = format!("姿态 · {}", BONES[self.bone].2);
        let target = st(&doc.objs()[idx], "name");
        if ui.button(format!("添加旋转关键帧 → {target}")).clicked()
            && crate::dialog::confirm(
                "添加姿态动作",
                format!(
                    "将{name}作为相对旋转添加到 {target}，从场景开头播放。请确认分件旋转中心。"
                ),
            )
        {
            let k = keys(&self.frames, self.bone, self.ms);
            ensure!(k.len() > 1, "可用关键点不足");
            install(
                doc,
                idx,
                &name,
                self.ms,
                vec![rig::track("_self", self.ms, k)],
                self.save_preset,
            )?;
        }
        Ok(())
    }
}
fn install(
    doc: &mut Document,
    idx: usize,
    name: &str,
    ms: f64,
    tracks: Vec<Value>,
    save: bool,
) -> Result<()> {
    let id = crate::editor::uid();
    let object_id = doc.object.clone();
    review::apply(doc, |doc| {
        ensure!(
            doc.selected() == Some(idx) && doc.object == object_id,
            "分件已变化"
        );
        let o = &mut doc.scene_mut()["setup"]["objects"][idx];
        ensure!(
            o["animations"].is_null() || o["animations"].is_object(),
            "动画数据不是映射表"
        );
        ensure!(
            o["initialAnimations"].is_null() || o["initialAnimations"].is_array(),
            "初始动作列表格式无效"
        );
        o["animations"][&id] = json!({"type":"track","origin":"user","fillMode":"forwards","id":id,"name":format!("{name} {}",&id[id.len()-6..]),"duration":ms,"loop":false,"tracks":tracks});
        crate::document::push(o, "initialAnimations", json!({"name":id,"start":0}));
        if save {
            let preset = crate::desktop::motion::preset(
                doc.objs(),
                &object_id,
                &doc.objs()[idx]["animations"][&id],
            )?;
            crate::document::push(&mut doc.p, "customPresetAnimations", preset);
        }
        Ok(())
    })
}
#[test]
fn wraps_and_skips_missing() {
    let mut f = [[[0.; 3]; 17]; 3];
    for i in [0, 2] {
        f[i][5] = [1., 0., 1.];
        f[i][7] = [0., if i == 0 { 0.01 } else { -0.01 }, 1.];
    }
    let k = keys(&f, 0, 300.);
    assert_eq!(k.len(), 2);
    assert!(k[1]["rotation"].as_f64().unwrap().abs() < 0.03);
}
#[test]
#[ignore = "AA_POSE_DIR with MoveNet model.onnx and media FFmpeg in PATH"]
fn real_pose_video() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let input = tmp.path().join("测试.mp4");
    std::fs::write(
        &input,
        include_bytes!("../../../engine/media/video-fixtures/opaque.mp4"),
    )?;
    let model = catalog()?
        .into_iter()
        .find(|m| m.adapter == "pose")
        .unwrap();
    let dir = PathBuf::from(std::env::var("AA_POSE_DIR")?);
    model.verify(&dir)?;
    let path = extract(&model, &dir, &input, &AtomicBool::new(false), &|_| {})?;
    let output: Value = serde_json::from_slice(&std::fs::read(path)?)?;
    assert!(!arr(&output, "frames").is_empty());
    for (i, f) in arr(&output, "frames").iter().enumerate() {
        assert_eq!(f["ms"], i * 100);
        assert_eq!(arr(f, "points").len(), 17);
    }
    Ok(())
}
