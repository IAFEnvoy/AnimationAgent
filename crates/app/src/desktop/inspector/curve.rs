use super::{V, check, json, num};
use egui::{Color32, Rect, Sense, Ui, pos2, vec2};

fn set(key: &mut V, [x, y, u, v]: [f32; 4]) {
    key["aaCurve"] = json!([[0, 0], [x.clamp(0., 1.), y], [u.clamp(0., 1.), v], [1, 1]]);
}

pub(crate) fn editor(ui: &mut Ui, key: &mut V) {
    let title = if key["aaHold"] == true {
        "到下一帧 · 保持"
    } else if key["aaCurve"].is_array() {
        "到下一帧 · 贝塞尔曲线"
    } else {
        "到下一帧 · 缓动"
    };
    egui::CollapsingHeader::new(title)
        .id_salt("segment-curve")
        .show(ui, |ui| {
            check(ui, key, "aaHold", "保持到下一帧", false);
            if key["aaHold"] == true {
                return;
            }
            ui.weak("曲线叠加在轨道缓动之后；横轴为进度，纵轴为插值。按住并拖动控制点。");
            ui.horizontal_wrapped(|ui| {
                for (name, points) in [
                    ("线性", [0.33, 0.33, 0.67, 0.67]),
                    ("缓入", [0.42, 0., 1., 1.]),
                    ("缓出", [0., 0., 0.58, 1.]),
                    ("缓入缓出", [0.42, 0., 0.58, 1.]),
                    ("蓄力", [0.5, -0.45, 0.85, 0.4]),
                    ("回弹", [0.15, 0.6, 0.5, 1.45]),
                    ("蓄力回弹", [0.68, -0.45, 0.32, 1.45]),
                ] {
                    if ui.small_button(name).clicked() {
                        set(key, points);
                    }
                }
                if ui.small_button("移除曲线").clicked()
                    && let Some(fields) = key.as_object_mut()
                {
                    fields.remove("aaCurve");
                }
            });
            reuse(ui, key);
            if !key["aaCurve"].is_array() {
                num(ui, key, "aaEase", "补间加速度", 0., -100., 100., 1.);
                return;
            }
            let mut points = controls(key).unwrap_or([0.33, 0.33, 0.67, 0.67]);
            let old = points;
            if ui
                .small_button("时间反转")
                .on_hover_text("对调前后缓动，保持起点和终点不变")
                .clicked()
            {
                let [x, y, u, v] = points;
                points = [1. - u, 1. - v, 1. - x, 1. - y];
            }
            let (outer, _) =
                ui.allocate_exact_size(vec2(ui.available_width().max(40.), 148.), Sense::hover());
            let rect = outer.shrink(10.);
            let at = |x: f32, y: f32| {
                pos2(
                    rect.left() + x * rect.width(),
                    rect.bottom() - (y + 0.5) * rect.height() / 2.,
                )
            };
            let painter = ui.painter_at(outer);
            let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
            for i in 0..=4 {
                let t = i as f32 / 4.;
                painter.line_segment([at(0., t), at(1., t)], stroke);
                painter.line_segment([at(t, 0.), at(t, 1.)], stroke);
            }
            let start = at(0., 0.);
            let end = at(1., 1.);
            for (index, color, anchor) in [(0, Color32::LIGHT_BLUE, start), (2, Color32::GOLD, end)]
            {
                let handle = at(points[index], points[index + 1]);
                let drag = ui.interact(
                    Rect::from_center_size(handle, vec2(18., 18.)),
                    ui.make_persistent_id(("handle", index)),
                    Sense::drag(),
                );
                if drag.dragged()
                    && let Some(p) = drag.interact_pointer_pos()
                {
                    points[index] = ((p.x - rect.left()) / rect.width()).clamp(0., 1.);
                    points[index + 1] =
                        (2. * (rect.bottom() - p.y) / rect.height() - 0.5).clamp(-0.5, 1.5);
                }
                let handle = at(points[index], points[index + 1]);
                painter.line_segment([anchor, handle], (1., color));
                painter.circle_filled(handle, 5., color);
                ui.horizontal_wrapped(|ui| {
                    for axis in 0..2 {
                        ui.add(
                            egui::DragValue::new(&mut points[index + axis])
                                .speed(0.01)
                                .prefix(["X1 ", "Y1 ", "X2 ", "Y2 "][index + axis])
                                .range(if axis == 0 { 0.0..=1.0 } else { -0.5..=1.5 })
                                .clamp_existing_to_range(false),
                        );
                    }
                });
            }
            let [x, y, u, v] = points;
            let line = (0..=64)
                .map(|i| {
                    let t = i as f32 / 64.;
                    let r = 1. - t;
                    let axis = |a: f32, b: f32| 3. * r * r * t * a + 3. * r * t * t * b + t * t * t;
                    at(axis(x, u), axis(y, v))
                })
                .collect();
            painter.add(egui::Shape::line(line, (2., ui.visuals().text_color())));
            if points != old {
                set(key, points);
            }
        });
}

#[test]
fn curve_is_sampled_on_outgoing_segment() {
    let mut t = json!({"trackType":"transform","keyframes":[{"time":0,"x":0},{"time":1,"x":100}]});
    set(&mut t["keyframes"][0], [-1., 0., 2., 0.]);
    let mut pose = json!({});
    crate::timeline::sample_track(&mut pose, &t, 0.5);
    assert!((pose["x"].as_f64().unwrap() - 12.5).abs() < 0.01);
}

