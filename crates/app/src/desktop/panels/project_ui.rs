use super::*;
mod storyboard;

#[derive(Clone, Copy, PartialEq)]
enum DeleteKind {
    Episode,
    Scene,
}

#[derive(Clone)]
struct DeleteTicket {
    path: PathBuf,
    episode: String,
    scene: String,
    kind: DeleteKind,
}

pub(super) fn show(app: &mut Studio, ui: &mut Ui) -> Result<()> {
    files::show(app, ui)?;
    if app.doc.p.is_null() {
        return Ok(());
    }
    let ticket_key = ui.make_persistent_id("delete-project-entry");
    let episodes = arr(&app.doc.p, "episodes");
    let total = episodes
        .iter()
        .map(|ep| arr(ep, "scenes").len())
        .sum::<usize>();
    ui.weak(format!("{} 集 · {total} 场", episodes.len()));
    if ui.button("＋ 新增分集").clicked() {
        let index = episodes.len();
        let number = episodes
            .iter()
            .filter_map(|ep| ep["episodeNumber"].as_u64())
            .max()
            .unwrap_or(index as u64)
            .saturating_add(1);
        push(&mut app.doc.p, "episodes", episode(&uid(), number as usize));
        app.doc.select(index, 0);
        app.doc.add_scene(false);
        app.stop();
        app.reset();
        app.confirm = false;
    }

    let mode = ui.make_persistent_id("storyboard-mode");
    let mut board = ui.data(|d| d.get_temp::<bool>(mode).unwrap_or(false));
    ui.horizontal(|ui| {
        ui.selectable_value(&mut board, true, "故事板");
        ui.selectable_value(&mut board, false, "紧凑列表");
    });
    ui.data_mut(|d| d.insert_temp(mode, board));
    let mut reorder = None;
    let mut choose = None;
    for (index, ep) in arr(&app.doc.p, "episodes").iter().enumerate() {
        ui.push_id(("episode", index), |ui| {
            let scenes = arr(ep, "scenes");
            e::Frame::group(ui.style()).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .selectable_label(
                            app.doc.ep == index,
                            R::new(if st(ep, "name").trim().is_empty() {
                                format!("第 {} 集", index + 1)
                            } else {
                                st(ep, "name").to_owned()
                            })
                            .strong(),
                        )
                        .clicked()
                        && app.doc.ep != index
                    {
                        choose = Some((index, 0));
                    }
                    ui.weak(format!("{} 场", scenes.len()));
                });
                if app.doc.ep != index {
                    return;
                }
                if board {
                    reorder = storyboard::show(ui, &app.doc, &mut app.targets, &mut choose);
                    return;
                }
                for (j, s) in scenes.iter().enumerate() {
                    ui.push_id(j, |ui| {
                        ui.horizontal(|ui| {
                            let key = st(s, "id");
                            let mut flag = app.targets.contains(key);
                            if ui
                                .checkbox(&mut flag, "")
                                .on_hover_text("加入 Agent 批次")
                                .changed()
                            {
                                if flag {
                                    app.targets.insert(key.into());
                                } else {
                                    app.targets.remove(key);
                                }
                            }
                            if ui
                                .selectable_label(
                                    app.doc.sc == j,
                                    format!("{:02}  {}", j + 1, st(s, "title")),
                                )
                                .clicked()
                                && app.doc.sc != j
                            {
                                choose = Some((index, j));
                            }
                        });
                    });
                }
            });
        });
    }
    if let Some(action) = reorder
        && action.apply(&mut app.doc)
    {
        app.confirm = false;
        app.invalidate_stage();
    }
    if let Some((ep, scene)) = choose {
        select(app, ep, scene);
    }

    ui.separator();
    ui.horizontal_wrapped(|ui| {
        if ui.button("＋ 空白场景").clicked() {
            app.stop();
            app.doc.add_scene(false);
            app.reset();
            app.confirm = false;
        }
        if !app.doc.scene().is_null() {
            if ui
                .button("复制整场")
                .on_hover_text("复制布景和剧本")
                .clicked()
            {
                app.stop();
                app.doc.add_scene(true);
                app.reset();
                app.confirm = false;
            }
            let next = if ui.button("仅复制布景").clicked() {
                Some(setup_copy(app.doc.scene(), &uid()))
            } else if ui
                .button("续接本场终态")
                .on_hover_text("在本场后插入新场景：保留终态布景，不复制剧本")
                .clicked()
            {
                Some(continuation(
                    app.doc.root(),
                    &app.doc.p,
                    app.doc.scene(),
                    &uid(),
                ))
            } else {
                None
            };
            if let Some(next) = next {
                let (ep, index) = (app.doc.ep, app.doc.sc + 1);
                app.doc.p["episodes"][ep]["scenes"]
                    .as_array_mut()
                    .unwrap()
                    .insert(index, next);
                select(app, ep, index);
            }
        }
    });

    if !app.doc.scene().is_null() {
        ui.collapsing("从模板新建场景", |ui| {
            ui.weak("插入到本场之后，不覆盖当前场景。可在素材库保存自己的布景模板。");
            let mut next = None;
            ui.horizontal_wrapped(|ui| {
                for (title, lines) in STARTERS {
                    if ui.button(*title).clicked() {
                        next = Some(starter(title, lines));
                    }
                }
            });
            for (i, item) in arr(&app.doc.p, "sceneTemplates").iter().enumerate() {
                let label = format!(
                    "{} · {} 个图层",
                    st(item, "name"),
                    arr(item, "objects").len()
                );
                if ui
                    .push_id(i, |ui| {
                        ui.add_enabled(item["objects"].is_array(), egui::Button::new(label))
                            .clicked()
                    })
                    .inner
                {
                    next = Some(from_template(item));
                }
            }
            if let Some(scene) = next {
                let (ep, index) = (app.doc.ep, app.doc.sc + 1);
                app.doc.p["episodes"][ep]["scenes"]
                    .as_array_mut()
                    .unwrap()
                    .insert(index, scene);
                select(app, ep, index);
            }
        });
    }
    role_picker(ui, &mut app.doc)?;
    let (ep, index) = (app.doc.ep, app.doc.sc);
    if app.doc.p["episodes"][ep].is_null() {
        app.confirm = false;
        return Ok(());
    }
    let mut pending = None;
    let mut offset = None;
    let episode = &mut app.doc.p["episodes"][ep];
    ui.horizontal(|ui| {
        rename(ui, "分集名称", episode, "name");
        if ui.button("删除分集…").clicked() {
            pending = Some(DeleteKind::Episode);
        }
    });
    ui.collapsing("分集音频设置", |ui| {
        for (key, label) in [
            ("aaNormalizeVoice", "统一配音响度（有效段 RMS）"),
            ("aaAutoDuck", "配音时自动压低 BGM"),
        ] {
            let mut enabled = episode[key] == true;
            if ui.checkbox(&mut enabled, label).changed() {
                episode[key] = json!(enabled);
            }
        }
        if episode["aaAutoDuck"] == true {
            let mut level = n(episode, "aaDuckGain", 0.3) * 100.;
            if ui.add(e::Slider::new(&mut level, 0.0..=100.).suffix("%").text("配乐保留")).changed() {
                episode["aaDuckGain"] = json!(level / 100.);
            }
        }
        ui.weak("仅分析已生成的配音。保留手动音量，静音段恢复配乐。");
    });
    if let Some(scene) = episode["scenes"].get_mut(index) {
        rename(ui, "场景名称", scene, "title");
        crate::render::transition::properties(ui, scene, index);
        if scene["aaVideoInsert"] == true {
            ui.group(|ui| {
                ui.strong("插播设置");
                ui.horizontal_wrapped(|ui| {
                    for (key, label) in [
                        ("aaShowWatermark", "水印"),
                        ("aaShowProgress", "进度条"),
                        ("aaShowSubtitles", "字幕"),
                    ] {
                        let mut show = scene[key] != false;
                        if ui.checkbox(&mut show, label).changed() {
                            scene[key] = json!(show);
                        }
                    }
                });
                let mut gain = n(scene, "aaBgmGain", 0.) * 100.;
                if ui
                    .add(
                        e::Slider::new(&mut gain, 0.0..=100.)
                            .suffix("%")
                            .text("配乐"),
                    )
                    .changed()
                {
                    scene["aaBgmGain"] = json!(gain / 100.);
                }
                ui.weak("仅影响本场，默认静音分集配乐。视频原声在对象属性中调整。");
            });
        }
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(index > 0, e::Button::new("上移")).clicked() {
                offset = Some(index - 1);
            }
            if ui
                .add_enabled(
                    index + 1 < arr(episode, "scenes").len(),
                    e::Button::new("下移"),
                )
                .clicked()
            {
                offset = Some(index + 1);
            }
            if ui.button("删除场景…").clicked() {
                pending = Some(DeleteKind::Scene);
            }
        });
    }
    if let Some(next) = offset {
        storyboard::move_scene(
            episode["scenes"].as_array_mut().unwrap(),
            &mut app.doc.sc,
            index,
            next,
        );
    }
    let episode_key = st(episode, "id");
    let scene_key = st(&episode["scenes"][app.doc.sc], "id");
    if let Some(kind) = pending {
        let ticket = DeleteTicket {
            path: app.doc.path.clone(),
            episode: episode_key.into(),
            scene: scene_key.into(),
            kind,
        };
        ui.data_mut(|data| data.insert_temp(ticket_key, ticket));
        app.confirm = true;
    }
    if app.confirm {
        let ticket = ui.data(|data| data.get_temp::<DeleteTicket>(ticket_key));
        if let Some(ticket) = ticket.filter(|t| {
            t.path == app.doc.path
                && t.episode == episode_key
                && (t.kind == DeleteKind::Episode || t.scene == scene_key)
        }) {
            let message = match ticket.kind {
                DeleteKind::Episode => format!(
                    "确认删除「{}」及其 {} 场剧本？",
                    st(episode, "name"),
                    arr(episode, "scenes").len()
                ),
                DeleteKind::Scene => format!(
                    "确认删除场景「{}」及其剧本？",
                    st(&episode["scenes"][app.doc.sc], "title")
                ),
            };
            ui.colored_label(C::LIGHT_RED, message);
            ui.horizontal(|ui| {
                if ui.button("确认删除").clicked() {
                    let (ep, sc) = delete_entry(
                        &mut app.doc.p,
                        &mut app.targets,
                        ep,
                        app.doc.sc,
                        ticket.kind,
                    );
                    select(app, ep, sc);
                }
                if ui.button("取消").clicked() {
                    app.confirm = false;
                }
            });
        } else {
            app.confirm = false;
        }
    }
    Ok(())
}

