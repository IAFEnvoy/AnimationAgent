use super::*;

pub(super) fn episode_view(
    ui: &mut Ui,
    doc: &mut Aascript,
    id: &str,
    editable: bool,
    edited: &mut bool,
    next_selection: &mut Option<Selection>,
    notice: &mut Option<String>,
) {
    if doc.episode(id).is_none() {
        *next_selection = Some(Selection::Story);
        return;
    }
    heading(ui, "分集");
    let mut add_scene = false;
    let mut delete = false;
    ui.horizontal(|ui| {
        add_scene = ui
            .add_enabled(editable, e::Button::new("＋ 添加场次").small())
            .clicked();
        delete = ui
            .add_enabled(editable, e::Button::new("删除分集").small())
            .clicked();
    });
    if add_scene {
        match doc.add_scene(id, "新场次") {
            Ok(scene) => {
                *edited = true;
                *next_selection = Some(Selection::Scene(scene));
                *notice = Some("已添加场次".into());
            }
            Err(error) => *notice = Some(format!("{error:#}")),
        }
    }
    if delete {
        match doc.remove_episode(id) {
            Ok(()) => {
                *edited = true;
                *next_selection = Some(Selection::Story);
                *notice = Some("已删除分集".into());
            }
            Err(error) => *notice = Some(format!("{error:#}")),
        }
        return;
    }
    let Some(episode) = doc.episode_mut(id) else {
        return;
    };
    field_label(ui, "分集标题");
    edit_single(ui, &mut episode.title, editable, edited, None);
    field_label(ui, "分集目标");
    edit_multi(ui, &mut episode.purpose, 4, editable, edited);
    ui.add_space(8.);
    ui.label(R::new("场次").strong().size(14.));
    ui.separator();
    if episode.scenes.is_empty() {
        ui.weak("本集暂无场次");
    }
    for scene in &episode.scenes {
        ui.label(format!("{}. {}", scene.order, scene.title));
    }
}

