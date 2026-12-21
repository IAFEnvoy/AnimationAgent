use super::*;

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
    if let Some(scene) = episode["scenes"].get_mut(index) {
        rename(ui, "场景名称", scene, "title");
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
        episode["scenes"].as_array_mut().unwrap().swap(index, next);
        app.doc.sc = next; // Keep the current scene/playhead attached to its ID.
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
