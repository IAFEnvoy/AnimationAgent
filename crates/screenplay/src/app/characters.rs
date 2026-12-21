use super::*;

pub(super) fn character_view(
    ui: &mut Ui,
    doc: &mut Aascript,
    id: &str,
    editable: bool,
    edited: &mut bool,
    next_selection: &mut Option<Selection>,
    notice: &mut Option<String>,
) {
    if doc.character(id).is_none() {
        *next_selection = Some(Selection::Story);
        return;
    }
    heading(ui, "人物");
    ui.horizontal(|ui| {
        if ui
            .add_enabled(editable, e::Button::new("删除人物").small())
            .clicked()
        {
            match doc.remove_character(id) {
                Ok(cleared) => {
                    *edited = true;
                    *next_selection = Some(Selection::Story);
                    *notice = Some(if cleared > 0 {
                        format!("已删除人物，并清除 {cleared} 处草稿对白引用")
                    } else {
                        "已删除人物".into()
                    });
                }
                Err(error) => {
                    *notice = Some(format!("{error:#}"));
                }
            }
            return;
        }
        ui.weak("删除人物不会改写已采纳场次；存在已采纳引用时会拒绝。");
    });
    let Some(character) = doc.character_mut(id) else {
        return;
    };
    field_label(ui, "姓名");
    edit_single(ui, &mut character.name, editable, edited, None);
    field_label(ui, "别名（每行一个）");
    let mut aliases = character.aliases.join("\n");
    if ui
        .add_enabled(
            editable,
            TextEdit::multiline(&mut aliases)
                .desired_rows(2)
                .desired_width(f32::INFINITY),
        )
        .changed()
    {
        character.aliases = aliases
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect();
        *edited = true;
    }
    field_label(ui, "身份");
    edit_single(ui, &mut character.identity, editable, edited, None);
    field_label(ui, "简介");
    edit_multi(ui, &mut character.description, 4, editable, edited);
    field_label(ui, "弧线起点");
    edit_single(ui, &mut character.arc_start, editable, edited, None);
    field_label(ui, "弧线终点");
    edit_single(ui, &mut character.arc_end, editable, edited, None);
    let actor_hint = character
        .project_actor_id
        .as_deref()
        .map(|id| format!("设计记录：{id}"))
        .unwrap_or_else(|| "未记录（以动画编辑器导入预览为准）".into());
    prop(ui, "工程人物提示", &actor_hint);
    if !character.facts.is_empty() {
        ui.add_space(8.);
        ui.label(R::new("事实与来源").strong().size(14.));
        ui.separator();
        for fact in &character.facts {
            ui.horizontal_wrapped(|ui| {
                origin_badge(ui, fact.origin);
                ui.label(&fact.text);
            });
        }
    }
}

