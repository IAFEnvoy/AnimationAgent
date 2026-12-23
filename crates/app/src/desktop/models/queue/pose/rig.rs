use super::*;
use crate::timeline::{n, within};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct Rig {
    root: String,
    targets: [String; BONES.len()],
}
fn matches_part(name: &str, bone: usize) -> bool {
    let aliases: [&[&str]; BONES.len()] = [
        &["左上臂", "左大臂", "左臂", "leftupperarm", "upperarml"],
        &[
            "左前臂",
            "左小臂",
            "leftforearm",
            "leftlowerarm",
            "forearml",
        ],
        &["右上臂", "右大臂", "右臂", "rightupperarm", "upperarmr"],
        &[
            "右前臂",
            "右小臂",
            "rightforearm",
            "rightlowerarm",
            "forearmr",
        ],
        &["左大腿", "左上腿", "leftthigh", "leftupperleg", "thighl"],
        &["左小腿", "左下腿", "leftshin", "leftlowerleg", "calfl"],
        &["右大腿", "右上腿", "rightthigh", "rightupperleg", "thighr"],
        &["右小腿", "右下腿", "rightshin", "rightlowerleg", "calfr"],
        &[
            "肩线",
            "上身",
            "上半身",
            "躯干",
            "身体",
            "胸部",
            "torso",
            "body",
            "chest",
        ],
        &["胯线", "骨盆", "胯部", "hips", "pelvis"],
        &["头", "头部", "脑袋", "head"],
    ];
    let simple: String = name
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect::<String>()
        .to_lowercase();
    aliases[bone].contains(&simple.as_str())
}
fn suggest(parts: &[&Value]) -> [String; BONES.len()] {
    std::array::from_fn(|i| {
        let mut found = parts
            .iter()
            .filter(|o| ["alias", "name"].iter().any(|k| matches_part(st(o, k), i)));
        match (found.next(), found.next()) {
            (Some(o), None) => st(o, "id").into(),
            _ => String::new(),
        }
    })
}
pub(super) fn track(target: &str, ms: f64, k: Vec<Value>) -> Value {
    json!({"id":crate::editor::uid(),"targetObjectId":target,"trackType":"transform","duration":ms,"keyframes":k})
}
// World angular displacement, held across occlusions. Never infer motion before first sighting.
fn angles(frames: &[Frame], bone: usize) -> Result<Vec<f32>> {
    let k = keys(frames, bone, frames.len() as f64 * 100.);
    ensure!(k.len() > 1, "{} 有效采样不足，请跳过该部位", BONES[bone].2);
    let mut out = vec![0.; frames.len()];
    let mut start = 0;
    let mut angle = 0.;
    for v in k {
        let end = (v["time"].as_f64().unwrap() * frames.len() as f64).round() as usize;
        out[start..end].fill(angle);
        start = end;
        angle = v["rotation"].as_f64().unwrap() as f32;
    }
    out[start..].fill(angle);
    Ok(out)
}
impl Rig {
    fn build(&self, objects: &[Value], frames: &[Frame], ms: f64) -> Result<Vec<Value>> {
        let lookup: HashMap<_, _> = objects.iter().map(|o| (st(o, "id"), o)).collect();
        ensure!(lookup.len() == objects.len(), "场景存在重复 ID");
        let mut world = HashMap::new();
        for (i, id) in self
            .targets
            .iter()
            .enumerate()
            .filter(|(_, id)| !id.is_empty())
        {
            ensure!(
                id != &self.root
                    && lookup
                        .get(id.as_str())
                        .is_some_and(|o| within(objects, o, &self.root)),
                "目标不属于当前人物"
            );
            ensure!(
                world.insert(id.as_str(), angles(frames, i)?).is_none(),
                "同一分件不能绑定两个部位"
            );
        }
        ensure!(!world.is_empty(), "请至少匹配一个分件");
        let mut tracks = vec![];
        for id in self.targets.iter().filter(|id| !id.is_empty()) {
            let mut parent = st(lookup[id.as_str()], "parentId");
            let mut seen = HashSet::new();
            let mut inherited = None;
            let mut sign = 1.;
            while !parent.is_empty() {
                ensure!(seen.insert(parent), "分件层级循环");
                let o = lookup.get(parent).context("分件父节点缺失")?;
                if inherited.is_none() {
                    inherited = world.get(parent);
                }
                let scale = n(o, "scaleX", 1.) * n(o, "scaleY", 1.);
                ensure!(scale != 0., "父节点缩放为零");
                sign *= scale.signum() * if o["flipX"] == true { -1. } else { 1. };
                parent = st(o, "parentId");
            }
            let k = world[id.as_str()]
                .iter()
                .enumerate()
                .map(|(i, angle)| {
                    let local = sign * (angle - inherited.map_or(0., |a| a[i]));
                    json!({"time":i as f64*100./ms,"rotation":local})
                })
                .collect();
            tracks.push(track(id, ms, k));
        }
        Ok(tracks)
    }
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        doc: &Document,
        frames: &[Frame],
        ms: f64,
    ) -> Result<Option<Vec<Value>>> {
        let objects = doc.objs();
        let parts: Vec<_> = objects
            .iter()
            .filter(|o| o["id"] != doc.object && within(objects, o, &doc.object))
            .collect();
        if self.root != doc.object || ui.button("重新自动匹配").clicked() {
            self.root = doc.object.clone();
            self.targets = suggest(&parts);
        }
        ui.weak("按名称和别名匹配。请核对左右、关节轴心和父子层级；不确定的部位可跳过。头部由双眼连线估算。");
        let labels: Vec<_> = parts
            .iter()
            .enumerate()
            .map(|(i, o)| format!("{} · {}", i + 1, st(o, "name")))
            .collect();
        for (i, id) in self.targets.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.add_sized([52., 20.], egui::Label::new(BONES[i].2));
                let label = parts
                    .iter()
                    .position(|o| o["id"] == *id)
                    .map_or("跳过", |j| labels[j].as_str());
                egui::ComboBox::from_id_salt(("pose-bind", i))
                    .width(ui.available_width().min(220.))
                    .truncate()
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(id, String::new(), "跳过");
                        for (o, label) in parts.iter().zip(&labels) {
                            ui.selectable_value(id, st(o, "id").to_owned(), label)
                                .on_hover_text(st(o, "id"));
                        }
                    });
            });
        }
        let count = self.targets.iter().filter(|s| !s.is_empty()).count();
        if ui
            .add_enabled(
                count > 0,
                egui::Button::new(format!("生成整套动作 · {count} 条轨道")),
            )
            .clicked()
        {
            let tracks = self.build(objects, frames, ms)?;
            if crate::dialog::confirm(
                "添加整套动作",
                format!(
                    "向 {} 添加 {count} 条相对旋转轨道，时长 {:.1} 秒。从场景起点播放，与已有动作叠加，不改变场景长度。",
                    st(&objects[doc.selected().context("请选中人物")?], "name"),
                    ms / 1000.
                ),
            ) {
                return Ok(Some(tracks));
            }
        }
        Ok(None)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn samples() -> Vec<Frame> {
        let mut f = vec![[[0.; 3]; 17]; 3];
        for (i, x) in f.iter_mut().enumerate() {
            x[5] = [0., 0., 1.];
            x[7] = if i == 0 { [0.5, 0., 1.] } else { [0., 0.5, 1.] };
            x[9] = if i == 0 { [1., 0., 1.] } else { [0., 1., 1.] };
        }
        f[1][9][2] = 0.;
        f
    }
    #[test]
    fn nested_pose_install_preset_and_undo() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("pose.aaproj");
        crate::editor::create(&path)?;
        let mut doc = Document::open(&path)?;
        doc.scene_mut()["setup"]["objects"] = json!([{"id":"hero","type":"composite","flipX":true},{"id":"arm","parentId":"hero","name":"左大臂"},{"id":"joint","parentId":"arm","name":"joint"},{"id":"fore","parentId":"joint","name":"左小臂"}]);
        doc.object = "hero".into();
        doc.save()?;
        let original = doc.p.clone();
        let rig = Rig {
            root: "hero".into(),
            targets: suggest(&doc.objs()[1..].iter().collect::<Vec<_>>()),
        };
        let tracks = rig.build(doc.objs(), &samples(), 300.)?;
        assert_eq!(tracks.len(), 2);
        let angle = |j: usize, i: usize| tracks[j]["keyframes"][i]["rotation"].as_f64().unwrap();
        assert!((angle(0, 2) + std::f64::consts::FRAC_PI_2).abs() < 0.001);
        assert!((angle(0, 1) + angle(1, 1)).abs() < 0.001);
        assert!(angle(1, 2).abs() < 0.001);
        install(&mut doc, 0, "全身姿态", 300., tracks, true)?;
        let saved = Document::open(&path)?;
        let id = st(&saved.objs()[0]["initialAnimations"][0], "name");
        assert_eq!(arr(&saved.objs()[0]["animations"][id], "tracks").len(), 2);
        assert_eq!(arr(&saved.p, "customPresetAnimations").len(), 1);
        doc.history(false)?;
        assert_eq!(original, doc.p);
        Ok(())
    }
    #[test]
    fn ambiguous_duplicate_and_foreign_targets() {
        let parts = json!([{"id":"hero"},{"id":"a","name":"左上臂","parentId":"hero"},{"id":"b","alias":"Left_Upper_Arm","parentId":"hero"},{"id":"other"}]);
        let mut rig = Rig {
            root: "hero".into(),
            targets: suggest(&[&parts[1], &parts[2]]),
        };
        assert!(rig.targets[0].is_empty());
        let objects = parts.as_array().unwrap();
        rig.targets[0] = "other".into();
        assert!(rig.build(objects, &samples(), 300.).is_err());
        rig.targets[0] = "a".into();
        rig.targets[1] = "a".into();
        assert!(rig.build(objects, &samples(), 300.).is_err());
    }
}