fn controls(key: &V) -> Option<[f32; 4]> {
    let curve = key["aaCurve"].as_array()?;
    if curve.len() != 4 {
        return None;
    }
    let points = [
        curve[1][0].as_f64()? as f32,
        curve[1][1].as_f64()? as f32,
        curve[2][0].as_f64()? as f32,
        curve[2][1].as_f64()? as f32,
    ];
    points.iter().all(|x| x.is_finite()).then_some(points)
}

#[derive(Clone, Default)]
struct Curves {
    clipboard: Option<[f32; 4]>,
    saved: std::collections::BTreeMap<String, [f32; 4]>,
    name: String,
    error: String,
}

impl Curves {
    fn path() -> anyhow::Result<std::path::PathBuf> {
        let base = std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("HOME"))
            .ok_or_else(|| anyhow::anyhow!("用户目录不可用"))?;
        Ok(std::path::PathBuf::from(base).join("AnimationAgent/curves.json"))
    }
    fn load(path: &std::path::Path) -> anyhow::Result<Self> {
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        anyhow::ensure!(path.metadata()?.len() <= 1024 * 1024, "曲线库过大");
        let saved = serde_json::from_slice(&std::fs::read(path)?)?;
        Ok(Self {
            saved,
            ..Default::default()
        })
    }
    fn save(&self, path: &std::path::Path) -> anyhow::Result<()> {
        let dir = path.parent().ok_or_else(|| anyhow::anyhow!("无效目录"))?;
        std::fs::create_dir_all(dir)?;
        let mut f = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&mut f, &self.saved)?;
        anyhow::ensure!(f.as_file().metadata()?.len() <= 1024 * 1024, "曲线库过大");
        f.persist(path)?;
        Ok(())
    }
}

#[test]
fn curve_shelf_roundtrip_keeps_clipboard_private() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("curves.json");
    let mut shelf = Curves::load(&path)?;
    shelf.clipboard = Some([0.; 4]);
    shelf.saved.insert("跳跃".into(), [0.2, 0.4, 0.6, 1.2]);
    shelf.save(&path)?;
    let reopened = Curves::load(&path)?;
    assert_eq!(reopened.saved, shelf.saved);
    assert!(reopened.clipboard.is_none());
    Ok(())
}

fn reuse(ui: &mut Ui, key: &mut V) {
    let id = egui::Id::unique("motion-curve-shelf");
    let mut shelf = ui
        .data_mut(|d| d.remove_temp::<Curves>(id))
        .unwrap_or_else(|| {
            Curves::path()
                .and_then(|p| Curves::load(&p))
                .unwrap_or_else(|e| Curves {
                    error: e.to_string(),
                    ..Default::default()
                })
        });
    ui.horizontal_wrapped(|ui| {
        let current = controls(key);
        if ui
            .add_enabled(current.is_some(), egui::Button::new("复制曲线"))
            .clicked()
        {
            shelf.clipboard = current;
        }
        if ui
            .add_enabled(shelf.clipboard.is_some(), egui::Button::new("粘贴曲线"))
            .clicked()
            && let Some(points) = shelf.clipboard
        {
            set(key, points);
        }
    });
    let count = shelf.saved.len();
    ui.collapsing("我的曲线", |ui| {
        if !shelf.error.is_empty() {
            ui.label(format!("无法读写收藏：{}", shelf.error));
            if ui.button("重新加载").clicked() {
                shelf = Curves::path()
                    .and_then(|p| Curves::load(&p))
                    .unwrap_or_else(|e| Curves {
                        error: e.to_string(),
                        ..Default::default()
                    });
            }
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut shelf.name)
                    .hint_text("曲线名称")
                    .desired_width(108.)
                    .char_limit(32),
            );
            let name = shelf.name.trim();
            let current = controls(key);
            if ui
                .add_enabled(
                    !name.is_empty() && current.is_some() && !shelf.saved.contains_key(name),
                    egui::Button::new("收藏"),
                )
                .on_hover_text("请使用未占用的名称")
                .clicked()
                && let Some(points) = current
            {
                shelf.saved.insert(name.to_owned(), points);
                shelf.name.clear();
            }
        });
        shelf.saved.retain(|name, points| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .small_button(name.as_str())
                    .on_hover_text("应用到当前段")
                    .clicked()
                {
                    set(key, *points);
                }
                !ui.small_button("移除收藏").clicked()
            })
            .inner
        });
    });
    if shelf.error.is_empty()
        && count != shelf.saved.len()
        && let Err(e) = Curves::path().and_then(|p| shelf.save(&p))
    {
        shelf.error = e.to_string();
    }
    ui.data_mut(|d| d.insert_temp(id, shelf));
}

#[test]
fn copying_curve_does_not_copy_pose_or_change_source() {
    let src = json!({"time":0,"x":10,"aaCurve":[[0,0],[0.25,-0.25],[0.75,1.25],[1,1]]});
    let mut dst = json!({"time":0.5,"x":42,"out":{"x":50}});
    set(&mut dst, controls(&src).unwrap());
    assert_eq!(dst["aaCurve"], src["aaCurve"]);
    assert_eq!(dst["x"], 42);
    assert_eq!(dst["time"], 0.5);
    assert_eq!(dst["out"]["x"], 50);
    assert!(controls(&json!({"aaCurve":[]})).is_none());
}
