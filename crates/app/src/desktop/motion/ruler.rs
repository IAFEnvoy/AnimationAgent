use super::*;
use crate::workbench::track_ms;
use egui::{self as e, Color32, Rect, Sense, Stroke, Ui, pos2, vec2};
use std::collections::BTreeSet;

#[derive(Clone, Default)]
pub(super) struct Ruler {
    pub track: usize,
    pub time: f32,
    pub keys: BTreeSet<(usize, usize)>,
    pub primary: Option<(usize, usize)>,
    pub excluded: BTreeSet<usize>,
    pub running: Option<f64>,
    drag: Option<(usize, usize)>,
}

impl Ruler {
    pub fn select(&mut self, track: usize, key: usize, additive: bool) {
        self.track = track;
        let id = (track, key);
        if additive && self.keys.remove(&id) {
            self.primary = self.keys.iter().next_back().copied();
        } else {
            if !additive {
                self.keys.clear();
            }
            self.keys.insert(id);
            self.primary = Some(id);
        }
        self.running = None;
    }
    pub fn clear_keys(&mut self) {
        self.keys.clear();
        self.primary = None;
        self.drag = None;
    }
    pub fn delete(&mut self, a: &mut V) -> usize {
        let mut count = 0;
        for &(track, key) in self.keys.iter().rev() {
            if let Some(keys) = a["tracks"]
                .get_mut(track)
                .and_then(|t| t.get_mut("keyframes"))
                .and_then(V::as_array_mut)
                && key < keys.len()
            {
                keys.remove(key);
                count += 1;
            }
        }
        self.clear_keys();
        count
    }
    pub fn remap_tracks(&mut self, mut f: impl FnMut(usize) -> Option<usize>) {
        self.track = f(self.track).unwrap_or(self.track.saturating_sub(1));
        self.keys = self
            .keys
            .iter()
            .filter_map(|&(t, k)| Some((f(t)?, k)))
            .collect();
        self.primary = self.primary.and_then(|(t, k)| Some((f(t)?, k)));
        self.excluded = self.excluded.iter().filter_map(|&t| f(t)).collect();
        self.drag = None;
    }
    pub fn step(&mut self, step: f32, end: f32) {
        self.running = None;
        self.time = (self.time + step).clamp(0., end);
    }
}

fn keyable(t: &V) -> bool {
    matches!(st(t, "trackType"), "transform" | "visibility")
}

#[derive(Clone, Copy)]
pub(super) enum Action {
    Copy,
    Paste,
    Insert,
    Delete,
    Undo,
    Redo,
    Back,
    Forward,
    Toggle,
}

fn shortcut(ui: &Ui, focused: bool) -> Option<Action> {
    if !focused || !ui.is_enabled() || ui.ctx().text_edit_focused() {
        return None;
    }
    use e::{Key::*, Modifiers as M};
    ui.input_mut(|i| {
        if i.events.contains(&e::Event::Copy) {
            i.events.retain(|e| *e != e::Event::Copy);
            return Some(Action::Copy);
        }
        if i.events.iter().any(|e| matches!(e, e::Event::Paste(_))) {
            i.events.retain(|e| !matches!(e, e::Event::Paste(_)));
            return Some(Action::Paste);
        }
        for (modifiers, key, action) in [
            (M::COMMAND.plus(M::SHIFT), Z, Action::Redo),
            (M::COMMAND, Z, Action::Undo),
            (M::COMMAND, C, Action::Copy),
            (M::COMMAND, V, Action::Paste),
            (M::NONE, Insert, Action::Insert),
            (M::NONE, Delete, Action::Delete),
            (M::NONE, ArrowLeft, Action::Back),
            (M::NONE, ArrowRight, Action::Forward),
            (M::NONE, Space, Action::Toggle),
        ] {
            if i.consume_key(modifiers, key) {
                return Some(action);
            }
        }
        None
    })
}

pub(super) fn key_action(
    ui: &Ui,
    a: &mut V,
    r: &mut Ruler,
    duration: f32,
    action: Action,
) -> &'static str {
    let clip = e::Id::unique("motion/key clipboard");
    let track = r.track;
    match action {
        Action::Copy => {
            if let Some((t, k)) = r.primary {
                let t = &a["tracks"][t];
                if let Some(k) = arr(t, "keyframes").get(k) {
                    ui.data_mut(|m| {
                        m.insert_temp(clip, (st(t, "trackType").to_owned(), k.clone()))
                    });
                    return "已复制主选帧";
                }
            }
            "请先选择一帧"
        }
        Action::Insert | Action::Paste => {
            let Some(t) = a["tracks"].get_mut(track).filter(|t| keyable(t)) else {
                return "请选择变换或透明度轨道";
            };
            if r.time > duration {
                return "播放头超出当前轨道时长";
            }
            let copy = if matches!(action, Action::Paste) {
                let Some((_, k)) = ui
                    .data(|m| m.get_temp::<(String, V)>(clip))
                    .filter(|(kind, _)| kind == st(t, "trackType"))
                else {
                    return "没有同类型的已复制关键帧";
                };
                Some(k)
            } else {
                None
            };
            if let Some(k) = insert_pose(t, r.time / duration, copy) {
                r.select(track, k, false);
                "已插入关键帧"
            } else {
                "此处已有关键帧；未覆盖"
            }
        }
        Action::Delete => {
            if r.delete(a) > 0 {
                "已批量删除选中的关键帧"
            } else {
                "未选中关键帧"
            }
        }
        _ => "",
    }
}

