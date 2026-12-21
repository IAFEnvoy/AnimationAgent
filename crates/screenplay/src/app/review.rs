use super::*;

impl ScreenplayApp {
    pub(super) fn review_panel(&mut self, ui: &mut Ui) {
        let Some(session) = self.session.as_ref() else {
            ui.weak("打开剧本后显示审校和版本差异");
            return;
        };
        let doc = session.document();
        let selected = match &self.selection {
            Selection::Scene(id) if doc.scene(id).is_some() => Some(id.clone()),
            _ => doc
                .header()
                .workflow
                .target_scene_id
                .clone()
                .filter(|id| doc.scene(id).is_some()),
        };
        let Some(scene_id) = selected else {
            ui.add_space(6.);
            ui.weak("请选择一个场次查看版本对比、审校问题和连续性变化。");
            return;
        };
        let scene = doc.scene(&scene_id).expect("selected scene exists");
        let mut open_editor = false;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(R::new("审校与差异").strong().size(15.));
                    if ui.add(e::Button::new("打开场次编辑").small()).clicked() {
                        open_editor = true;
                    }
                });
                let episode = doc
                    .episode(&scene.episode_id)
                    .map(|episode| format!("第 {} 集 · {}", episode.number, episode.title))
                    .unwrap_or_else(|| scene.episode_id.clone());
                ui.add(
                    e::Label::new(
                        R::new(format!(
                            "{episode} · 第 {} 场 · {}",
                            scene.order, scene.title
                        ))
                        .strong()
                        .size(14.),
                    )
                    .wrap(),
                );
                let state = if scene.stale {
                    "已过期（上游或计划已变化）".to_owned()
                } else if scene.status.is_accepted() {
                    format!(
                        "{} · 已采纳版本 {}",
                        scene.status.label(),
                        scene
                            .accepted
                            .as_ref()
                            .map(|draft| draft.revision)
                            .unwrap_or_default()
                    )
                } else {
                    format!(
                        "{} · 候选版本 {}",
                        scene.status.label(),
                        scene
                            .draft
                            .as_ref()
                            .map(|draft| draft.revision)
                            .unwrap_or_default()
                    )
                };
                ui.add(e::Label::new(R::new(state).size(12.).color(theme::MUTED)).wrap());
                let workflow = &doc.header().workflow;
                if workflow.target_scene_id.as_deref() == Some(scene_id.as_str()) {
                    ui.add(
                        e::Label::new(
                            R::new(format!(
                                "工作流阶段：{} · 审校：{}",
                                workflow.phase.label(),
                                scene.audit.status.label()
                            ))
                            .size(12.)
                            .color(theme::ACCENT),
                        )
                        .wrap(),
                    );
                } else {
                    ui.add(
                        e::Label::new(
                            R::new(format!("审校：{}", scene.audit.status.label()))
                                .size(12.)
                                .color(theme::MUTED),
                        )
                        .wrap(),
                    );
                }
                ui.separator();
                e::CollapsingHeader::new("版本对比")
                    .id_salt(("sp03-diff", &scene_id))
                    .default_open(true)
                    .show(ui, |ui| render_scene_diff(ui, doc, scene));
                e::CollapsingHeader::new(format!("审校问题（{}）", scene.audit.issues.len()))
                    .id_salt(("sp03-audit", &scene_id))
                    .default_open(true)
                    .show(ui, |ui| render_scene_audit(ui, scene));
                e::CollapsingHeader::new("连续性变化")
                    .id_salt(("sp03-continuity", &scene_id))
                    .default_open(true)
                    .show(ui, |ui| render_scene_continuity(ui, doc, scene));
            });
        if open_editor {
            self.left_tab = LeftTab::Editor;
            self.selection = Selection::Scene(scene_id);
        }
    }
}

fn excerpt_text(text: &str, limit: usize) -> String {
    let mut chars = text.chars();
    let mut value = chars.by_ref().take(limit).collect::<String>();
    if chars.next().is_some() {
        value.push('…');
    }
    value
}

