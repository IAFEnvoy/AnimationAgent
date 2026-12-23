use super::*;

const MARKS: &str = "aaTimelineMarkersMs";
pub(super) fn markers(scene: &V, total: f32) -> impl Iterator<Item = f32> + '_ {
    arr(scene, MARKS)
        .iter()
        .filter_map(|v| v.as_f64().map(|x| x as f32))
        .filter(move |t| (0.0..=total).contains(t))
}

fn toggle(scene: &mut V, ms: f32) {
    let mut list = arr(scene, MARKS).to_vec();
    if let Some(i) = list
        .iter()
        .position(|v| v.as_f64().is_some_and(|t| (t as f32 - ms).abs() < 0.5))
    {
        list.remove(i);
    } else {
        list.push(json!(ms));
        list.sort_by(|a, b| {
            a.as_f64()
                .partial_cmp(&b.as_f64())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }
    scene[MARKS] = V::Array(list);
}

#[derive(Clone, Copy)]
enum Edit {
    Mirror,
    Move,
    Copy,
    Delete,
}
fn time(k: &V) -> f32 {
    n(k, "time", 0.)
}
fn batch(keys: &[V], [lo, hi, delta]: [i32; 3], op: Edit) -> Option<Vec<V>> {
    let (lo, hi, delta) = (lo as f32 / 100., hi as f32 / 100., delta as f32 / 100.);
    let (mut selected, mut rest): (Vec<_>, Vec<_>) = keys
        .iter()
        .cloned()
        .partition(|k| (lo..=hi).contains(&time(k)));
    if selected.is_empty() {
        return None;
    }
    match op {
        Edit::Delete => return (!rest.is_empty()).then_some(rest),
        Edit::Mirror => {
            if selected.len() < 2 {
                return None;
            }
            selected.sort_by(|a, b| time(a).total_cmp(&time(b)));
            let first = time(&selected[0]);
            let last = time(selected.last()?);
            for k in &mut selected {
                k["time"] = json!(first + (last - time(k)));
            }
        }
        Edit::Move | Edit::Copy => {
            if delta == 0. {
                return None;
            }
            if matches!(op, Edit::Copy) {
                rest.extend_from_slice(&selected);
            }
            for k in &mut selected {
                let t = time(k) + delta;
                if !(-0.000001..=1.000001).contains(&t) {
                    return None;
                }
                k["time"] = json!(t.clamp(0., 1.));
            }
        }
    }
    rest.extend(selected);
    rest.sort_by(|a, b| time(a).total_cmp(&time(b)));
    (!rest.windows(2).any(|p| time(&p[1]) - time(&p[0]) < 0.0001)).then_some(rest)
}

pub(super) fn controls(ui: &mut Ui, studio: &mut Studio) {
    ui.menu_button("标记点", |ui| {
        let total = length(studio.doc.scene());
        let now = studio.time.clamp(0., total);
        if ui.button("在播放头添加 / 移除").clicked() {
            studio.stop();
            toggle(studio.doc.scene_mut(), now);
            ui.close();
            return;
        }
        let mut jump = None;
        let mut remove = None;
        e::ScrollArea::vertical().max_height(240.).show(ui, |ui| {
            for ms in markers(studio.doc.scene(), total) {
                ui.horizontal(|ui| {
                    if ui.button(format!("跳转 · {:.3} s", ms / 1000.)).clicked() {
                        jump = Some(ms);
                    }
                    if ui.small_button("删除").clicked() {
                        remove = Some(ms);
                    }
                });
            }
        });
        if let Some(t) = jump {
            studio.stop();
            studio.setup = false;
            studio.time = t;
            ui.close();
        }
        if let Some(t) = remove {
            studio.stop();
            toggle(studio.doc.scene_mut(), t);
        }
    });
    ui.menu_button("关键帧", |ui| key_menu(ui, studio));
}

fn key_menu(ui: &mut Ui, studio: &mut Studio) {
    let Some(owner) = studio.doc.selected() else {
        ui.label("请先选择动画对象");
        return;
    };
    let Some(anims) = studio.doc.objs()[owner]["animations"].as_object() else {
        ui.label("对象没有动画");
        return;
    };
    let id = ui.scope_id().with("batch-interval");
    let mut range = ui
        .data(|d| d.get_temp::<[i32; 3]>(id))
        .unwrap_or([0, 100, 10]);
    ui.label("按轨道时长选取（含两端）");
    ui.add(e::Slider::new(&mut range[0], 0..=100).text("起点 %"));
    ui.add(e::Slider::new(&mut range[1], 0..=100).text("终点 %"));
    ui.add(e::Slider::new(&mut range[2], -100..=100).text("偏移 %"));
    ui.data_mut(|d| d.insert_temp(id, range));
    ui.label("越界、时间重叠或删空轨道时禁用");
    let mut change = None;
    let mut found = false;
    for (name, anim) in anims {
        for (i, track) in arr(anim, "tracks").iter().enumerate() {
            let keys = arr(track, "keyframes");
            if keys.is_empty() {
                continue;
            }
            found = true;
            let count = keys
                .iter()
                .filter(|k| (range[0] as f32 / 100.0..=range[1] as f32 / 100.0).contains(&time(k)))
                .count();
            ui.menu_button(
                format!(
                    "{name} · #{} {} · {count}/{}",
                    i + 1,
                    st(track, "trackType"),
                    keys.len()
                ),
                |ui| {
                    ui.label("反转仅镜像首尾之间的时间，保留每帧属性");
                    for (label, op) in [
                        ("反转时间", Edit::Mirror),
                        ("平移", Edit::Move),
                        ("复制并平移", Edit::Copy),
                        ("删除选中帧", Edit::Delete),
                    ] {
                        let result = batch(keys, range, op);
                        if ui
                            .add_enabled(result.is_some(), e::Button::new(label))
                            .clicked()
                        {
                            change = result.map(|v| (name.clone(), i, v));
                            ui.close();
                        }
                    }
                },
            );
        }
    }
    if !found {
        ui.label("对象没有关键帧轨道");
    }
    if let Some((name, i, v)) = change {
        studio.stop();
        studio.doc.scene_mut()["setup"]["objects"][owner]["animations"][&name]["tracks"][i]["keyframes"] =
            V::Array(v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mirror_preserves_outside_and_payload() {
        let keys = json!([{"time":0},{"time":0.25,"x":1},{"time":0.375,"x":2},{"time":0.75,"x":3},{"time":1}]);
        let out = batch(keys.as_array().unwrap(), [25, 75, 0], Edit::Mirror).unwrap();
        assert_eq!(out[0], keys[0]);
        assert_eq!(out[4], keys[4]);
        assert_eq!(out[1]["x"], 3);
        assert_eq!(time(&out[2]), 0.625);
        assert_eq!(out[3]["x"], 1);
    }
    #[test]
    fn edits_reject_conflicts_and_keep_originals_on_copy() {
        let v = json!([{"time":0},{"time":0.5}]);
        let k = v.as_array().unwrap();
        assert!(batch(k, [0, 0, 50], Edit::Move).is_none());
        assert!(batch(k, [0, 100, -10], Edit::Copy).is_none());
        assert!(batch(k, [0, 100, 0], Edit::Delete).is_none());
        let out = batch(k, [0, 100, 25], Edit::Copy).unwrap();
        assert_eq!(
            out.iter().map(time).collect::<Vec<_>>(),
            [0., 0.25, 0.5, 0.75]
        );
    }
    #[test]
    fn scene_markers_sorted_filtered_and_removable() {
        let mut scene = json!({});
        toggle(&mut scene, 500.);
        toggle(&mut scene, 100.);
        assert_eq!(markers(&scene, 300.).collect::<Vec<_>>(), [100.]);
        toggle(&mut scene, 100.1);
        assert_eq!(markers(&scene, 500.).collect::<Vec<_>>(), [500.]);
    }
}