fn select(app: &mut Studio, ep: usize, scene: usize) {
    app.stop();
    app.doc.select(ep, scene);
    app.reset();
    app.confirm = false;
}

fn rename(ui: &mut Ui, label: &str, item: &mut V, key: &str) {
    ui.label(label);
    let mut name = st(item, key).to_owned();
    if ui
        .add(e::TextEdit::singleline(&mut name).desired_width(112.))
        .changed()
    {
        item[key] = json!(name);
    }
}

fn delete_entry(
    p: &mut V,
    targets: &mut BTreeSet<String>,
    ep: usize,
    sc: usize,
    kind: DeleteKind,
) -> (usize, usize) {
    let episodes = p["episodes"].as_array_mut().unwrap();
    match kind {
        DeleteKind::Episode => {
            let removed = episodes.remove(ep);
            let next = ep.min(episodes.len().saturating_sub(1));
            for scene in arr(&removed, "scenes") {
                targets.remove(st(scene, "id"));
            }
            // The legacy loader treats this map as authoritative on reopen.
            if let Some(legacy) = p.get_mut("screenplays").and_then(V::as_object_mut) {
                legacy.remove(st(&removed, "id"));
            }
            (next, 0)
        }
        DeleteKind::Scene => {
            let scenes = episodes[ep]["scenes"].as_array_mut().unwrap();
            targets.remove(st(&scenes.remove(sc), "id"));
            (ep, sc.min(scenes.len().saturating_sub(1)))
        }
    }
}