pub(super) fn relation_view(
    ui: &mut Ui,
    doc: &mut Aascript,
    id: &str,
    editable: bool,
    edited: &mut bool,
    next_selection: &mut Option<Selection>,
    notice: &mut Option<String>,
) {
    if doc
        .relations
        .relations
        .iter()
        .all(|relation| relation.id != id)
    {
        *next_selection = Some(Selection::Story);
        return;
    }
    let entities = doc
        .entities
        .characters
        .iter()
        .map(|entity| (entity.id.clone(), format!("人物 · {}", entity.name)))
        .chain(
            doc.entities
                .locations
                .iter()
                .map(|entity| (entity.id.clone(), format!("地点 · {}", entity.name))),
        )
        .chain(
            doc.entities
                .organizations
                .iter()
                .map(|entity| (entity.id.clone(), format!("组织 · {}", entity.name))),
        )
        .chain(
            doc.entities
                .props
                .iter()
                .map(|entity| (entity.id.clone(), format!("道具 · {}", entity.name))),
        )
        .collect::<Vec<_>>();
    let scenes = doc
        .scenes
        .iter()
        .map(|scene| (scene.id.clone(), scene.title.clone()))
        .collect::<Vec<_>>();
    heading(ui, "关系");
    let delete;
    {
        let relation = doc
            .relations
            .relations
            .iter_mut()
            .find(|relation| relation.id == id)
            .expect("checked above");
        ui.horizontal(|ui| {
            ui.label("起点");
            e::ComboBox::from_id_salt(("relation-from", id))
                .selected_text(
                    entities
                        .iter()
                        .find(|(entity, _)| entity == &relation.from)
                        .map(|(_, name)| name.clone())
                        .unwrap_or_else(|| relation.from.clone()),
                )
                .show_ui(ui, |ui| {
                    for (entity, name) in &entities {
                        if ui
                            .add_enabled(
                                editable,
                                e::Button::new(name)
                                    .selected(&relation.from == entity)
                                    .truncate(),
                            )
                            .clicked()
                        {
                            relation.from = entity.clone();
                            *edited = true;
                        }
                    }
                });
            ui.label("终点");
            e::ComboBox::from_id_salt(("relation-to", id))
                .selected_text(
                    entities
                        .iter()
                        .find(|(entity, _)| entity == &relation.to)
                        .map(|(_, name)| name.clone())
                        .unwrap_or_else(|| relation.to.clone()),
                )
                .show_ui(ui, |ui| {
                    for (entity, name) in &entities {
                        if ui
                            .add_enabled(
                                editable,
                                e::Button::new(name)
                                    .selected(&relation.to == entity)
                                    .truncate(),
                            )
                            .clicked()
                        {
                            relation.to = entity.clone();
                            *edited = true;
                        }
                    }
                });
        });
        field_label(ui, "关系类型");
        edit_single(ui, &mut relation.kind, editable, edited, None);
        field_label(ui, "当前状态");
        edit_single(ui, &mut relation.state, editable, edited, None);
        ui.horizontal(|ui| {
            ui.label("起始场次");
            e::ComboBox::from_id_salt(("relation-start", id))
                .selected_text(
                    scenes
                        .iter()
                        .find(|(scene, _)| scene == &relation.valid_from)
                        .map(|(_, title)| title.clone())
                        .unwrap_or_else(|| relation.valid_from.clone()),
                )
                .show_ui(ui, |ui| {
                    for (scene, title) in &scenes {
                        if ui
                            .add_enabled(
                                editable,
                                e::Button::new(title)
                                    .selected(&relation.valid_from == scene)
                                    .truncate(),
                            )
                            .clicked()
                        {
                            relation.valid_from = scene.clone();
                            *edited = true;
                        }
                    }
                });
            ui.label("结束场次");
            let current = relation
                .valid_until
                .as_ref()
                .and_then(|id| scenes.iter().find(|(scene, _)| scene == id))
                .map(|(_, title)| title.clone())
                .unwrap_or_else(|| "持续有效".into());
            e::ComboBox::from_id_salt(("relation-end", id))
                .selected_text(current)
                .show_ui(ui, |ui| {
                    if ui
                        .add_enabled(
                            editable,
                            e::Button::new("持续有效").selected(relation.valid_until.is_none()),
                        )
                        .clicked()
                    {
                        relation.valid_until = None;
                        *edited = true;
                    }
                    for (scene, title) in &scenes {
                        if ui
                            .add_enabled(
                                editable,
                                e::Button::new(title)
                                    .selected(
                                        relation.valid_until.as_deref() == Some(scene.as_str()),
                                    )
                                    .truncate(),
                            )
                            .clicked()
                        {
                            relation.valid_until = Some(scene.clone());
                            *edited = true;
                        }
                    }
                });
        });
        field_label(ui, "说明");
        edit_multi(ui, &mut relation.note, 3, editable, edited);
        if !relation.evidence.is_empty() {
            ui.add_space(6.);
            ui.label(R::new("证据来源").strong().size(13.));
            for evidence in &relation.evidence {
                prop(ui, "来源", &evidence.source_id);
            }
        }
        delete = ui
            .add_enabled(editable, e::Button::new("删除关系").small())
            .clicked();
    }
    if delete {
        match doc.remove_relation(id) {
            Ok(()) => {
                *edited = true;
                *next_selection = Some(Selection::Story);
                *notice = Some("已删除关系".into());
            }
            Err(error) => *notice = Some(format!("{error:#}")),
        }
    }
}
