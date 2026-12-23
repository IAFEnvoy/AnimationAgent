//! One drag creates one non-destructive, parent-relative transform animation.
use crate::{
    document::Document,
    editor::{now, uid},
    render::Aff,
};
use egui::{Pos2, Vec2};
use serde_json::{Value, json};

#[derive(Clone, Copy)]
struct Sample {
    ms: f32,
    offset: Vec2,
}

struct Take {
    scene: Value,
    target: String,
    start: f64,
    origin: Pos2,
    size: Vec2,
    inverse: Aff,
    samples: Vec<Sample>,
    trail: Vec<Pos2>,
}

pub(super) struct Recorder {
    pub(super) armed: bool,
    take: Option<Take>,
    smoothing: f32,
    tolerance: f32,
    message: String,
}

impl Default for Recorder {
    fn default() -> Self {
        Self {
            armed: false,
            take: None,
            smoothing: 0.5,
            tolerance: 2.,
            message: String::new(),
        }
    }
}

// Measure deviation at the original timestamp, not distance to the line:
// a pause or speed change on a perfectly straight path still needs a key.
fn simplify(raw: &[Sample], smoothing: f32, tolerance: f32) -> Vec<Sample> {
    let mut points = raw.to_vec();
    for (i, w) in raw.windows(3).enumerate() {
        let [a, b, c] = [w[0], w[1], w[2]];
        points[i + 1].offset += (interpolate(a, c, b.ms) - b.offset) * (0.5 * smoothing);
    }
    if points.len() <= 2 {
        return points;
    }
    let last = points.len() - 1;
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[last] = true;
    let mut stack = vec![(0, last)];
    while let Some((lo, hi)) = stack.pop() {
        let mut worst = tolerance * tolerance;
        let mut split = None;
        for i in lo + 1..hi {
            let p = points[i];
            let error = (p.offset - interpolate(points[lo], points[hi], p.ms)).length_sq();
            if error > worst {
                worst = error;
                split = Some(i);
            }
        }
        if let Some(i) = split {
            keep[i] = true;
            stack.extend([(lo, i), (i, hi)]);
        }
    }
    points
        .into_iter()
        .zip(keep)
        .filter_map(|(p, k)| k.then_some(p))
        .collect()
}

fn interpolate(a: Sample, b: Sample, ms: f32) -> Vec2 {
    a.offset + (b.offset - a.offset) * ((ms - a.ms) / (b.ms - a.ms))
}

impl Recorder {
    pub(super) fn show(&mut self, ui: &mut egui::Ui, doc: &mut Document) {
        ui.label("动作录制 · 位移");
        ui.add(egui::Slider::new(&mut self.smoothing, 0.0..=1.0).text("平滑"));
        ui.add(egui::Slider::new(&mut self.tolerance, 0.1..=20.).text("简化误差 (px)"));
        if self.armed {
            if ui.button("取消录制 (Esc)").clicked() {
                self.cancel();
            }
            ui.label("在静止舞台拖动单个对象，松开生成动画（最多 60 秒）。");
        } else if ui
            .add_enabled(
                !doc.objs().is_empty(),
                egui::Button::new("● 录制下一次拖动"),
            )
            .clicked()
        {
            self.armed = true;
            self.message.clear();
        }
        if !self.message.is_empty() {
            ui.label(&self.message);
        }
    }

    pub(super) fn cancel(&mut self) {
        self.armed = false;
        self.take = None;
        self.message = "已取消录制".into();
    }

    pub(super) fn begin(
        &mut self,
        doc: &Document,
        time: f64,
        origin: Pos2,
        size: Vec2,
        parent: Aff,
    ) {
        self.take = Some(Take {
            scene: doc.scene()["id"].clone(),
            target: doc.object.clone(),
            start: time,
            origin,
            size,
            inverse: parent.inv(),
            samples: vec![Sample {
                ms: 0.,
                offset: Vec2::ZERO,
            }],
            trail: vec![origin],
        });
    }

    pub(super) fn active(&self) -> bool {
        self.take.is_some()
    }