fn setup_copy(source: &V, id: &str) -> V {
    let mut scene = blank(id, &format!("{} · 布景副本", st(source, "title")));
    scene["setup"] = source["setup"].clone();
    scene
}

fn continuation(root: &Path, project: &V, source: &V, id: &str) -> V {
    let frame = evaluate(root, project, source, length(source), false);
    let mut scene = setup_copy(source, id);
    scene["title"] = json!(format!("{} · 续场", st(source, "title")));
    if !frame.camera.is_null() {
        scene["setup"]["camera"] = frame.camera;
    }
    let mut departed: BTreeSet<String> = frame
        .objects
        .iter()
        .filter(|o| o["spawned"] == false)
        .map(|o| st(o, "id").to_owned())
        .collect();
    loop {
        let before = departed.len();
        for o in &frame.objects {
            if departed.contains(st(o, "parentId")) {
                departed.insert(st(o, "id").to_owned());
            }
        }
        if departed.len() == before {
            break;
        }
    }
    let mut objects = frame.objects;
    objects.retain(|o| !departed.contains(st(o, "id")));
    for o in &mut objects {
        let Some(fields) = o.as_object_mut() else {
            continue;
        };
        // Freeze sampled transforms and render parameters; keep dormant animation definitions.
        fields.remove("initialAnimations");
        fields.remove("_speaking");
        fields.remove("_baseFlip");
        if let Some(pivot) = fields.remove("_pivot") {
            for (ax, key) in [("x", "transformOriginX"), ("y", "transformOriginY")] {
                if pivot[ax].is_number() {
                    fields.insert(key.into(), pivot[ax].clone());
                }
            }
        }
        if let Some(targets) = fields.get_mut("targetIds").and_then(V::as_array_mut) {
            targets.retain(|t| t.as_str().is_some_and(|id| !departed.contains(id)));
        }
    }
    scene["setup"]["objects"] = json!(objects);
    render_chain::repair(&mut scene["setup"]);
    scene
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_copy_keeps_initial_values_and_new_id_without_script() {
        let source = json!({"id":"one","title":"初始","setup":{"camera":{"x":30},"objects":[{"id":"a","x":11}],"renderChain":["a"]},"script":[{"id":"block"}]});
        let copy = setup_copy(&source, "two");
        assert_eq!(copy["id"], "two");
        assert_eq!(copy["setup"], source["setup"]);
        assert_eq!(copy["script"], json!([]));
    }

    #[test]
    fn continuation_samples_endpoint_and_prunes_departed_subtrees_and_masks() {
        let mut source = blank("one", "初始");
        source["setup"]["objects"] = json!([
            {"id":"group","type":"composite","renderChain":["child"]},{"id":"child","parentId":"group"},
            {"id":"kept","x":5,"initialAnimations":[{"name":"old"}]},{"id":"hidden","visible":false},
            {"id":"temporary"},{"id":"mask","type":"mask","targetIds":["child","kept"]}
        ]);
        source["setup"]["renderChain"] = json!(["group", "kept", "temporary", "mask", "hidden"]);
        source["script"] = json!([{"type":"action","duration":1000,"actions":[
            {"type":"set_lifecycle","target":"group","params":{"spawned":false}},
            {"type":"set_lifecycle","target":"temporary","params":{"spawned":true}},
            {"type":"move","category":"duration","target":"kept","params":{"x":50}},
            {"type":"camera_cut","params":{"x":85}}
        ]}]);
        let next = continuation(Path::new("."), &V::Null, &source, "next");
        let setup = &next["setup"];
        assert_eq!(setup["camera"]["x"].as_f64(), Some(85.));
        assert_eq!(setup["renderChain"], json!(["kept", "mask", "hidden"]));
        let objects = arr(setup, "objects");
        assert_eq!(objects.len(), 3);
        assert_eq!(objects[0]["x"].as_f64(), Some(50.));
        assert!(objects[0].get("initialAnimations").is_none());
        assert_eq!(objects[1]["targetIds"], json!(["kept"]));
        assert_eq!(objects[2]["visible"], false);
        assert_eq!(next["script"], json!([]));
    }

    #[test]
    fn rename_reorder_and_delete_survive_reopen() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("scenes.aaproj");
        create(&path)?;
        let mut doc = Document::open_desktop(&path)?;
        doc.p["episodes"] = json!([episode("ep1", 1), episode("ep2", 2)]);
        for (ep, names) in [(0, ["a", "b", "c"].as_slice()), (1, ["d"].as_slice())] {
            for key in names {
                push(&mut doc.p["episodes"][ep], "scenes", blank(key, key));
            }
        }
        doc.p["screenplays"] = json!({"ep1":{"scenes":[]},"ep2":{"scenes":[]}});
        let mut targets = BTreeSet::from(["a".into(), "d".into()]);
        doc.p["episodes"][0]["scenes"][1]["title"] = json!("新标题");
        doc.p["episodes"][0]["scenes"]
            .as_array_mut()
            .unwrap()
            .swap(1, 2);
        assert_eq!(
            delete_entry(&mut doc.p, &mut targets, 0, 0, DeleteKind::Scene),
            (0, 0)
        );
        assert_eq!(
            delete_entry(&mut doc.p, &mut targets, 1, 0, DeleteKind::Episode),
            (0, 0)
        );
        assert!(targets.is_empty());
        doc.save()?;
        let reopened = Document::open_desktop(&path)?;
        assert_eq!(arr(&reopened.p, "episodes").len(), 1);
        assert!(reopened.p["screenplays"].get("ep2").is_none());
        let scenes = arr(&reopened.p["episodes"][0], "scenes");
        assert_eq!(
            scenes.iter().map(|s| st(s, "id")).collect::<Vec<_>>(),
            ["c", "b"]
        );
        assert_eq!(scenes[1]["title"], "新标题");
        Ok(())
    }
}

