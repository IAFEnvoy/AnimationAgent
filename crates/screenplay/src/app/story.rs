use super::*;

pub(super) fn input_view(
    ui: &mut Ui,
    doc: &mut Aascript,
    editable: bool,
    edited: &mut bool,
    notice: &mut Option<String>,
) {
    heading(ui, "输入与约束");
    ui.label(
        R::new(doc.header().input.kind.contract())
            .size(12.)
            .color(theme::MUTED),
    );
    field_label(ui, "输入简报 / 备注");
    edit_multi(ui, &mut doc.header_mut().input.brief, 4, editable, edited);
    ui.add_space(8.);
    ui.label(R::new("目标设置").strong().size(14.));
    ui.separator();
    ui.horizontal(|ui| {
        ui.label("目标集数");
        let mut value = doc.header().input.target.episodes.unwrap_or(0);
        if ui
            .add_enabled(editable && !doc.header().extra.contains_key(serial::CHILD), e::DragValue::new(&mut value).range(0..=9999))
            .changed()
        {
            doc.header_mut().input.target.episodes = (value > 0).then_some(value);
            *edited = true;
        }
        ui.label("目标场数");
        let mut value = doc.header().input.target.scenes.unwrap_or(0);
        if ui
            .add_enabled(editable, e::DragValue::new(&mut value).range(0..=9999))
            .changed()
        {
            doc.header_mut().input.target.scenes = (value > 0).then_some(value);
            *edited = true;
        }
        ui.weak("0 表示未设置");
    });
    ui.horizontal(|ui| {
        ui.label("目标受众");
        edit_single(
            ui,
            &mut doc.header_mut().input.target.audience,
            editable,
            edited,
            Some(240.),
        );
    });
    ui.horizontal(|ui| {
        ui.label("单集目标时长（分钟）");
        let mut value = doc.header().input.target.episode_minutes.unwrap_or(0);
        if ui
            .add_enabled(editable, e::DragValue::new(&mut value).range(0..=999))
            .changed()
        {
            doc.header_mut().input.target.episode_minutes = (value > 0).then_some(value);
            *edited = true;
        }
    });
    field_label(ui, "叙事视角");
    edit_single(
        ui,
        &mut doc.header_mut().input.target.narrative_pov,
        editable,
        edited,
        None,
    );
    field_label(ui, "旁白偏好");
    edit_single(
        ui,
        &mut doc.header_mut().input.target.narration,
        editable,
        edited,
        None,
    );
    field_label(ui, "禁止改变的内容（每行一条）");
    {
        let mut forbidden = doc.header().input.target.forbidden.join("\n");
        if ui
            .add_enabled(
                editable,
                TextEdit::multiline(&mut forbidden)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY),
            )
            .changed()
        {
            doc.header_mut().input.target.forbidden = forbidden
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect();
            *edited = true;
        }
    }
    field_label(ui, "目标备注");
    edit_multi(
        ui,
        &mut doc.header_mut().input.target.notes,
        2,
        editable,
        edited,
    );

    ui.add_space(10.);
    ui.label(R::new("创作约束").strong().size(14.));
    ui.separator();
    let mut remove = None;
    {
        let constraints = &mut doc.header_mut().input.constraints;
        for (index, constraint) in constraints.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                origin_badge(ui, constraint.origin);
                let width = (ui.available_width() - 80.).max(120.);
                if ui
                    .add_enabled(
                        editable,
                        TextEdit::singleline(&mut constraint.text).desired_width(width),
                    )
                    .changed()
                {
                    *edited = true;
                }
                if ui
                    .add_enabled(editable, e::Button::new("删除").small())
                    .clicked()
                {
                    remove = Some(index);
                }
            });
        }
        if let Some(index) = remove {
            constraints.remove(index);
            *edited = true;
        }
        if ui
            .add_enabled(editable, e::Button::new("＋ 添加约束").small())
            .clicked()
        {
            let id = next_id(
                "constraint_",
                3,
                constraints.iter().map(|constraint| constraint.id.clone()),
            );
            constraints.push(Constraint {
                id,
                text: String::new(),
                origin: FactOrigin::User,
                extra: Default::default(),
            });
            *edited = true;
        }
    }
    let _ = notice;
}