    pub(super) fn update(&mut self, ui: &egui::Ui, paint: &egui::Painter, doc: &mut Document) {
        let Some(t) = self.take.as_mut() else { return };
        let (time, pos, down, released) = ui.input(|i| {
            (
                i.time,
                i.pointer.interact_pos(),
                i.pointer.primary_down(),
                i.pointer.primary_released(),
            )
        });
        if doc.object != t.target || doc.scene()["id"] != t.scene || (!down && !released) {
            self.cancel();
            return;
        }
        let ms = ((time - t.start) * 1000.).round().clamp(1., 60000.) as f32;
        let pos = pos.unwrap_or_else(|| *t.trail.last().unwrap());
        let d = (pos - t.origin) / t.size;
        let m = t.inverse;
        let offset = egui::vec2(m.0 * d.x + m.1 * d.y, m.3 * d.x + m.4 * d.y);
        if !offset.is_finite() {
            self.cancel();
            return;
        }
        let finish = released || ms >= 60000.;
        let last = t.samples.last().unwrap().ms;
        if ms - last >= 16. || finish {
            if last == ms {
                t.samples.pop();
                t.trail.pop();
            }
            t.samples.push(Sample { ms, offset });
            t.trail.push(pos);
        }
        if t.trail.len() > 1 {
            paint.add(egui::Shape::line(
                t.trail.clone(),
                egui::Stroke::new(2., super::MINT),
            ));
        }
        paint.circle_filled(pos, 4., super::MINT);
        if finish {
            let take = self.take.take().unwrap();
            self.armed = false;
            self.message = self.save(doc, &take.samples);
        } else {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        }
    }

    fn save(&self, doc: &mut Document, raw: &[Sample]) -> String {
        let Some(i) = doc.selected() else {
            return "对象已移除".into();
        };
        let points = simplify(raw, self.smoothing, self.tolerance);
        if points.len() < 2 || !points.iter().any(|p| p.offset.length_sq() > 0.0001) {
            return "未检测到有效位移".into();
        }
        let duration = points.last().unwrap().ms;
        let keys: Vec<_> = points
            .iter()
            .map(|p| json!({"time":p.ms/duration,"x":p.offset.x,"y":p.offset.y,"easing":"linear"}))
            .collect();
        let owner = &mut doc.scene_mut()["setup"]["objects"][i];
        let animations = &mut owner["animations"];
        if animations.is_null() {
            *animations = json!({});
        }
        let Some(map) = animations.as_object_mut() else {
            return "动画数据格式异常，未写入".into();
        };
        let name = (1..)
            .map(|n| format!("录制位移 {n}"))
            .find(|name| {
                !map.values()
                    .any(|a| a["name"].as_str() == Some(name.as_str()))
            })
            .unwrap();
        let id = uid();
        let stamp = now();
        map.insert(id.clone(),json!({"id":id,"type":"track","origin":"user","name":name,"createdAt":stamp,"updatedAt":stamp,"loop":false,"fillMode":"forwards",
            "tracks":[{"trackType":"transform","targetObjectId":"_self","duration":duration,"keyframes":keys}]}));
        format!(
            "{name} · {duration} ms · {} 个采样 → {} 帧。请在对象动画中编辑或启用。",
            raw.len(),
            points.len()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(ms: f32, x: f32) -> Sample {
        Sample {
            ms,
            offset: egui::vec2(x, 0.),
        }
    }

    #[test]
    fn removes_constant_speed_but_keeps_pauses_and_turns() {
        let line = [sample(0., 0.), sample(25., 5.), sample(100., 20.)];
        assert_eq!(simplify(&line, 1., 0.1).len(), 2);
        for mid in [0., 30.] {
            let path = [line[0], sample(25., mid), line[2]];
            assert_eq!(simplify(&path, 0., 1.).len(), 3);
        }
    }

    #[test]
    fn smoothing_respects_timing_and_endpoints() {
        let path = [sample(0., 0.), sample(25., 9.), sample(100., 20.)];
        let result = simplify(&path, 1., 0.1);
        assert_eq!(result[0].offset, path[0].offset);
        assert_eq!(result[1].offset.x, 7.);
        assert_eq!(result[1].ms, 25.);
        assert_eq!(result[2].offset, path[2].offset);
    }

    #[test]
    fn writes_relative_keys_without_replacing_existing_motion_or_setup() {
        let mut doc = Document::default();
        doc.object = "hero".into();
        doc.p = json!({"episodes":[{"scenes":[{"setup":{"objects":[{"id":"hero","x":80,"animations":{"old":{"name":"录制位移 1"}}}]}}]}]});
        let before = doc.p.clone();
        let r = Recorder::default();
        r.save(&mut doc, &[sample(0., 0.), sample(30., 0.)]);
        assert_eq!(doc.p, before);
        r.save(
            &mut doc,
            &[sample(0., 0.), sample(250., 40.), sample(1000., 10.)],
        );
        let o = &doc.objs()[0];
        assert_eq!(o["x"], 80);
        assert_eq!(o["animations"]["old"]["name"], "录制位移 1");
        let anim = o["animations"]
            .as_object()
            .unwrap()
            .values()
            .find(|a| a["name"] == "录制位移 2")
            .unwrap();
        let t = &anim["tracks"][0];
        assert_eq!(t["targetObjectId"], "_self");
        assert_eq!(t["duration"], 1000.);
        let keys = &t["keyframes"];
        assert_eq!(keys[0]["time"], 0.);
        assert_eq!(keys[1]["time"], 0.25);
        assert_eq!(keys[2]["time"], 1.);
        assert_eq!(keys[2]["x"], 10.);
    }
}
