use super::*;

impl ScreenplayApp {
    pub(super) fn nav_panel(&mut self, ui: &mut Ui) {
        let Some(session) = self.session.as_ref() else {
            ui.weak("尚未打开剧本");
            return;
        };
        let doc = session.document();
        let editable = !session.is_read_only();
        let selection = self.selection.clone();
        let mut action = None;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(2.);
                ui.label(R::new("结构").strong().size(14.));
                ui.add_space(4.);
                e::CollapsingHeader::new("来源材料")
                    .default_open(true)
                    .show(ui, |ui| {
                        if doc.sources.materials.is_empty() {
                            ui.weak("无来源材料");
                        }
                        for material in &doc.sources.materials {
                            if row_button(
                                ui,
                                &material.title,
                                matches!(&selection, Selection::Source(id) if id == &material.id),
                            ) {
                                action = Some(LeftAction::Select(Selection::Source(
                                    material.id.clone(),
                                )));
                            }
                        }
                    });
                if row_button(
                    ui,
                    "输入与约束",
                    selection == Selection::Input,
                ) {
                    action = Some(LeftAction::Select(Selection::Input));
                }
                if row_button(ui, "故事纲", selection == Selection::Story) {
                    action = Some(LeftAction::Select(Selection::Story));
                }
                if row_button(ui, "世界观与风格", selection == Selection::World) {
                    action = Some(LeftAction::Select(Selection::World));
                }
                e::CollapsingHeader::new("人物")
                    .default_open(true)
                    .show(ui, |ui| {
                        if ui
                            .add_enabled(editable, e::Button::new("＋ 添加人物").small())
                            .clicked()
                        {
                            action = Some(LeftAction::AddCharacter);
                        }
                        if doc.entities.characters.is_empty() {
                            ui.weak("暂无人物");
                        }
                        for character in &doc.entities.characters {
                            if row_button(
                                ui,
                                &character.name,
                                matches!(&selection, Selection::Character(id) if id == &character.id),
                            ) {
                                action = Some(LeftAction::Select(Selection::Character(
                                    character.id.clone(),
                                )));
                            }
                        }
                    });
                e::CollapsingHeader::new("关系")
                    .default_open(false)
                    .show(ui, |ui| {
                        if ui
                            .add_enabled(editable, e::Button::new("＋ 添加关系").small())
                            .clicked()
                        {
                            action = Some(LeftAction::AddRelation);
                        }
                        if doc.relations.relations.is_empty() {
                            ui.weak("暂无关系");
                        }
                        for relation in &doc.relations.relations {
                            let from = doc
                                .entities
                                .characters
                                .iter()
                                .find(|c| c.id == relation.from)
                                .map(|c| c.name.as_str())
                                .unwrap_or(&relation.from);
                            let to = doc
                                .entities
                                .characters
                                .iter()
                                .find(|c| c.id == relation.to)
                                .map(|c| c.name.as_str())
                                .unwrap_or(&relation.to);
                            let label = format!("{from} → {to} · {}", relation.kind);
                            if row_button(
                                ui,
                                &label,
                                matches!(&selection, Selection::Relation(id) if id == &relation.id),
                            ) {
                                action = Some(LeftAction::Select(Selection::Relation(
                                    relation.id.clone(),
                                )));
                            }
                        }
                    });
                e::CollapsingHeader::new("分集")
                    .default_open(true)
                    .show(ui, |ui| {
                        if ui
                            .add_enabled(editable, e::Button::new("＋ 添加分集").small())
                            .clicked()
                        {
                            action = Some(LeftAction::AddEpisode);
                        }
                        if doc.header().episodes.is_empty() {
                            ui.weak("暂无分集");
                        }
                        for episode in &doc.header().episodes {
                            let label = format!("{} · {}", episode.number, episode.title);
                            if row_button(
                                ui,
                                &label,
                                matches!(&selection, Selection::Episode(id) if id == &episode.id),
                            ) {
                                action = Some(LeftAction::Select(Selection::Episode(
                                    episode.id.clone(),
                                )));
                            }
                            ui.indent(("scenes", &episode.id), |ui| {
                                for scene in &episode.scenes {
                                    let label = format!("{}. {}", scene.order, scene.title);
                                    if row_button(
                                        ui,
                                        &label,
                                        matches!(&selection, Selection::Scene(id) if id == &scene.id),
                                    ) {
                                        action = Some(LeftAction::Select(Selection::Scene(
                                            scene.id.clone(),
                                        )));
                                    }
                                }
                            });
                        }
                    });
            });
        match action {
            Some(LeftAction::Select(selection)) => self.selection = selection,
            Some(LeftAction::AddCharacter) if editable => self.add_character(),
            Some(LeftAction::AddEpisode) if editable => self.add_episode(),
            Some(LeftAction::AddRelation) if editable => self.add_relation(),
            _ => {}
        }
    }

    pub(super) fn property_panel(&mut self, ui: &mut Ui) {
        let Some(session) = self.session.as_ref() else {
            ui.weak("打开剧本后显示属性");
            return;
        };
        let doc = session.document();
        let selection = self.selection.clone();
        let read_only = session.is_read_only();
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(2.);
                ui.label(R::new("属性").strong().size(14.));
                if read_only {
                    ui.colored_label(
                        theme::DANGER,
                        session
                            .read_only_reason()
                            .unwrap_or("只读：另一个窗口正在编辑此文档"),
                    );
                }
                ui.add_space(4.);
                match &selection {
                    Selection::Character(id) => {
                        if let Some(character) = doc.character(id) {
                            section(ui, "人物属性");
                            prop(ui, "ID", &character.id);
                            prop(ui, "姓名", &character.name);
                            prop(ui, "身份", &character.identity);
                            if character.aliases.is_empty() {
                                prop(ui, "别名", "无");
                            } else {
                                prop(ui, "别名", &character.aliases.join("、"));
                            }
                            let actor_hint = character
                                .project_actor_id
                                .as_deref()
                                .map(|id| format!("设计记录：{id}"))
                                .unwrap_or_else(|| {
                                    "未记录（以动画编辑器导入预览为准）".into()
                                });
                            prop(ui, "工程人物提示", &actor_hint);
                            section(ui, "证据来源");
                            let mut count = 0;
                            for fact in &character.facts {
                                for evidence in &fact.evidence {
                                    count += 1;
                                    prop(ui, &fact.id, &evidence.source_id);
                                }
                            }
                            if count == 0 {
                                ui.weak("暂无来源证据");
                            }
                        }
                    }
                    Selection::Scene(id) => {
                        if let Some(scene) = doc.scene(id) {
                            section(ui, "场景属性");
                            prop(ui, "场次 ID", &scene.id);
                            prop(ui, "所属分集", &scene.episode_id);
                            prop(ui, "顺序", &scene.order.to_string());
                            prop(ui, "状态", scene.status.label());
                            prop(ui, "标题", &scene.title);
                            section(ui, "审校信息");
                            prop(ui, "审校状态", scene.audit.status.label());
                            prop(
                                ui,
                                "审校版本",
                                &scene
                                    .audit
                                    .audited_revision
                                    .map(|revision| revision.to_string())
                                    .unwrap_or_else(|| "无".into()),
                            );
                            if scene.audit.issues.is_empty() {
                                ui.weak("暂无审校问题");
                            }
                            for issue in &scene.audit.issues {
                                prop(
                                    ui,
                                    &format!("{} · {}", issue.severity.label(), issue.id),
                                    &issue.message,
                                );
                            }
                            section(ui, "证据来源");
                            if scene.plan.source_refs.is_empty() {
                                ui.weak("场次计划未绑定来源材料");
                            }
                            for source in &scene.plan.source_refs {
                                prop(ui, "计划来源", source);
                            }
                            let mut block_refs = std::collections::BTreeSet::new();
                            for draft in [scene.draft.as_ref(), scene.accepted.as_ref()]
                                .into_iter()
                                .flatten()
                            {
                                for block in &draft.blocks {
                                    for reference in &block.source_refs {
                                        block_refs.insert(reference.clone());
                                    }
                                }
                            }
                            for reference in block_refs {
                                prop(ui, "正文引用", &reference);
                            }
                            section(ui, "工程映射提示");
                            let scene_hint = scene
                                .project_scene_id
                                .as_deref()
                                .map(|id| format!("设计记录：{id}"))
                                .unwrap_or_else(|| {
                                    "未记录（以动画编辑器导入预览为准）".into()
                                });
                            prop(ui, "工程场景提示", &scene_hint);
                            let revision_hint = scene
                                .project_revision
                                .as_deref()
                                .map(|revision| format!("设计记录：{revision}"))
                                .unwrap_or_else(|| "未记录".into());
                            prop(ui, "工程版本提示", &revision_hint);
                            prop(
                                ui,
                                "块映射提示",
                                &format!("设计记录：{} 条", scene.block_map.len()),
                            );
                        }
                    }
                    Selection::Relation(id) => {
                        if let Some(relation) = doc
                            .relations
                            .relations
                            .iter()
                            .find(|relation| &relation.id == id)
                        {
                            section(ui, "关系属性");
                            prop(ui, "ID", &relation.id);
                            prop(ui, "起点", &relation.from);
                            prop(ui, "终点", &relation.to);
                            prop(ui, "类型", &relation.kind);
                            prop(ui, "状态", &relation.state);
                            prop(ui, "起始场次", &relation.valid_from);
                            prop(
                                ui,
                                "结束场次",
                                relation.valid_until.as_deref().unwrap_or("持续有效"),
                            );
                            section(ui, "证据来源");
                            if relation.evidence.is_empty() {
                                ui.weak("暂无来源证据");
                            }
                            for evidence in &relation.evidence {
                                prop(ui, "来源", &evidence.source_id);
                            }
                        }
                    }
                    Selection::Source(id) => {
                        if let Some(source) =
                            doc.sources.materials.iter().find(|source| &source.id == id)
                        {
                            section(ui, "来源属性");
                            prop(ui, "ID", &source.id);
                            prop(ui, "标题", &source.title);
                            prop(ui, "来源类型", source.origin.label());
                            if let Some(reference) = &source.external_reference
                                && let Some(file) = doc
                                    .references
                                    .files
                                    .iter()
                                    .find(|file| &file.id == reference)
                            {
                                prop(ui, "外部文件", &file.path);
                                prop(ui, "大小", &format!("{} 字节", file.size));
                                prop(ui, "SHA-256", &file.sha256);
                                ui.weak("打开文档不会自动读取外部来源文件。");
                            }
                            if source.content.is_some() {
                                prop(
                                    ui,
                                    "内嵌字符数",
                                    &source
                                        .char_count
                                        .map(|count| count.to_string())
                                        .unwrap_or_else(|| "未记录".into()),
                                );
                            }
                        }
                    }
                    Selection::Episode(id) => {
                        if let Some(episode) = doc.episode(id) {
                            section(ui, "分集属性");
                            prop(ui, "ID", &episode.id);
                            prop(ui, "集数", &episode.number.to_string());
                            prop(ui, "标题", &episode.title);
                            prop(ui, "场次数", &episode.scenes.len().to_string());
                            prop(ui, "目标", &episode.purpose);
                        }
                    }
                    _ => {
                        section(ui, "文档属性");
                        let header = doc.header();
                        prop(ui, "文档 ID", &header.id);
                        prop(
                            ui,
                            "格式",
                            &format!("{} v{}", document_format(), document_version()),
                        );
                        prop(ui, "输入类型", header.input.kind.label());
                        prop(ui, "工作流阶段", header.workflow_stage.label());
                        prop(ui, "设计版本", &header.revision.to_string());
                        prop(ui, "账本版本", &header.ledger_revision.to_string());
                        prop(
                            ui,
                            "目标集数 / 场数",
                            &format!(
                                "{} / {}",
                                header
                                    .input
                                    .target
                                    .episodes
                                    .map(|v| v.to_string())
                                    .unwrap_or_else(|| "未设置".into()),
                                header
                                    .input
                                    .target
                                    .scenes
                                    .map(|v| v.to_string())
                                    .unwrap_or_else(|| "未设置".into())
                            ),
                        );
                        prop(
                            ui,
                            "文件",
                            session
                                .path()
                                .map(|path| path.display().to_string())
                                .as_deref()
                                .unwrap_or("尚未保存"),
                        );
                        if let Some(project) = &self.project_hint {
                            prop(ui, "目标工程提示", &project.display().to_string());
                            ui.weak("当前阶段只显示提示，不写入工程。");
                        }
                    }
                }
            });
    }
}
