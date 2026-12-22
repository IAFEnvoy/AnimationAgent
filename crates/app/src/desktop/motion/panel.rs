use super::{
    draft::{Draft, duplicate, starts_mut, unique_name},
    presets,
    ruler::{self, Action, Ruler},
    tracks::edit_track,
    *,
};
use crate::{
    document::Document,
    inspector::{check, choice, num, text},
    workbench::{MotionPreview, PathEditor, exact_key, track_ms, translate_key},
};
use egui::{self as e, Ui};

#[derive(Clone)]
enum Pending {
    Map {
        preset: V,
        overrides: HashMap<String, String>,
    },
    Linked(expression::Link, V),
    SavePreset(V),
}
#[derive(Clone)]
struct State {
    draft: Draft,
    link: expression::Link,
    animation: String,
    ruler: Ruler,
    pending: Option<Pending>,
    closing: bool,
    curve: bool,
    notice: String,
    gesture: Option<u64>,
}

impl State {
    fn select_animation(&mut self, key: String) {
        if self.animation != key {
            self.animation = key;
            self.ruler = Ruler::default();
        }
    }
    fn reset_after_history(&mut self) {
        self.ruler.clear_keys();
        self.ruler.excluded.clear();
        self.ruler.running = None;
        self.pending = None;
    }
}

fn state_id() -> e::Id {
    e::Id::unique("motion workbench draft")
}
fn load(ctx: &e::Context) -> Option<State> {
    ctx.data(|m| m.get_temp(state_id()))
}
fn store(ctx: &e::Context, s: State) {
    ctx.data_mut(|m| m.insert_temp(state_id(), s));
}
fn exit(ctx: &e::Context, path: &mut Option<PathEditor>) {
    ctx.data_mut(|m| m.remove::<State>(state_id()));
    *path = None;
}

pub(in crate::desktop) fn canvas_current(ctx: &e::Context, d: &Document, token: &str) -> bool {
    load(ctx).is_some_and(|s| s.draft.token == token && s.draft.index(d).is_some())
}

pub(in crate::desktop) fn canvas_select(
    ui: &Ui,
    d: &Document,
    token: &str,
    animation: &str,
    selection: Option<(usize, Option<usize>)>,
    time: f32,
) {
    let Some(mut s) = load(ui.ctx()).filter(|s| {
        s.draft.token == token && s.animation == animation && s.draft.index(d).is_some()
    }) else {
        return;
    };
    s.ruler.time = time;
    s.ruler.running = None;
    match selection {
        Some((track, Some(key))) => {
            s.ruler.select(track, key, false);
            s.notice = "已匹配画布部件和当前关键帧".into();
        }
        Some((track, None)) => {
            s.ruler.track = track;
            s.ruler.clear_keys();
            s.notice = "当前时刻没有关键帧，保留插值姿态；请先插入关键帧".into();
        }
        None => {
            s.ruler.clear_keys();
            s.notice = "所选部件没有变换轨道".into();
        }
    }
    store(ui.ctx(), s);
    ui.ctx().request_repaint();
}

pub(in crate::desktop) fn canvas_edit(
    ui: &Ui,
    d: &Document,
    token: &str,
    animation: &str,
    track: usize,
    key: usize,
    time: f32,
    delta: [f32; 2],
) {
    let Some(mut s) = load(ui.ctx()).filter(|s| {
        s.draft.token == token && s.animation == animation && s.draft.index(d).is_some()
    }) else {
        return;
    };
    if s.ruler.excluded.contains(&track) {
        return;
    }
    let before = s.draft.data.clone();
    let change = ui.input(|i| {
        if i.modifiers.command && i.modifiers.shift {
            PoseChange::Scale([delta[0], -delta[1]].map(|v| (v * 0.01).clamp(-4., 4.).exp()))
        } else if i.modifiers.alt {
            PoseChange::Rotate(delta[0] * 0.01)
        } else if i.modifiers.shift {
            PoseChange::Scale([(-delta[1] * 0.01).clamp(-4., 4.).exp(); 2])
        } else {
            PoseChange::Move(delta)
        }
    });
    if write_pose(&mut s.draft, d, animation, track, key, time, change) {
        s.draft.record(before, s.gesture);
        store(ui.ctx(), s);
        ui.ctx().request_repaint();
    }
}