// Coordinates are offsets from the blank scene's camera center.
type TextLayer = (&'static str, f32, f32, u32);
const STARTERS: &[(&str, &[TextLayer])] = &[
    (
        "片头",
        &[("作品标题", 0., -55., 86), ("副标题", 0., 65., 36)],
    ),
    (
        "双人对白",
        &[
            ("角色 A", -350., 0., 48),
            ("角色 B", 350., 0., 48),
            ("对白字幕", 0., 300., 38),
        ],
    ),
    (
        "片尾",
        &[
            ("感谢观看", 0., -100., 72),
            ("制作团队", 0., 30., 42),
            ("演职人员", 0., 115., 34),
        ],
    ),
];

fn starter(title: &str, lines: &[TextLayer]) -> V {
    let mut scene = blank(&uid(), title);
    let setup = &mut scene["setup"];
    let x = n(&setup["camera"], "x", 0.);
    let y = n(&setup["camera"], "y", 0.);
    for &(name, dx, dy, size) in lines {
        let mut layer = crate::document::object("text", name, x + dx, y + dy);
        layer["content"] = json!(name);
        layer["fontSize"] = json!(size);
        if dx != 0. {
            layer["aaRoleSlot"] = json!(true);
            layer["width"] = json!(600);
            layer["wordWrapWidth"] = json!(600);
        }
        push(setup, "objects", layer);
    }
    render_chain::repair(setup);
    scene
}

fn from_template(item: &V) -> V {
    let mut scene = blank(&uid(), st(item, "name"));
    let setup = &mut scene["setup"];
    for field in ["objects", "renderChain"] {
        setup[field] = json!(arr(item, field));
    }
    if item["camera"].is_object() {
        setup["camera"] = item["camera"].clone();
    }
    render_chain::repair(setup);
    scene
}

#[test]
fn scene_templates_are_independent_and_restore_camera_and_order() {
    let item = json!({"name":"test","objects":[{"id":"a"},{"id":"b"}],"renderChain":["b","a","gone"],"camera":{"x":42},"script":[{}]});
    let mut a = from_template(&item);
    let b = from_template(&item);
    a["setup"]["objects"][0]["id"] = json!("changed");
    assert_ne!(a["id"], b["id"]);
    assert_eq!(b["setup"]["objects"], item["objects"]);
    assert_eq!(b["setup"]["renderChain"], json!(["b", "a"]));
    assert_eq!(b["setup"]["camera"], item["camera"]);
    assert_eq!(b["script"], json!([]));
    for (title, lines) in STARTERS {
        let scene = starter(title, lines);
        assert_eq!(arr(&scene["setup"], "renderChain").len(), lines.len());
        assert_eq!(scene["setup"]["objects"][0]["type"], "text");
    }
}

fn role_slot(layer: &V) -> bool {
    layer["type"] == "text"
        && (layer["aaRoleSlot"] == true
            || (matches!(st(layer, "name"), "角色 A" | "角色 B")
                && layer["content"] == layer["name"]
                && layer["width"] == 600))
}

fn role_picker(ui: &mut Ui, doc: &mut Document) -> Result<()> {
    use crate::project::cast::{models, on_stage};
    if !doc.objs().iter().any(role_slot) {
        return Ok(());
    }
    ui.strong("替换角色占位");
    let mut selected = None;
    let mut choices = Vec::new();
    for actor in arr(&doc.p, "actors") {
        let id = st(actor, "id");
        if id.is_empty() || on_stage(doc.scene(), id).is_some() {
            continue;
        }
        for model in models(actor) {
            if !st(&model, "id").is_empty()
                && arr(&doc.p, "compositeCharacters")
                    .iter()
                    .any(|t| t["id"] == model["characterId"])
            {
                choices.push((
                    id,
                    st(&model, "id").to_owned(),
                    format!("{} · {}", st(actor, "name"), st(&model, "name")),
                ));
            }
        }
    }
    if choices.is_empty() {
        ui.weak("请先在人物库为未上场的人物绑定模型。");
        return Ok(());
    }
    for slot in doc.objs().iter().filter(|o| role_slot(o)) {
        egui::ComboBox::from_id_salt(("role-slot", st(slot, "id")))
            .selected_text(format!("{} · 选择人物模型", st(slot, "name")))
            .show_ui(ui, |ui| {
                for (actor, model, label) in &choices {
                    if ui.selectable_label(false, label.as_str()).clicked() {
                        selected = Some((
                            st(slot, "id").to_owned(),
                            (*actor).to_owned(),
                            model.clone(),
                        ));
                    }
                }
            });
    }
    if let Some((slot, actor, model)) = selected {
        replace_role(doc, &slot, &actor, &model)?;
    }
    Ok(())
}

fn replace_role(doc: &mut Document, slot: &str, actor: &str, model: &str) -> Result<()> {
    ensure!(
        !actor.is_empty() && crate::project::cast::on_stage(doc.scene(), actor).is_none(),
        "人物已上场或无效"
    );
    let index = doc
        .objs()
        .iter()
        .position(|o| o["id"] == slot && role_slot(o))
        .context("找不到角色占位")?;
    let person = arr(&doc.p, "actors")
        .iter()
        .find(|a| a["id"] == actor)
        .context("找不到人物")?;
    let old = &doc.objs()[index];
    // Let cast_model attach the model to the existing slot ID so scripts and render order survive.
    let mut root = crate::document::object(
        "composite",
        st(person, "name"),
        n(old, "x", 0.),
        n(old, "y", 0.),
    );
    for field in [
        "id",
        "parentId",
        "x",
        "y",
        "zIndex",
        "scaleX",
        "scaleY",
        "rotation",
        "flipX",
        "alpha",
        "animations",
        "initialAnimations",
    ] {
        if let Some(value) = old.get(field) {
            root[field] = value.clone();
        }
    }
    root["extraInfo"] = json!({"kind":"actor_cast","actorId":actor});
    let original = std::mem::replace(&mut doc.scene_mut()["setup"]["objects"][index], root);
    if let Err(err) = doc.cast_model(actor, model) {
        doc.scene_mut()["setup"]["objects"][index] = original;
        return Err(err);
    }
    Ok(())
}

#[test]
fn casting_preserves_slot_identity_and_rejects_duplicate_or_missing_model() -> Result<()> {
    let mut doc = Document::default();
    let scene = starter("双人对白", STARTERS[1].1);
    doc.p = json!({"actors":[{"id":"person","name":"Lin","characterId":"hero"}],"compositeCharacters":[{"id":"hero","rootCompositeId":"body","objects":[{"id":"body","type":"composite"}]}],"episodes":[{"scenes":[scene]}]});
    let a = st(&doc.objs()[0], "id").to_owned();
    let b = st(&doc.objs()[1], "id").to_owned();
    assert!(replace_role(&mut doc, &a, "person", "missing").is_err());
    assert_eq!(doc.scene(), &scene);
    replace_role(&mut doc, &a, "person", "hero")?;
    let root = crate::project::cast::on_stage(doc.scene(), "person").unwrap();
    assert_eq!(root["id"], a);
    assert_eq!(root["x"], scene["setup"]["objects"][0]["x"]);
    assert_eq!(
        doc.scene()["setup"]["renderChain"],
        scene["setup"]["renderChain"]
    );
    assert!(
        doc.objs()
            .iter()
            .any(|o| o["parentId"] == a && o["extraInfo"]["modelId"] == "hero")
    );
    assert!(replace_role(&mut doc, &b, "person", "hero").is_err());
    assert!(role_slot(&doc.objs()[1]));
    Ok(())
}