pub(super) fn scene_view(
    ui: &mut Ui,
    doc: &mut Aascript,
    id: &str,
    editable: bool,
    edited: &mut bool,
    next_selection: &mut Option<Selection>,
    notice: &mut Option<String>,
) {
    let Some(scene) = doc.scene(id) else {
        *next_selection = Some(Selection::Story);
        return;
    };
    let episode_id = scene.episode_id.clone();
    let episode_label = doc
        .episode(&episode_id)
        .map(|episode| format!("{} · {}", episode.number, episode.title))
        .unwrap_or_else(|| episode_id.clone());
    let mut title = scene.title.clone();
    let mut move_direction = None;
    let mut delete = false;
    heading(ui, "场次");
    ui.horizontal(|ui| {
        if ui
            .add_enabled(editable, e::Button::new("↑ 上移").small())
            .clicked()
        {
            move_direction = Some(-1);
        }
        if ui
            .add_enabled(editable, e::Button::new("↓ 下移").small())
            .clicked()
        {
            move_direction = Some(1);
        }
        if ui
            .add_enabled(editable, e::Button::new("删除场次").small())
            .clicked()
        {
            delete = true;
        }
        ui.weak(format!("所属分集：{episode_label}"));
    });
    if let Some(direction) = move_direction {
        match doc.move_scene(id, direction) {
            Ok(true) => {
                *edited = true;
                *notice = Some("已调整场次顺序".into());
            }
            Ok(false) => {}
            Err(error) => *notice = Some(format!("{error:#}")),
        }
    }
    if delete {
        match doc.remove_scene(id) {
            Ok(()) => {
                *edited = true;
                *next_selection = Some(if doc.episode(&episode_id).is_some() {
                    Selection::Episode(episode_id)
                } else {
                    Selection::Story
                });
                *notice = Some("已删除场次".into());
            }
            Err(error) => *notice = Some(format!("{error:#}")),
        }
        return;
    }
    field_label(ui, "场次标题");
    if ui
        .add_enabled(
            editable,
            TextEdit::singleline(&mut title).desired_width(f32::INFINITY),
        )
        .changed()
    {
        if let Some(scene) = doc.scene_mut(id) {
            scene.title = title;
        }
        doc.sync_script_index();
        *edited = true;
    }
    let characters = doc
        .entities
        .characters
        .iter()
        .map(|character| (character.id.clone(), character.name.clone()))
        .collect::<Vec<_>>();
    let locations = doc
        .entities
        .locations
        .iter()
        .map(|location| (location.id.clone(), location.name.clone()))
        .collect::<Vec<_>>();
    let mut add_block = None;
    let mut remove_block = None;
    let mut move_block = None;
    let mut add_beat = false;
    let mut remove_beat = None;
    let mut move_beat = None;
    {
        let Some(scene) = doc.scene_mut(id) else {
            return;
        };
        field_label(ui, "场次目的");
        edit_multi(ui, &mut scene.plan.purpose, 3, editable, edited);
        ui.horizontal(|ui| {
            ui.label("地点");
            e::ComboBox::from_id_salt(("scene-place", id))
                .selected_text(
                    scene
                        .plan
                        .location_id
                        .as_ref()
                        .and_then(|id| locations.iter().find(|(location, _)| location == id))
                        .map(|(_, name)| name.clone())
                        .unwrap_or_else(|| "未指定".into()),
                )
                .show_ui(ui, |ui| {
                    if ui
                        .add_enabled(
                            editable,
                            e::Button::new("未指定").selected(scene.plan.location_id.is_none()),
                        )
                        .clicked()
                    {
                        scene.plan.location_id = None;
                        *edited = true;
                    }
                    for (location, name) in &locations {
                        if ui
                            .add_enabled(
                                editable,
                                e::Button::new(name)
                                    .selected(
                                        scene.plan.location_id.as_deref()
                                            == Some(location.as_str()),
                                    )
                                    .truncate(),
                            )
                            .clicked()
                        {
                            scene.plan.location_id = Some(location.clone());
                            *edited = true;
                        }
                    }
                });
            ui.label("时间");
            edit_single(ui, &mut scene.plan.time, editable, edited, Some(200.));
        });
        ui.add_space(4.);
        ui.label(R::new("出场人物").size(12.).color(theme::MUTED));
        ui.horizontal_wrapped(|ui| {
            for (character, name) in &characters {
                let mut checked = scene.plan.cast.iter().any(|cast| cast == character);
                if ui
                    .add_enabled(editable, e::Checkbox::new(&mut checked, name))
                    .changed()
                {
                    if checked {
                        if !scene.plan.cast.iter().any(|cast| cast == character) {
                            scene.plan.cast.push(character.clone());
                        }
                    } else {
                        scene.plan.cast.retain(|cast| cast != character);
                    }
                    *edited = true;
                }
            }
        });
        ui.add_space(10.);
        ui.horizontal(|ui| {
            ui.label(R::new("场景节拍").strong().size(14.));
            add_beat = ui
                .add_enabled(editable, e::Button::new("＋ 节拍").small())
                .clicked();
        });
        ui.separator();
        if scene.plan.beats.is_empty() {
            ui.weak("暂无节拍");
        }
        let mut beat_index = 0usize;
        let beat_field_width = ((ui.available_width() - 77.0) / 2.0).clamp(90.0, 300.0);
        for beat in &mut scene.plan.beats {
            beat_index += 1;
            ui.horizontal(|ui| {
                ui.label(R::new(format!("节拍 {beat_index}")).strong().size(13.));
                if ui
                    .add_enabled(editable, e::Button::new("↑").small())
                    .clicked()
                {
                    move_beat = Some((beat.id.clone(), -1));
                }
                if ui
                    .add_enabled(editable, e::Button::new("↓").small())
                    .clicked()
                {
                    move_beat = Some((beat.id.clone(), 1));
                }
                if ui
                    .add_enabled(editable, e::Button::new("删除").small())
                    .clicked()
                {
                    remove_beat = Some(beat.id.clone());
                }
            });
            ui.horizontal(|ui| {
                ui.label("动作");
                edit_single(
                    ui,
                    &mut beat.action,
                    editable,
                    edited,
                    Some(beat_field_width),
                );
                ui.label("意图");
                edit_single(
                    ui,
                    &mut beat.intent,
                    editable,
                    edited,
                    Some(beat_field_width),
                );
            });
            ui.horizontal(|ui| {
                ui.label("转折");
                edit_single(ui, &mut beat.turn, editable, edited, Some(beat_field_width));
                ui.label("变化");
                edit_single(
                    ui,
                    &mut beat.change,
                    editable,
                    edited,
                    Some(beat_field_width),
                );
            });
            ui.add_space(4.);
        }
        ui.add_space(10.);
        ui.horizontal(|ui| {
            ui.label(R::new("剧本稿").strong().size(14.));
            if ui
                .add_enabled(editable, e::Button::new("＋ 对白").small())
                .clicked()
            {
                add_block = Some(BlockKind::Dialogue);
            }
            if ui
                .add_enabled(editable, e::Button::new("＋ 旁白").small())
                .clicked()
            {
                add_block = Some(BlockKind::Narration);
            }
        });
        ui.separator();
        if scene.draft.is_none() {
            ui.weak("场次还没有草稿");
        }
        if let Some(draft) = &mut scene.draft {
            if draft.blocks.is_empty() {
                ui.weak("暂无对白或旁白");
            }
            for block in &mut draft.blocks {
                let block_key = block.key.clone();
                ui.horizontal(|ui| {
                    ui.label(
                        R::new(format!("{} · {}", block.kind.label(), block.key))
                            .strong()
                            .size(13.),
                    );
                    if block.kind == BlockKind::Dialogue {
                        let mut speaker = block.speaker.clone();
                        e::ComboBox::from_id_salt(("speaker", id, &block.key))
                            .selected_text(
                                speaker
                                    .as_ref()
                                    .and_then(|id| {
                                        characters.iter().find(|(character, _)| character == id)
                                    })
                                    .map(|(_, name)| name.clone())
                                    .unwrap_or_else(|| "未指定人物".into()),
                            )
                            .show_ui(ui, |ui| {
                                if ui
                                    .add_enabled(
                                        editable,
                                        e::Button::new("未指定人物").selected(speaker.is_none()),
                                    )
                                    .clicked()
                                {
                                    speaker = None;
                                }
                                for (character, name) in &characters {
                                    if ui
                                        .add_enabled(
                                            editable,
                                            e::Button::new(name)
                                                .selected(
                                                    speaker.as_deref() == Some(character.as_str()),
                                                )
                                                .truncate(),
                                        )
                                        .clicked()
                                    {
                                        speaker = Some(character.clone());
                                    }
                                }
                            });
                        if speaker != block.speaker {
                            block.speaker = speaker;
                            *edited = true;
                        }
                    }
                    if ui
                        .add_enabled(editable, e::Button::new("↑").small())
                        .clicked()
                    {
                        move_block = Some((block_key.clone(), -1));
                    }
                    if ui
                        .add_enabled(editable, e::Button::new("↓").small())
                        .clicked()
                    {
                        move_block = Some((block_key.clone(), 1));
                    }
                    if ui
                        .add_enabled(editable, e::Button::new("删除").small())
                        .clicked()
                    {
                        remove_block = Some(block_key.clone());
                    }
                });
                if ui
                    .add_enabled(
                        editable,
                        TextEdit::multiline(&mut block.text)
                            .desired_rows(2)
                            .desired_width(f32::INFINITY),
                    )
                    .changed()
                {
                    *edited = true;
                }
                ui.add_space(4.);
            }
        }
    }
    if add_beat && let Err(error) = doc.add_beat(id) {
        *notice = Some(format!("{error:#}"));
    }
    if add_beat {
        *edited = true;
    }
    if let Some((beat, direction)) = move_beat {
        match doc.move_beat(id, &beat, direction) {
            Ok(true) => *edited = true,
            Ok(false) => {}
            Err(error) => *notice = Some(format!("{error:#}")),
        }
    }
    if let Some(beat) = remove_beat {
        match doc.remove_beat(id, &beat) {
            Ok(()) => *edited = true,
            Err(error) => *notice = Some(format!("{error:#}")),
        }
    }
    if let Some(kind) = add_block {
        match doc.add_block(id, kind) {
            Ok(_) => *edited = true,
            Err(error) => *notice = Some(format!("{error:#}")),
        }
    }
    if let Some((block, direction)) = move_block {
        match doc.move_block(id, &block, direction) {
            Ok(true) => *edited = true,
            Ok(false) => {}
            Err(error) => *notice = Some(format!("{error:#}")),
        }
    }
    if let Some(block) = remove_block {
        match doc.remove_block(id, &block) {
            Ok(()) => *edited = true,
            Err(error) => *notice = Some(format!("{error:#}")),
        }
    }
}