enum PoseChange {
    Move([f32; 2]),
    Rotate(f32),
    Scale([f32; 2]),
}
fn write_pose(
    draft: &mut Draft,
    d: &Document,
    animation: &str,
    track: usize,
    key: usize,
    time: f32,
    change: PoseChange,
) -> bool {
    if !time.is_finite() {
        return false;
    }
    let a = &mut draft.data.owner["animations"][animation];
    let t = &a["tracks"][track];
    if t["trackType"] != "transform"
        || t["aaMuted"] == true
        || exact_key(t, time, track_ms(&d.p, d.objs(), &draft.owner, a, t)) != Some(key)
    {
        return false;
    }
    let frame = &mut a["tracks"][track]["keyframes"][key];
    let before = frame.clone();
    match change {
        PoseChange::Move([x, y]) if x.is_finite() && y.is_finite() => translate_key(frame, x, y),
        PoseChange::Rotate(r) if r.is_finite() && r != 0. => {
            frame["rotation"] = json!(n(frame, "rotation", 0.) + r);
            if frame["out"]["rotation"].is_number() {
                frame["out"]["rotation"] = json!(n(&frame["out"], "rotation", 0.) + r);
            }
        }
        PoseChange::Scale(factors) if factors.iter().all(|f| f.is_finite() && *f > 0.) => {
            for (field, f) in ["scaleX", "scaleY"].into_iter().zip(factors) {
                if f == 1. {
                    continue;
                }
                frame[field] = json!(n(frame, field, 1.) * f);
                if frame["out"][field].is_number() {
                    frame["out"][field] = json!(n(&frame["out"], field, 1.) * f);
                }
            }
        }
        _ => return false,
    }
    if *frame == before {
        return false;
    }
    true
}