fn render_scene_diff(ui: &mut Ui, doc: &Aascript, scene: &Scene) {
    let (old_label, old) = if let Some(previous) = &scene.previous_draft {
        ("上一候选版本", Some(previous))
    } else if let Some(accepted) = &scene.accepted {
        ("已采纳版本", Some(accepted))
    } else {
        ("无旧版本", None)
    };
    let Some(new) = &scene.draft else {
        ui.weak("当前场次还没有候选稿。");
        return;
    };
    let old_revision = old.map(|draft| draft.revision);
    ui.add(
        e::Label::new(
            R::new(format!(
                "{old_label}{} → 当前候选版本 {}",
                old_revision
                    .map(|revision| format!(" v{revision}"))
                    .unwrap_or_default(),
                new.revision
            ))
            .size(12.)
            .color(theme::MUTED),
        )
        .wrap(),
    );
    let old_blocks = old
        .map(|draft| {
            draft
                .blocks
                .iter()
                .map(|block| (block.key.clone(), block))
                .collect::<std::collections::HashMap<_, _>>()
        })
        .unwrap_or_default();
    let new_blocks = new
        .blocks
        .iter()
        .map(|block| (block.key.clone(), block))
        .collect::<std::collections::HashMap<_, _>>();
    let mut keys = old
        .map(|draft| {
            draft
                .blocks
                .iter()
                .map(|block| block.key.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for key in new_blocks.keys() {
        if !keys.contains(key) {
            keys.push(key.clone());
        }
    }
    let mut changes = 0usize;
    for key in keys {
        let before = old_blocks.get(&key).copied();
        let after = new_blocks.get(&key).copied();
        if before.is_some() && after.is_some() && before == after {
            continue;
        }
        changes += 1;
        let (label, block) = match (before, after) {
            (None, Some(new)) => ("新增", Some(new)),
            (Some(old), None) => ("删除", Some(old)),
            _ => ("修改", after.or(before)),
        };
        let Some(block) = block else {
            continue;
        };
        e::Frame::new()
            .fill(C::from_rgb(30, 33, 39))
            .corner_radius(6)
            .inner_margin(e::Margin::symmetric(9, 6))
            .show(ui, |ui| {
                let speaker = block
                    .speaker
                    .as_deref()
                    .and_then(|id| doc.character(id))
                    .map(|character| format!(" · {}", character.name))
                    .unwrap_or_default();
                ui.add(
                    e::Label::new(
                        R::new(format!(
                            "{label} · {} · {} · {}{speaker}",
                            key,
                            block.kind.label(),
                            block.origin.label()
                        ))
                        .strong()
                        .size(12.),
                    )
                    .wrap(),
                );
                if let Some(old) = before {
                    ui.add(
                        e::Label::new(
                            R::new(format!("原：{}", excerpt_text(&old.text, 1_500)))
                                .size(12.)
                                .color(theme::MUTED),
                        )
                        .wrap(),
                    )
                    .on_hover_text(old.text.clone());
                }
                if let Some(new) = after {
                    ui.add(
                        e::Label::new(
                            R::new(format!("新：{}", excerpt_text(&new.text, 1_500))).size(12.),
                        )
                        .wrap(),
                    )
                    .on_hover_text(new.text.clone());
                }
            });
        ui.add_space(5.);
    }
    if changes == 0 {
        ui.add(
            e::Label::new(
                R::new(if old.is_some() {
                    "当前候选与旧版本内容一致。"
                } else {
                    "这是当前场次的第一版候选稿。"
                })
                .size(12.)
                .color(theme::MUTED),
            )
            .wrap(),
        );
    }
}

fn severity_color(severity: Severity) -> C {
    match severity {
        Severity::Blocking => theme::DANGER,
        Severity::Warning => C::from_rgb(226, 190, 110),
        Severity::Info => theme::MUTED,
    }
}

fn render_scene_audit(ui: &mut Ui, scene: &Scene) {
    let note = scene.audit.note.trim();
    if !note.is_empty() {
        ui.add(e::Label::new(R::new(note).size(12.).color(theme::MUTED)).wrap());
    }
    if scene.audit.issues.is_empty() {
        ui.weak("暂无审校问题。");
        return;
    }
    for issue in &scene.audit.issues {
        e::Frame::new()
            .fill(C::from_rgb(30, 33, 39))
            .corner_radius(6)
            .inner_margin(e::Margin::symmetric(9, 6))
            .show(ui, |ui| {
                ui.add(
                    e::Label::new(
                        R::new(format!(
                            "{} · {} · {}",
                            issue.severity.label(),
                            issue.kind,
                            issue.id
                        ))
                        .strong()
                        .size(12.)
                        .color(severity_color(issue.severity)),
                    )
                    .wrap(),
                );
                if !issue.target.is_empty() {
                    ui.add(
                        e::Label::new(
                            R::new(format!("涉及对象：{}", issue.target))
                                .size(12.)
                                .color(theme::MUTED),
                        )
                        .wrap(),
                    );
                }
                let location = [
                    issue.block_key.as_ref().map(|key| format!("块 {key}")),
                    issue.beat_id.as_ref().map(|beat| format!("节拍 {beat}")),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
                if !location.is_empty() {
                    ui.add(
                        e::Label::new(
                            R::new(format!("定位：{location}"))
                                .size(12.)
                                .color(theme::MUTED),
                        )
                        .wrap(),
                    );
                }
                ui.add(e::Label::new(R::new(issue.message.as_str()).size(13.)).wrap());
                if !issue.reason.is_empty() {
                    ui.add(
                        e::Label::new(
                            R::new(format!("原因：{}", issue.reason))
                                .size(12.)
                                .color(theme::MUTED),
                        )
                        .wrap(),
                    );
                }
                if !issue.suggestion.is_empty() {
                    ui.add(
                        e::Label::new(R::new(format!("建议：{}", issue.suggestion)).size(12.))
                            .wrap(),
                    );
                }
            });
        ui.add_space(5.);
    }
}

fn render_scene_continuity(ui: &mut Ui, doc: &Aascript, scene: &Scene) {
    let proposal = scene.continuity.as_ref();
    let (label, entries, relations, occurred, planted, paid, note) =
        if let Some(proposal) = proposal {
            (
                "候选变化（仅在采纳时写入正式账本）",
                proposal.entries.clone(),
                proposal.relations.clone(),
                proposal.occurred_events.clone(),
                proposal.planted_threads.clone(),
                proposal.paid_off_threads.clone(),
                proposal.note.clone(),
            )
        } else if scene.accepted.is_some() {
            (
                "已采纳的连续性变化",
                doc.ledger
                    .entries
                    .iter()
                    .filter(|entry| entry.scene_id == scene.id)
                    .cloned()
                    .collect(),
                Vec::new(),
                doc.plot
                    .events
                    .iter()
                    .filter(|event| event.scene_id.as_deref() == Some(scene.id.as_str()))
                    .map(|event| event.id.clone())
                    .collect(),
                doc.plot
                    .threads
                    .iter()
                    .filter(|thread| thread.setup_scene.as_deref() == Some(scene.id.as_str()))
                    .map(|thread| thread.id.clone())
                    .collect(),
                doc.plot
                    .threads
                    .iter()
                    .filter(|thread| thread.payoff_scene.as_deref() == Some(scene.id.as_str()))
                    .map(|thread| thread.id.clone())
                    .collect(),
                String::new(),
            )
        } else {
            (
                "尚无连续性变化建议",
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                String::new(),
            )
        };
    ui.add(e::Label::new(R::new(label).size(12.).color(theme::MUTED)).wrap());
    if !note.trim().is_empty() {
        ui.add(e::Label::new(R::new(note).size(12.)).wrap());
    }
    let mut anything = false;
    for entry in &entries {
        anything = true;
        let name = doc
            .character(&entry.character_id)
            .map(|character| character.name.as_str())
            .unwrap_or(&entry.character_id);
        let changes = entry
            .changes
            .iter()
            .map(|change| {
                if change.detail.trim().is_empty() {
                    format!("{}：{}", change.kind.label(), change.value)
                } else {
                    format!(
                        "{}：{}（{}）",
                        change.kind.label(),
                        change.value,
                        change.detail
                    )
                }
            })
            .collect::<Vec<_>>()
            .join("；");
        e::Frame::new()
            .fill(C::from_rgb(30, 33, 39))
            .corner_radius(6)
            .inner_margin(e::Margin::symmetric(9, 6))
            .show(ui, |ui| {
                ui.add(
                    e::Label::new(
                        R::new(format!(
                            "{name} · {}{}",
                            entry.origin.label(),
                            if entry.evidence.is_empty() {
                                String::new()
                            } else {
                                format!(" · 证据 {} 条", entry.evidence.len())
                            }
                        ))
                        .strong()
                        .size(12.),
                    )
                    .wrap(),
                );
                ui.add(e::Label::new(R::new(changes).size(12.)).wrap());
            });
        ui.add_space(4.);
    }
    if let Some(proposal) = proposal {
        for change in &relations {
            anything = true;
            let from = doc
                .character(&change.from)
                .map(|character| character.name.as_str())
                .unwrap_or(&change.from);
            let to = doc
                .character(&change.to)
                .map(|character| character.name.as_str())
                .unwrap_or(&change.to);
            ui.add(
                e::Label::new(
                    R::new(format!(
                        "关系变化：{from} → {to} · {} · {}（{}）",
                        change.kind,
                        change.state,
                        change.origin.label()
                    ))
                    .size(12.),
                )
                .wrap(),
            );
            let _ = proposal;
        }
    } else if scene.accepted.is_some() {
        for relation in doc
            .relations
            .relations
            .iter()
            .filter(|relation| relation.valid_from == scene.id)
        {
            anything = true;
            let from = doc
                .character(&relation.from)
                .map(|character| character.name.as_str())
                .unwrap_or(&relation.from);
            let to = doc
                .character(&relation.to)
                .map(|character| character.name.as_str())
                .unwrap_or(&relation.to);
            ui.add(
                e::Label::new(
                    R::new(format!(
                        "关系：{from} → {to} · {} · {}",
                        relation.kind, relation.state
                    ))
                    .size(12.),
                )
                .wrap(),
            );
        }
    }
    for id in &occurred {
        anything = true;
        let text = doc
            .plot
            .events
            .iter()
            .find(|event| &event.id == id)
            .map(|event| format!("{}（{}）", event.reason, event.id))
            .unwrap_or_else(|| id.clone());
        ui.add(e::Label::new(R::new(format!("事件发生：{text}")).size(12.)).wrap());
    }
    for id in &planted {
        anything = true;
        let text = doc
            .plot
            .threads
            .iter()
            .find(|thread| &thread.id == id)
            .map(|thread| format!("{}（当前状态：{}）", thread.title, thread.status.label()))
            .unwrap_or_else(|| id.clone());
        ui.add(e::Label::new(R::new(format!("伏笔埋设：{text}")).size(12.)).wrap());
    }
    for id in &paid {
        anything = true;
        let text = doc
            .plot
            .threads
            .iter()
            .find(|thread| &thread.id == id)
            .map(|thread| format!("{}（当前状态：{}）", thread.title, thread.status.label()))
            .unwrap_or_else(|| id.clone());
        ui.add(e::Label::new(R::new(format!("伏笔回收：{text}")).size(12.)).wrap());
    }
    if !anything {
        ui.weak("本场没有记录连续性变化。");
    }
}