pub(super) fn story_view(ui: &mut Ui, doc: &mut Aascript, editable: bool, edited: &mut bool) {
    heading(ui, "故事纲");
    field_label(ui, "一句话梗概");
    edit_single(ui, &mut doc.bible.logline, editable, edited, None);
    field_label(ui, "故事前提");
    edit_multi(ui, &mut doc.bible.premise, 3, editable, edited);
    field_label(ui, "故事大纲");
    edit_multi(ui, &mut doc.bible.outline, 14, editable, edited);
    field_label(ui, "主题");
    edit_single(ui, &mut doc.bible.theme, editable, edited, None);
    field_label(ui, "主要冲突");
    edit_single(ui, &mut doc.bible.main_conflict, editable, edited, None);
}

pub(super) fn world_view(
    ui: &mut Ui,
    doc: &mut Aascript,
    editable: bool,
    edited: &mut bool,
    _notice: &mut Option<String>,
) {
    heading(ui, "世界观与风格");
    ui.label(R::new("世界规则").strong().size(14.));
    ui.separator();
    let mut remove = None;
    {
        let rules = &mut doc.bible.world_rules;
        for (index, rule) in rules.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                origin_badge(ui, rule.origin);
                let width = (ui.available_width() - 80.).max(120.);
                if ui
                    .add_enabled(
                        editable,
                        TextEdit::singleline(&mut rule.text).desired_width(width),
                    )
                    .changed()
                {
                    *edited = true;
                }
                if ui
                    .add_enabled(editable, e::Button::new("删除").small())
                    .clicked()
                {
                    remove = Some(index);
                }
            });
        }
        if let Some(index) = remove {
            rules.remove(index);
            *edited = true;
        }
        if ui
            .add_enabled(editable, e::Button::new("＋ 添加世界规则").small())
            .clicked()
        {
            let id = next_id("rule_", 3, rules.iter().map(|rule| rule.id.clone()));
            rules.push(WorldRule {
                id,
                text: String::new(),
                origin: FactOrigin::User,
                evidence: Default::default(),
                extra: Default::default(),
            });
            *edited = true;
        }
    }
    field_label(ui, "风格摘要");
    edit_multi(ui, &mut doc.bible.style.summary, 3, editable, edited);
    ui.add_space(8.);
    ui.label(R::new("可检查的风格规则").strong().size(14.));
    ui.separator();
    let mut remove = None;
    {
        let rules = &mut doc.bible.style.rules;
        for (index, rule) in rules.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 70.).max(120.);
                if ui
                    .add_enabled(
                        editable,
                        TextEdit::singleline(&mut rule.text).desired_width(width),
                    )
                    .changed()
                {
                    *edited = true;
                }
                if ui
                    .add_enabled(editable, e::Button::new("删除").small())
                    .clicked()
                {
                    remove = Some(index);
                }
            });
        }
        if let Some(index) = remove {
            rules.remove(index);
            *edited = true;
        }
        if ui
            .add_enabled(editable, e::Button::new("＋ 添加风格规则").small())
            .clicked()
        {
            let id = next_id("style_", 3, rules.iter().map(|rule| rule.id.clone()));
            rules.push(StyleRule {
                id,
                text: String::new(),
                extra: Default::default(),
            });
            *edited = true;
        }
    }
}

pub(super) fn source_view(ui: &mut Ui, doc: &Aascript, id: &str) {
    heading(ui, "来源材料");
    let Some(source) = doc.sources.materials.iter().find(|source| source.id == id) else {
        ui.weak("来源材料不存在");
        return;
    };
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
        prop(ui, "路径", &file.path);
        prop(ui, "大小", &format!("{} 字节", file.size));
        prop(ui, "SHA-256", &file.sha256);
        ui.add_space(6.);
        ui.weak("外部来源默认不嵌入文档；打开文档时不会读取该文件。");
    }
    if let Some(content) = &source.content {
        ui.add_space(6.);
        ui.label(R::new("内嵌内容").strong().size(14.));
        ui.separator();
        ui.add(
            TextEdit::multiline(&mut content.clone())
                .desired_rows(8)
                .desired_width(f32::INFINITY)
                .interactive(false),
        );
    }
}