pub fn panel(ui: &mut Ui, d: &mut Document, path: &mut Option<PathEditor>) -> Result<()> {
    let Some(mut s) = load(ui.ctx()) else {
        let Some(i) = d.selected() else {
            ui.label("先在画布或图层列表选择一个对象。");
            return Ok(());
        };
        ui.heading(crate::desktop::panels::layer_title(&d.objs()[i]));
        ui.weak("动画修改先进入独立草稿，不会被工程自动保存。");
        if ui.button("打开动画工作台").clicked()
            || (ui.ctx().cumulative_frame_nr() < 3
                && std::env::var("ANIMATION_AGENT_SMOKE").as_deref() == Ok("audit-motion"))
        {
            let draft = Draft::new(d, i);
            let animation = draft.data.owner["animations"]
                .as_object()
                .and_then(|m| m.keys().next())
                .cloned()
                .unwrap_or_default();
            store(
                ui.ctx(),
                State {
                    draft,
                    link: Default::default(),
                    animation,
                    ruler: Ruler::default(),
                    pending: None,
                    closing: false,
                    curve: false,
                    notice: String::new(),
                    gesture: None,
                },
            );
        }
        return Ok(());
    };
    let ctx = ui.ctx().clone();
    ui.input(|i| {
        if i.pointer.any_pressed() {
            s.gesture = Some(i.time.to_bits());
        } else if !i.pointer.any_down() {
            s.gesture = None;
        }
    });
    let Some(i) = s.draft.index(d) else {
        ui.label("草稿保留在原场景，返回原工程与场景可继续编辑。");
        if !leave(ui, d, path, &mut s, false) {
            store(&ctx, s);
        }
        return Ok(());
    };
    let before = s.draft.data.clone();
    ui.heading(format!(
        "{} · 动画草稿{}",
        crate::desktop::panels::layer_title(&d.objs()[i]),
        if s.draft.dirty() { " *" } else { "" }
    ));
    if leave(ui, d, path, &mut s, true) {
        return Ok(());
    }
    if s.closing {
        store(&ctx, s);
        return Ok(());
    }
    let mut history = None;
    ui.horizontal(|ui| {
        if ui
            .add_enabled(s.draft.undoable(), e::Button::new("撤销草稿"))
            .clicked()
        {
            history = Some(false);
        }
        if ui
            .add_enabled(s.draft.redoable(), e::Button::new("重做草稿"))
            .clicked()
        {
            history = Some(true);
        }
    });
    if let Some(redo) = history {
        if s.draft.history(redo) {
            s.reset_after_history();
        }
        publish(ui, path, &s, false);
        store(&ctx, s);
        return Ok(());
    }
    if !s.notice.is_empty() {
        ui.label(&s.notice);
    }
    let root = s.draft.owner.clone();
    let mut objects = d.objs().to_vec();
    text(ui, &mut s.draft.data.owner, "alias", "动作寻址别名", false);
    objects[i]["alias"] = s.draft.data.owner["alias"].clone();
    let targets: Vec<(&str, &str)> = std::iter::once(("_self", "自身"))
        .chain(
            objects
                .iter()
                .filter(|v| v["id"] != root && within(&objects, v, &root))
                .map(|v| (st(v, "id"), st(v, "name"))),
        )
        .collect();

    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        ui.strong("快捷动作");
        ui.weak("应用到当前对象");
    });
    s.link.picker(ui, &objects, &root, &d.p["expressions"]);
    ui.add_space(3.0);
    ui.scope(|ui| {
        const GAP: f32 = 6.0;
        let width = ui.available_width();
        // Keep complete rows of four or two as the inspector is resized.
        let columns = if width >= 4.0 * 52.0 + 3.0 * GAP {
            4
        } else if width >= 2.0 * 52.0 + GAP {
            2
        } else {
            1
        };
        let button_width = ((width + GAP) / columns as f32 - GAP).floor();
        ui.spacing_mut().item_spacing = e::vec2(GAP, GAP);
        ui.spacing_mut().button_padding = e::vec2(8.0, 5.0);
        for row in library::quick().chunks(columns) {
            ui.horizontal(|ui| {
                for item in row {
                    let name = st(item, "name");
                    let mode = if item["loop"] == true {
                        "循环"
                    } else {
                        "单次"
                    };
                    if ui
                        .add_sized(
                            [button_width, 34.0],
                            e::Button::new(name).corner_radius(5.0),
                        )
                        .on_hover_text(format!(
                            "{mode} · {} ms · 添加到草稿并设为初始动画",
                            item["duration"]
                        ))
                        .clicked()
                    {
                        let animation =
                            match s.link.bind(&objects, &root, &d.p["expressions"], item) {
                                Ok(a) => a,
                                Err(err) => {
                                    s.notice = err.to_string();
                                    continue;
                                }
                            };
                        let name = st(&animation, "name").to_owned();
                        if !presets::collisions(&s.draft.data.owner, "animations", &name).is_empty()
                        {
                            s.pending = Some(if s.link.active() {
                                Pending::Linked(s.link.clone(), animation)
                            } else {
                                Pending::Map {
                                    preset: item.clone(),
                                    overrides: HashMap::new(),
                                }
                            });
                            continue;
                        }
                        match presets::install(&mut s.draft.data.owner, animation, false) {
                            Ok(key) => {
                                s.select_animation(key);
                                s.pending = None;
                                s.notice = format!("已添加「{name}」到草稿");
                            }
                            Err(err) => s.notice = err.to_string(),
                        }
                    }
                }
            });
        }
    });
    ui.add_space(5.0);
    ui.separator();
    ui.add_space(3.0);
    ui.collapsing("套用预制动作", |ui| {
        ui.horizontal_wrapped(|ui| {
            for (label, apply) in [("应用 JSON…", true), ("导入工程预设…", false)] {
                if ui.button(label).clicked()
                    && let Some(path) = library::dialog().pick_file()
                {
                    match library::read(&path) {
                        Ok(preset) => {
                            s.notice.clear();
                            s.pending = Some(if apply {
                                Pending::Map {
                                    preset,
                                    overrides: HashMap::new(),
                                }
                            } else {
                                Pending::SavePreset(preset)
                            });
                        }
                        Err(err) => s.notice = format!("读取预设失败：{err}"),
                    }
                }
            }
        });
        for (i, p) in system_presets()
            .iter()
            .chain(s.draft.data.presets.as_array().into_iter().flatten())
            .enumerate()
        {
            if ui.push_id(i, |ui| ui.button(st(p, "name")).clicked()).inner {
                s.pending = Some(Pending::Map {
                    preset: p.clone(),
                    overrides: HashMap::new(),
                });
            }
        }
    });
    pending(ui, &mut s, &objects, &targets, &d.p["expressions"]);
    if ui.button("＋ 新建动画").clicked() {
        let o = &mut s.draft.data.owner;
        let a = definition(
            &unique_name(o, "动画"),
            vec![
                json!({"trackType":"transform","targetObjectId":"_self","duration":1000,"keyframes":[{"time":0,"x":0},{"time":1,"x":100}]}),
            ],
        );
        let key = presets::install(o, a, false)?;
        s.select_animation(key);
    }
    let names: Vec<_> = s.draft.data.owner["animations"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, a)| (k.clone(), st(a, "name").to_owned()))
        .collect();
    if !names.iter().any(|(key, _)| key == &s.animation) {
        s.select_animation(names.first().map(|v| v.0.clone()).unwrap_or_default());
    }
    let mut selected = None;
    e::ComboBox::from_id_salt("animation draft list")
        .selected_text(
            names
                .iter()
                .find(|v| v.0 == s.animation)
                .map_or("没有动画", |v| v.1.as_str()),
        )
        .show_ui(ui, |ui| {
            for (key, name) in &names {
                if ui.selectable_label(*key == s.animation, name).clicked() {
                    selected = Some(key.clone());
                }
            }
        });
    if let Some(key) = selected.take() {
        s.select_animation(key);
    }
    let mut enable_preview = false;

    if !s.animation.is_empty() {
        let key = s.animation.clone();
        ui.push_id((&s.draft.token, &key), |ui| -> Result<()> {
            ui.horizontal_wrapped(|ui| {
                if ui.small_button("复制整套动画").clicked() {
                    selected = duplicate(&mut s.draft.data.owner, &key);
                }
                if ui.small_button("保存为工程预制").clicked() {
                    match preset(&objects, &root, &s.draft.data.owner["animations"][&key]) {
                        Ok(value) => s.pending = Some(Pending::SavePreset(value)),
                        Err(err) => s.notice = err.to_string(),
                    }
                }
                if ui.small_button("导出动作 JSON…").clicked()
                    && let Some(path) = library::dialog().set_file_name("motion.json").save_file()
                {
                    s.notice =
                        match preset(&objects, &root, &s.draft.data.owner["animations"][&key])
                            .and_then(|p| library::write(&path, &p))
                        {
                            Ok(()) => format!("已导出：{}", path.display()),
                            Err(err) => format!("导出失败：{err}"),
                        };
                }
                if ui.small_button("移除动画").clicked() {
                    let removed = s.draft.data.owner["animations"]
                        .as_object_mut()
                        .and_then(|m| m.remove(&key));
                    if let Some(a) = removed {
                        starts_mut(&mut s.draft.data.owner)
                            .retain(|v| v["name"] != a["name"] && v["name"] != key);
                    }
                    selected = Some(String::new());
                }
            });
            if selected.is_some() {
                return Ok(());
            }
            animation_properties(ui, &mut s.draft.data.owner, &key, &mut s.notice);
            let a = &mut s.draft.data.owner["animations"][&key];
            ui.horizontal_wrapped(|ui| {
                enable_preview = ui
                    .button("在画布预览 / 编辑")
                    .on_hover_text("关键帧拖动平移，Alt 沿父级 X 旋转，Shift 沿父级 Y 等比缩放，Ctrl/Cmd+Shift 横纵独立缩放")
                    .clicked();
                if ui.checkbox(&mut s.curve, "运动路径 / 洋葱皮").changed() && s.curve {
                    enable_preview = true;
                }
            });
            ui.weak("轨道与关键帧操作位于底部动画时间轴");
            track_panel(ui, a, &mut s.ruler, &targets, &objects, &root, &key,&d.p["expressions"]);
            Ok(())
        })
        .inner?;
    }
    if let Some(key) = selected {
        s.select_animation(key);
    }
    s.draft.record(before, s.gesture);
    publish(ui, path, &s, enable_preview);
    store(&ctx, s);
    Ok(())
}