pub(super) fn duration(p: &V, objects: &[V], owner: &str, a: &V, index: usize) -> f32 {
    let t = &a["tracks"][index];
    track_ms(p, objects, owner, a, t)
}

pub(super) fn show(
    ui: &mut Ui,
    a: &mut V,
    r: &mut Ruler,
    lengths: &[f32],
    fps: f32,
) -> Option<Action> {
    let end = lengths.iter().copied().reduce(f32::max).unwrap_or(1000.);
    let frame = 1000. / fps;
    let now = ui.input(|i| i.time);
    if let Some(last) = r.running {
        r.time = (r.time + (1000. * (now - last).max(0.)) as f32).min(end);
        r.running = (r.time < end).then_some(now);
        if r.running.is_some() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f32(1. / fps));
        }
    }
    r.track = r.track.min(lengths.len().saturating_sub(1));
    r.time = r.time.min(end);
    let focus = ui.scope_id().with("ruler-focus");
    let focused = ui.memory(|m| m.has_focus(focus));
    if focused {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                focus,
                e::EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                },
            )
        });
    }
    let mut action = shortcut(ui, focused);
    ui.horizontal_wrapped(|ui| {
        if ui
            .small_button(if r.running.is_some() {
                "暂停"
            } else {
                "播放"
            })
            .clicked()
        {
            action = Some(Action::Toggle);
        }
        if ui.small_button("◀ 单帧").clicked() {
            action = Some(Action::Back);
        }
        if ui.small_button("单帧 ▶").clicked() {
            action = Some(Action::Forward);
        }
        if ui
            .add(
                e::DragValue::new(&mut r.time)
                    .range(0.0..=end)
                    .speed(frame)
                    .suffix(" ms")
                    .max_decimals(2),
            )
            .changed()
        {
            r.running = None;
        }
    });
    let height = 26. + lengths.len() as f32 * 25.;
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width().max(114.), height), Sense::hover());
    let head = (rect.width() * 0.34).clamp(46., 104.);
    let rail = Rect::from_min_max(rect.min + vec2(head, 0.), rect.max - vec2(8., 0.));
    let x = |ms: f32| rail.left() + (ms / end).clamp(0., 1.) * rail.width();
    let time = |px: f32, snap: bool| {
        let ms = ((px - rail.left()) / rail.width()).clamp(0., 1.) * end;
        if snap {
            ((ms / frame).round() * frame).min(end)
        } else {
            ms
        }
    };
    let snap = ui.input(|i| i.modifiers.shift);
    let additive = ui.input(|i| i.modifiers.command || i.modifiers.ctrl || i.modifiers.shift);
    let mut pointer_on_timeline = false;
    let paint = ui.painter_at(rect);
    paint.rect_filled(rect, 3., Color32::from_gray(25));
    let header = Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + 26.));
    let ruler = ui.interact(header, focus, Sense::click_and_drag());
    if (ruler.is_pointer_button_down_on() || ruler.clicked())
        && let Some(p) = ruler.interact_pointer_pos()
    {
        r.time = time(p.x, snap);
        r.running = None;
        pointer_on_timeline = true;
    }
    let ticks = ((rail.width() / 60.) as usize).clamp(1, 10);
    for tick in 0..=ticks {
        let ms = end * tick as f32 / ticks as f32;
        let px = x(ms);
        paint.vline(
            px,
            (rect.top() + 21.)..=rect.bottom(),
            Stroke::new(1., Color32::from_gray(52)),
        );
        paint.text(
            pos2(px, rect.top() + 2.),
            if tick == ticks {
                e::Align2::RIGHT_TOP
            } else {
                e::Align2::LEFT_TOP
            },
            format!("{ms:.0}"),
            e::FontId::monospace(10.),
            Color32::GRAY,
        );
    }
    for (j, &length) in lengths.iter().enumerate() {
        let y = rect.top() + 26. + j as f32 * 25.;
        let t = &mut a["tracks"][j];
        let row = Rect::from_min_max(pos2(rail.left(), y), pos2(rail.right(), y + 25.));
        let label = Rect::from_min_size(pos2(rect.left() + 19., y), vec2(head - 20., 25.));
        let mask = ui
            .interact(
                Rect::from_min_size(pos2(rect.left(), y), vec2(18., 25.)),
                focus.with((j, "mask")),
                Sense::click(),
            )
            .on_hover_text("选择此轨道是否参与画布预览（不修改工程）");
        if mask.clicked() && !r.excluded.remove(&j) {
            r.excluded.insert(j);
        }
        paint.text(
            mask.rect.center(),
            e::Align2::CENTER_CENTER,
            if r.excluded.contains(&j) {
                "○"
            } else {
                "●"
            },
            e::FontId::proportional(12.),
            Color32::LIGHT_GREEN,
        );
        let select = ui
            .interact(label, focus.with((j, "label")), Sense::click())
            .on_hover_text("选择编辑轨道");
        if select.clicked() {
            r.track = j;
            pointer_on_timeline = true;
        }
        let kind = match st(t, "trackType") {
            "transform" => "变换",
            "visibility" => "透明",
            "frame_sequence" => "序列",
            "effect" => "特效",
            _ => "?",
        };
        paint.with_clip_rect(label).text(
            label.left_center(),
            e::Align2::LEFT_CENTER,
            format!("{} {kind}", j + 1),
            e::FontId::proportional(12.),
            if r.track == j {
                Color32::WHITE
            } else {
                Color32::GRAY
            },
        );
        let strip = ui.interact(row, focus.with((j, "row")), Sense::click());
        if strip.clicked()
            && let Some(p) = strip.interact_pointer_pos()
        {
            r.time = time(p.x, snap);
            r.running = None;
            r.track = j;
            r.clear_keys();
            pointer_on_timeline = true;
        }
        let mid = row.center().y;
        paint.hline(
            rail.left()..=x(length),
            mid,
            Stroke::new(
                2.,
                if t["aaMuted"] == true || r.excluded.contains(&j) {
                    Color32::DARK_GRAY
                } else {
                    Color32::from_rgb(49, 114, 110)
                },
            ),
        );
        let keys = arr(t, "keyframes");
        let mut moved = None;
        for (k, key) in keys.iter().enumerate() {
            let ms = n(key, "time", 0.) * length;
            let p = pos2(x(ms), mid);
            let marker = ui.interact(
                Rect::from_center_size(p, vec2(13., 22.)).intersect(rect),
                focus.with((j, k)),
                Sense::click_and_drag(),
            );
            if marker.clicked() || marker.drag_started() {
                r.select(j, k, additive && marker.clicked());
                r.time = ms;
                pointer_on_timeline = true;
                if marker.drag_started() {
                    r.drag = Some((j, k));
                }
            }
            if r.drag == Some((j, k))
                && marker.dragged()
                && let Some(pos) = marker.interact_pointer_pos()
            {
                let min = if k == 0 {
                    0.
                } else {
                    n(&keys[k - 1], "time", 0.) + 0.0002
                };
                let max = if k + 1 == keys.len() {
                    1.
                } else {
                    n(&keys[k + 1], "time", 1.) - 0.0002
                };
                if min <= max {
                    let u = (time(pos.x, snap) / length).clamp(min, max);
                    moved = Some((k, u));
                    r.time = u * length;
                }
            }
            paint.circle_filled(
                p,
                if r.primary == Some((j, k)) { 6. } else { 4.5 },
                if r.keys.contains(&(j, k)) {
                    Color32::WHITE
                } else {
                    Color32::from_rgb(72, 191, 174)
                },
            );
        }
        if let Some((k, u)) = moved {
            t["keyframes"][k]["time"] = json!(u);
        }
    }
    paint.vline(x(r.time), rect.y_range(), Stroke::new(1.5, Color32::YELLOW));
    if pointer_on_timeline {
        ruler.request_focus();
    }
    if !ui.input(|i| i.pointer.primary_down()) {
        r.drag = None;
    }
    match action {
        Some(Action::Toggle) => {
            if r.running.take().is_none() {
                if r.time >= end {
                    r.time = 0.;
                }
                r.running = Some(now);
                ui.ctx().request_repaint();
            }
            None
        }
        Some(Action::Back) => {
            r.step(-frame, end);
            None
        }
        Some(Action::Forward) => {
            r.step(frame, end);
            None
        }
        _ => action,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_shortcut_consumes_only_when_ruler_has_focus() {
        let ctx = e::Context::default();
        for focused in [false, true] {
            let input = e::RawInput {
                events: vec![e::Event::Key {
                    key: e::Key::Delete,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: e::Modifiers::NONE,
                }],
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                assert_eq!(
                    matches!(shortcut(ui, focused), Some(Action::Delete)),
                    focused
                );
                assert_eq!(ui.input(|i| i.key_pressed(e::Key::Delete)), !focused);
            })
            .drop_without_applying_deltas();
        }
    }
}