pub(in crate::desktop) fn draft_active(ctx: &e::Context, d: &Document) -> bool {
    let key = e::util::id_type_map::RawKey::new::<State>(state_id());
    ctx.data(|m| {
        m.get_temp_raw(key)
            .and_then(|v| v.downcast_ref::<State>())
            .is_some_and(|s| s.draft.index(d).is_some())
    })
}
fn timeline_spacing(ui: &mut Ui) {
    let spacing = ui.spacing_mut();
    spacing.button_padding = e::vec2(10.0, 5.0);
    spacing.interact_size.y = 28.0;
    spacing.item_spacing = e::vec2(8.0, 5.0);
}

pub(in crate::desktop) fn timeline(
    ui: &mut Ui,
    d: &mut Document,
    path: &mut Option<PathEditor>,
) -> bool {
    let Some(mut s) = load(ui.ctx()).filter(|s| s.draft.index(d).is_some()) else {
        return false;
    };
    ui.horizontal_wrapped(|ui| {
        timeline_spacing(ui);
        // Keep the title atomic: an empty inline label can reset a wrapped row's cursor.
        ui.add(e::Label::new(e::RichText::new("动画时间轴").strong()).extend());
        let name = st(&s.draft.data.owner["animations"][&s.animation], "name").trim();
        if !name.is_empty() {
            ui.allocate_ui_with_layout(
                e::vec2(150.0_f32.min(ui.max_rect().width()), 28.0),
                e::Layout::left_to_right(e::Align::Center),
                |ui| ui.add(e::Label::new(name).truncate()).on_hover_text(name),
            );
        }
        if !s.closing {
            for (label, redo, enabled) in [
                ("撤销", false, s.draft.undoable()),
                ("重做", true, s.draft.redoable()),
            ] {
                if ui.add_enabled(enabled, e::Button::new(label)).clicked() && s.draft.history(redo)
                {
                    s.reset_after_history();
                }
            }
        }
        if !s.closing && ui.button("保存并退出").clicked() {
            match save_draft(&s.draft, d) {
                Ok(()) => {
                    exit(ui.ctx(), path);
                    s.closing = true;
                }
                Err(err) => s.notice = err.to_string(),
            }
        }
    });
    if s.closing {
        return true;
    }
    if s.animation.is_empty() || !s.draft.data.owner["animations"][&s.animation].is_object() {
        store(ui.ctx(), s);
        ui.weak("在动作面板中新建动画，或套用预制动作。");
        return true;
    }
    ui.input(|i| {
        if i.pointer.any_pressed() {
            s.gesture = Some(i.time.to_bits());
        } else if !i.pointer.any_down() {
            s.gesture = None;
        }
    });
    let before = s.draft.data.clone();
    let root = s.draft.owner.clone();
    let objects = d.objs();
    let mut history_key = None;
    let mut enable_preview = false;
    let a = &mut s.draft.data.owner["animations"][&s.animation];
    let fps = n(&d.p["meta"], "fps", 25.).clamp(1., 120.);
    let lengths: Vec<_> = (0..arr(a, "tracks").len())
        .map(|j| ruler::duration(&d.p, objects, &root, a, j))
        .collect();
    let mut action = None;
    ui.horizontal_wrapped(|ui|{
        timeline_spacing(ui);
        for (label,cmd) in [("插入姿态",Action::Insert),("复制主选帧",Action::Copy),("粘贴帧",Action::Paste),("批量删除选中帧",Action::Delete)]{
            if ui.button(label).clicked(){action=Some(cmd);}
        }
        ui.label(format!("选中 {} 帧",s.ruler.keys.len()));
        ui.weak("快捷键 ?").on_hover_text("实心圆：参与预览。点击标尺后：Ctrl/Cmd+C、V、Z，Insert / Delete，← / →，空格。Ctrl/Cmd 或 Shift 点选多帧；Shift 拖时吸附项目帧。");
    });
    let old_time = s.ruler.time;
    let ruler_action = e::ScrollArea::vertical()
        .id_salt(("motion-timeline", &s.draft.token, &s.animation))
        .show(ui, |ui| ruler::show(ui, a, &mut s.ruler, &lengths, fps))
        .inner;
    enable_preview |= s.ruler.running.is_some() || old_time != s.ruler.time;
    if let Some(act) = action.or(ruler_action) {
        match act {
            Action::Undo | Action::Redo => history_key = Some(matches!(act, Action::Redo)),
            _ => {
                let length = lengths.get(s.ruler.track).copied().unwrap_or(1000.);
                s.notice = ruler::key_action(ui, a, &mut s.ruler, length, act).into();
            }
        }
    }
    if let Some(redo) = history_key {
        if s.draft.history(redo) {
            s.reset_after_history();
        }
    } else {
        s.draft.record(before, s.gesture);
    }
    publish(ui, path, &s, enable_preview);
    store(ui.ctx(), s);
    true
}
fn leave(
    ui: &mut Ui,
    d: &mut Document,
    path: &mut Option<PathEditor>,
    s: &mut State,
    valid: bool,
) -> bool {
    if !s.closing && ui.small_button("退出动画工作台…").clicked() {
        if !s.draft.dirty() {
            exit(ui.ctx(), path);
            return true;
        }
        s.closing = true;
        *path = None;
    }
    if s.closing {
        ui.label("草稿尚未应用到工程。选择保存、放弃或继续编辑。");
        let mut done = false;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(valid, e::Button::new("保存并退出"))
                .clicked()
            {
                match save_draft(&s.draft, d) {
                    Ok(()) => done = true,
                    Err(err) => s.notice = err.to_string(),
                }
            }
            if ui.button("放弃修改").clicked() {
                done = true;
            }
            if ui.button("继续编辑").clicked() {
                s.closing = false;
            }
        });
        if done {
            exit(ui.ctx(), path);
            return true;
        }
        if s.closing && !s.notice.is_empty() {
            ui.colored_label(e::Color32::YELLOW, &s.notice);
        }
    }
    false
}

fn save_draft(draft: &Draft, d: &mut Document) -> Result<()> {
    if !draft.dirty() {
        return Ok(());
    }
    let previous = d.p.clone();
    draft.apply(d)?;
    if let Err(err) = d.save() {
        d.p = previous;
        return Err(err);
    }
    Ok(())
}

fn publish(ui: &Ui, path: &mut Option<PathEditor>, s: &State, enable: bool) {
    let a = &s.draft.data.owner["animations"][&s.animation];
    if !a.is_object() {
        *path = None;
        return;
    }
    if path
        .as_ref()
        .is_some_and(|p| p.animation != s.animation || p.owner != s.draft.owner)
    {
        *path = None;
    }
    if enable && path.is_none() {
        *path = Some(PathEditor::new(&s.draft.owner, &s.animation, s.ruler.track));
    }
    if let Some(p) = path {
        p.set_draft(
            s.ruler.track,
            MotionPreview {
                token: s.draft.token.clone(),
                revision: s.draft.revision,
                animation: a.clone(),
                excluded: s.ruler.excluded.clone(),
                time: s.ruler.time,
                curve: s.curve,
            },
        );
    } else if s.ruler.running.is_some() {
        ui.ctx().request_repaint();
    }
}

fn pending(ui: &mut Ui, s: &mut State, objects: &[V], targets: &[(&str, &str)], catalog: &V) {
    let Some(mut pending) = s.pending.take() else {
        return;
    };
    let mut done = false;
    ui.group(|ui| {
        match &mut pending {
            Pending::Map { preset, overrides } => {
                ui.strong(format!("套用「{}」：检查目标映射", st(preset, "name")));
                for row in arr(preset, "expectedTargets") {
                    let k = st(row, "key");
                    let auto = presets::auto_target(objects, &s.draft.owner, row)
                        .ok()
                        .flatten();
                    let current = overrides.get(k).map(String::as_str).or(auto).unwrap_or("");
                    let name = if current == presets::SKIP {
                        "跳过（可选）"
                    } else if current == s.draft.owner {
                        "自身"
                    } else {
                        targets
                            .iter()
                            .find(|t| t.0 == current)
                            .map_or("未匹配", |t| t.1)
                    };
                    let mut replacement = None;
                    e::ComboBox::from_id_salt(("mapping", k))
                        .selected_text(format!("{} → {name}", st(row, "recommendedName")))
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(!overrides.contains_key(k), "自动匹配")
                                .clicked()
                            {
                                replacement = Some(None);
                            }
                            if row["optional"] == true
                                && ui
                                    .selectable_label(current == presets::SKIP, "跳过（可选）")
                                    .clicked()
                            {
                                replacement = Some(Some(presets::SKIP));
                            }
                            for &(id, label) in targets {
                                if ui
                                    .selectable_label(
                                        current == id
                                            || (id == "_self" && current == s.draft.owner),
                                        format!("{label} · {id}"),
                                    )
                                    .clicked()
                                {
                                    replacement = Some(Some(id));
                                }
                            }
                        });
                    if let Some(value) = replacement {
                        match value {
                            Some(id) => {
                                overrides.insert(k.into(), id.into());
                            }
                            None => {
                                overrides.remove(k);
                            }
                        }
                    }
                }
                let n = presets::collisions(&s.draft.data.owner, "animations", st(preset, "name"))
                    .len();
                let mut confirm = false;
                if n > 0 {
                    ui.colored_label(e::Color32::YELLOW, "目标对象已有同名动画，不会自动覆盖。");
                }
                if n > 1 {
                    ui.label("多个同名动画；请先重命名以明确覆盖目标。");
                }
                if ui
                    .add_enabled(
                        n < 2,
                        e::Button::new(if n == 0 {
                            "应用到草稿"
                        } else {
                            "确认覆盖同名动画"
                        }),
                    )
                    .clicked()
                {
                    confirm = true;
                }
                if confirm {
                    match presets::bind_mapped(objects, &s.draft.owner, preset, overrides)
                        .and_then(|a| presets::install(&mut s.draft.data.owner, a, n == 1))
                    {
                        Ok(key) => {
                            s.select_animation(key);
                            s.ruler = Ruler::default();
                            done = true;
                        }
                        Err(err) => s.notice = err.to_string(),
                    }
                }
            }
            Pending::Linked(link, animation) => {
                let name = st(animation, "name");
                let count = presets::collisions(&s.draft.data.owner, "animations", name).len();
                ui.label(format!("联动动画「{name}」已有同名动画。"));
                if count != 1 {
                    ui.weak("同名动画已变化，请取消后重新选择。");
                }
                if ui
                    .add_enabled(count == 1, e::Button::new("确认覆盖同名动画"))
                    .clicked()
                {
                    match link
                        .validate(objects, &s.draft.owner, catalog)
                        .and_then(|_| {
                            presets::install(&mut s.draft.data.owner, animation.clone(), true)
                        }) {
                        Ok(key) => {
                            s.select_animation(key);
                            s.ruler = Ruler::default();
                            done = true;
                        }
                        Err(err) => s.notice = err.to_string(),
                    }
                }
            }
            Pending::SavePreset(value) => {
                text(ui, value, "name", "预设名称", false);
                let n = presets::collisions(&s.draft.data.presets, "", st(value, "name")).len();
                ui.strong(format!("保存工程预设「{}」", st(value, "name")));
                if n > 0 {
                    ui.colored_label(e::Color32::YELLOW, "同名预设存在，不会自动覆盖。");
                }
                if n > 1 {
                    ui.label("有多个同名预设；请使用其它名称。");
                }
                if ui
                    .add_enabled(
                        n < 2 && !st(value, "name").trim().is_empty(),
                        e::Button::new(if n == 0 {
                            "保存到草稿"
                        } else {
                            "确认覆盖同名预设"
                        }),
                    )
                    .clicked()
                {
                    match presets::save(&mut s.draft.data.presets, value.clone(), n == 1) {
                        Ok(()) => done = true,
                        Err(err) => s.notice = err.to_string(),
                    }
                }
            }
        }
        if ui.small_button("取消").clicked() {
            done = true;
        }
    });
    if !done {
        s.pending = Some(pending);
    }
}

fn animation_properties(ui: &mut Ui, o: &mut V, key: &str, notice: &mut String) {
    let name = st(&o["animations"][key], "name").to_owned();
    let rename_id = ui.scope_id().with("name");
    let mut rename = ui
        .data(|m| m.get_temp::<(String, String)>(rename_id))
        .filter(|(original, _)| original == &name)
        .map(|(_, text)| text)
        .unwrap_or_else(|| name.clone());
    ui.horizontal(|ui| {
        if ui
            .add(
                e::TextEdit::singleline(&mut rename)
                    .desired_width(115.)
                    .hint_text("动画名称"),
            )
            .changed()
        {
            ui.data_mut(|m| m.insert_temp(rename_id, (name.clone(), rename.clone())));
        }
        if ui.small_button("重命名").clicked() {
            let next = rename.trim();
            if next.is_empty()
                || (next != name && presets::collisions(o, "animations", next).len() > 0)
            {
                *notice = "动画名称不能为空或重名".into();
            } else if next != name {
                o["animations"][key]["name"] = json!(next);
                for v in starts_mut(o).iter_mut().filter(|v| v["name"] == name) {
                    v["name"] = json!(next);
                }
                *notice = "已重命名（进场引用已更新；剧本动作中的名称不会自动改写）".into();
            }
        }
    });
    let name = st(&o["animations"][key], "name").to_owned();
    let mut active = arr(o, "initialAnimations")
        .iter()
        .any(|v| v["name"] == name || v["name"] == key);
    let changed = ui.checkbox(&mut active, "进入场景时播放").changed();
    let a = &mut o["animations"][key];
    let was = a["loop"].clone();
    if let Some(levels) = a
        .get_mut("aaClock")
        .and_then(V::as_array_mut)
        .filter(|v| !v.is_empty())
    {
        ui.collapsing("嵌套元件时间", |ui| {
            for (i, level) in levels.iter_mut().enumerate() {
                ui.push_id(i, |ui| {
                    ui.label(format!("第 {} 层 · {} 帧", i + 1, level["count"]));
                    let last = (n(level, "count", 1.) - 1.).max(0.);
                    num(ui, level, "start", "起点 ms", 0., 0., 3600000., 1.);
                    num(ui, level, "first", "起始帧", 0., 0., last, 1.);
                    choice(
                        ui,
                        level,
                        "mode",
                        "播放方式",
                        &[
                            ("loop", "循环"),
                            ("play once", "一次"),
                            ("single frame", "单帧"),
                        ],
                    );
                });
            }
        });
    }
    check(ui, a, "loop", "循环播放", false);
    choice(
        ui,
        a,
        "timingMode",
        "播放时机",
        &[("continuous", "连续"), ("tts_speech", "仅语音段")],
    );
    choice(
        ui,
        a,
        "fillMode",
        "结束",
        &[("none", "恢复"), ("forwards", "保持")],
    );
    let repeat = a["loop"] == true;
    let loop_change = was != a["loop"];
    if changed || (active && loop_change) {
        let starts = starts_mut(o);
        if changed {
            starts.retain(|v| v["name"] != name && v["name"] != key);
            if active {
                starts.push(json!({"name":name,"loop":repeat}));
            }
        } else {
            for v in starts
                .iter_mut()
                .filter(|v| v["name"] == name || v["name"] == key)
            {
                v["loop"] = json!(repeat);
            }
        }
    }
}

fn track_panel(
    ui: &mut Ui,
    a: &mut V,
    r: &mut Ruler,
    targets: &[(&str, &str)],
    objects: &[V],
    root: &str,
    key: &str,
    catalog: &V,
) {
    ui.horizontal_wrapped(|ui| {
        for (kind,label) in [("transform","变换"),("visibility","透明度"),("frame_sequence","序列帧"),("effect","特效")] {
            if ui.small_button(format!("＋ {label}")).clicked() {
                let track = match kind {
                    "effect" => json!({"trackType":kind,"targetObjectId":"_self","effectParams":{"type":"wave"}}),
                    "frame_sequence" => json!({"trackType":kind,"targetObjectId":"_self"}),
                    _ => json!({"trackType":kind,"targetObjectId":"_self","duration":1000,"keyframes":[{"time":0},{"time":1}]}),
                };
                r.track = arr(a,"tracks").len();
                push(a,"tracks",track);
            }
        }
    });
    let Some(tracks) = a["tracks"].as_array_mut() else {
        return;
    };
    let j = r.track;
    let count = tracks.len();
    let Some(t) = tracks.get_mut(j) else { return };
    let mut edit = None;
    ui.push_id(j, |ui| {
        ui.heading(format!("轨道 {} · {}", j + 1, st(t, "trackType")));
        ui.horizontal_wrapped(|ui| {
            check(ui, t, "aaMuted", "禁用", false);
            for (label, enabled, op) in [
                ("上移", j > 0, 0),
                ("下移", j + 1 < count, 1),
                ("复制轨道", true, 2),
                ("移除轨道", true, 3),
            ] {
                if ui.add_enabled(enabled, e::Button::new(label)).clicked() {
                    edit = Some(op);
                }
            }
        });
        let times = |t: &V| {
            arr(t, "keyframes")
                .iter()
                .map(|k| n(k, "time", 0.).to_bits())
                .collect::<Vec<_>>()
        };
        let prev = times(t);
        edit_track(ui, t, targets, objects, (root, key, j));
        expression::edit_asset(ui, t, objects, root, catalog);
        if prev != times(t) {
            r.clear_keys();
        }
    });
    match edit {
        Some(op @ (0 | 1)) => {
            let other = if op == 0 { j - 1 } else { j + 1 };
            tracks.swap(j, other);
            r.remap_tracks(|t| {
                Some(if t == j {
                    other
                } else if t == other {
                    j
                } else {
                    t
                })
            });
        }
        Some(2) => {
            tracks.insert(j + 1, tracks[j].clone());
            r.remap_tracks(|t| Some(t + usize::from(t > j)));
        }
        Some(3) => {
            tracks.remove(j);
            r.remap_tracks(|t| {
                if t == j {
                    None
                } else {
                    Some(t - usize::from(t > j))
                }
            });
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canvas_writeback_requires_existing_frame_and_preserves_split_delta() {
        let mut d = Document::default();
        d.p = json!({"episodes":[{"id":"ep","scenes":[{"id":"sc","setup":{"objects":[{
            "id":"o","animations":{"a":{"tracks":[{"trackType":"transform","duration":400,
            "keyframes":[{"time":0,"x":3,"out":{"x":5,"rotation":1,"scaleX":-2}},{"time":1,"x":10}]}]}}}]}}]}]});
        let mut draft = Draft::new(&d, 0);
        let p = d.p.clone();
        assert!(!write_pose(
            &mut draft,
            &d,
            "a",
            0,
            0,
            200.,
            PoseChange::Move([7., -2.])
        ));
        assert!(!draft.dirty());
        assert!(!write_pose(
            &mut draft,
            &d,
            "a",
            0,
            0,
            400.,
            PoseChange::Move([7., -2.])
        ));
        assert!(write_pose(
            &mut draft,
            &d,
            "a",
            0,
            0,
            0.,
            PoseChange::Move([7., -2.])
        ));
        assert!(write_pose(
            &mut draft,
            &d,
            "a",
            0,
            0,
            0.,
            PoseChange::Rotate(0.5)
        ));
        assert!(write_pose(
            &mut draft,
            &d,
            "a",
            0,
            0,
            0.,
            PoseChange::Scale([2.; 2])
        ));
        let k = &draft.data.owner["animations"]["a"]["tracks"][0]["keyframes"][0];
        assert_eq!(k["rotation"], 0.5);
        assert_eq!(k["out"]["rotation"], 1.5);
        assert_eq!(k["scaleY"], 2.0);
        assert_eq!(k["out"]["scaleX"], -4.0);
        assert_eq!(k["x"].as_f64(), Some(10.));
        assert_eq!(k["y"].as_f64(), Some(-2.));
        assert_eq!(k["out"]["x"].as_f64(), Some(12.));
        let mut expected = k.clone();
        expected["scaleX"] = json!(n(k, "scaleX", 1.) * 0.5);
        expected["out"]["scaleX"] = json!(-2.);
        assert!(write_pose(
            &mut draft,
            &d,
            "a",
            0,
            0,
            0.,
            PoseChange::Scale([0.5, 1.])
        ));
        assert_eq!(
            draft.data.owner["animations"]["a"]["tracks"][0]["keyframes"][0],
            expected
        );
        assert_eq!(d.p, p);
    }

    #[test]
    fn save_and_exit_persists_once_and_project_undo_restores() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workbench.aaproj");
        std::fs::write(
            &path,
            include_bytes!("../../../../../examples/effects-path.aaproj"),
        )?;
        let mut d = Document::open(&path)?;
        d.object = "headline".into();
        let before = d.p.clone();
        let mut draft = Draft::new(&d, d.selected().unwrap());
        draft.data.owner["alias"] = json!("Motion test alias");
        assert_eq!(Document::open(&path)?.p, before);
        save_draft(&draft, &mut d)?;
        assert_eq!(d.undo.len(), 1);
        let reopened = Document::open(&path)?;
        assert_eq!(
            reopened
                .objs()
                .iter()
                .find(|o| o["id"] == "headline")
                .unwrap()["alias"],
            "Motion test alias"
        );
        d.history(false)?;
        assert_eq!(d.p, before);
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn pointer_create_then_discard_motion_does_not_edit_scene() {
    let ctx = egui::Context::default();
    crate::desktop::appearance::install(&ctx);
    let mut d = Document::default();
    d.p = json!({"episodes":[{"id":"ep","scenes":[{"id":"sc","setup":{"objects":[{"id":"o","name":"测试对象","type":"prop"}]}}]}]});
    d.object = "o".to_owned();
    let before = d.p.clone();
    let mut path = None;
    let mut draw = |events| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(330., 800.),
            )),
            events,
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| {
            if draft_active(ui.ctx(), &d) {
                egui::Panel::bottom("timeline-test")
                    .default_size(260.)
                    .show(ui, |ui| {
                        assert!(timeline(ui, &mut d, &mut path));
                    });
            }
            panel(ui, &mut d, &mut path).unwrap();
        });
        let header = output
            .shapes
            .iter()
            .filter_map(|item| {
                let egui::Shape::Text(t) = &item.shape else {
                    return None;
                };
                matches!(
                    t.galley.text(),
                    "动画时间轴" | "撤销" | "重做" | "保存并退出"
                )
                .then(|| egui::Rect::from_min_size(t.pos, t.galley.size()))
            })
            .collect::<Vec<_>>();
        for (i, rect) in header.iter().enumerate() {
            assert!(
                header[..i].iter().all(|prev| !prev.intersects(*rect)),
                "{header:?}"
            );
        }
        let labels = output
            .shapes
            .iter()
            .filter_map(|item| {
                if let egui::Shape::Text(t) = &item.shape {
                    Some((t.galley.text().to_string(), t.pos + t.galley.size() * 0.5))
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        output.drop_without_applying_deltas();
        labels
    };
    for label in [
        "打开动画工作台",
        "＋ 新建动画",
        "退出动画工作台…",
        "继续编辑",
        "退出动画工作台…",
        "放弃修改",
    ] {
        draw(vec![]);
        let labels = draw(vec![]);
        if label == "退出动画工作台…" {
            assert!(labels.iter().any(|(v, _)| v == "动画时间轴"));
            assert!(labels.iter().any(|(v, _)| v == "插入姿态"));
        }
        let pos = labels
            .iter()
            .find(|(v, _)| v == label)
            .unwrap_or_else(|| panic!("missing {label}: {labels:?}"))
            .1;
        for pressed in [true, false] {
            draw(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ]);
        }
    }
    assert!(draw(vec![]).iter().any(|(t, _)| t == "打开动画工作台"));
    assert_eq!(before, d.p);
}
