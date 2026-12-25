use super::*;
const STEPS: [(&str, &str); 6] = [
    ("剧本", "梳理目标、人物和对白，给出剧本草案。"),
    ("分镜", "按现有场景列出镜头、时长、景别和衔接。"),
    (
        "选角与布景",
        "检查工程内真实可用素材与人物，再布置舞台。缺少的资源列清单。",
    ),
    ("动作", "按镜头安排动作、节奏和关键帧，检查越界和遮挡。"),
    (
        "配音",
        "整理角色、台词、语速及字幕时间表，交给用户在语音队列执行。",
    ),
    (
        "成片检查",
        "检查镜头衔接、字幕、动作时长与缺失素材，列出需人工预览的部分，由用户导出。",
    ),
];
#[derive(Default)]
pub(super) struct Director {
    brief: String,
    step: usize,
    records: Vec<Record>,
    skipped: bool,
}
struct Record {
    path: PathBuf,
    title: String,
    changes: Vec<(V, V)>,
    bytes: usize,
}
impl Director {
    pub(super) fn record(&mut self, path: &Path, title: String, changes: Vec<(V, V)>) {
        let bytes = serde_json::to_vec(&changes).map_or(usize::MAX, |v| v.len());
        const MAX: usize = 32 * 1024 * 1024;
        self.skipped = bytes > MAX;
        if self.skipped {
            return;
        }
        while self.records.len() >= 10
            || self.records.iter().map(|r| r.bytes).sum::<usize>() + bytes > MAX
        {
            self.records.remove(0);
        }
        self.records.push(Record {
            path: path.into(),
            title,
            changes,
            bytes,
        });
    }
    fn rollback(&mut self, doc: &mut Document, index: usize) -> Result<Vec<String>> {
        let r = self.records.get(index).context("找不到任务")?;
        ensure!(
            doc.path == r.path && !doc.import_only && !doc.dirty(),
            "请先保存原工程"
        );
        let mut reverse = vec![];
        let mut keys = vec![];
        for (before, after) in &r.changes {
            let key = id(after)?;
            ensure!(
                scene(&doc.p, key)? == after,
                "场景已有后续修改，已取消整批回滚"
            );
            keys.push(key.to_owned());
            reverse.push((after.clone(), before.clone()));
        }
        recovery::before_agent(doc, "Agent 整批回滚前")?;
        commit(&doc.path, &reverse)?;
        doc.accepted(&reverse)?;
        self.records.remove(index);
        Ok(keys)
    }
}
impl Chat {
    pub(in crate::desktop) fn vision_label(&self) -> String {
        if self.cfg.vision_enabled {
            let host = self
                .cfg
                .vision_endpoint()
                .ok()
                .and_then(|url| url.host_str().map(str::to_owned))
                .unwrap_or_default();
            format!("{} · {}", self.cfg.vision_model, host)
        } else {
            self.cfg.model.clone()
        }
    }
    pub(super) fn production_ui(
        &mut self,
        ui: &mut Ui,
        doc: &mut Document,
        locked: bool,
        status: &mut String,
    ) -> bool {
        let mut rollback = None;
        let mut prompt = None;
        ui.collapsing("分阶段制作与回滚", |ui| {
            ui.add_enabled_ui(!locked, |ui| {
                let d = &mut self.production;
                ui.add(
                    e::TextEdit::multiline(&mut d.brief)
                        .desired_rows(2)
                        .desired_width(ui.available_width())
                        .hint_text("制作目标与已确认的决定"),
                );
                ui.horizontal_wrapped(|ui| {
                    for (i, (label, _)) in STEPS.iter().enumerate() {
                        if ui.selectable_label(i == d.step, *label).clicked() {
                            d.step = i;
                        }
                    }
                });
                if let Some((name, task)) = STEPS.get(d.step) {
                    ui.weak(*task);
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("追加到输入框").clicked() {
                            prompt = Some(format!(
                                "制作目标：{}\n本轮只处理【{name}】。{task} 不要执行后续阶段。",
                                d.brief
                            ));
                        }
                        if ui.button("确认本阶段完成").clicked() {
                            d.step += 1;
                        }
                    });
                } else {
                    ui.label("所有阶段已确认");
                }
                ui.separator();
                ui.weak("仅本次打开工程期间，最多保留 10 批。更早的修改请查看备份。");
                if d.skipped {
                    ui.weak("最近一批过大，仅保留磁盘备份。");
                }
                e::ScrollArea::vertical()
                    .id_salt("rollbacks")
                    .max_height(104.)
                    .show(ui, |ui| {
                        for (i, r) in d.records.iter().enumerate().rev() {
                            ui.horizontal(|ui| {
                                if ui.button(format!("回滚 {} 场", r.changes.len())).clicked() {
                                    rollback = Some(i);
                                }
                                ui.add(e::Label::new(&r.title).truncate())
                                    .on_hover_text(&r.title);
                            });
                        }
                    });
            });
        });
        if let Some(p) = prompt {
            let draft = &mut self.current().draft;
            if !draft.is_empty() {
                draft.push('\n');
            }
            draft.push_str(&p);
        }
        if let Some(i) = rollback
            && crate::dialog::confirm(
                "回滚 Agent 修改",
                format!(
                    "将恢复该批全部场景并保存工程。\n{}",
                    self.production.records[i].title
                ),
            )
        {
            match self.production.rollback(doc, i) {
                Ok(keys) => {
                    for s in &mut self.sessions {
                        for k in &keys {
                            s.histories.remove(k);
                        }
                    }
                    *status = "已回滚整批修改，可撤销".into();
                    return true;
                }
                Err(err) => *status = format!("回滚失败：{err:#}"),
            }
        }
        false
    }
}
#[test]
fn rollback_checks_conflicts() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("test.aaproj");
    std::fs::write(
        &path,
        include_bytes!("../../../../../examples/stage.aaproj"),
    )?;
    let mut doc = Document::open(&path)?;
    let before = doc.scene().clone();
    let mut after = before.clone();
    after["title"] = json!("新");
    let changes = vec![(before.clone(), after)];
    let mut d = Director::default();
    d.record(&doc.path, "修改".into(), changes.clone());
    assert!(d.rollback(&mut doc, 0).is_err());
    commit(&doc.path, &changes)?;
    doc.accepted(&changes)?;
    d.rollback(&mut doc, 0)?;
    assert_eq!(Document::open(&path)?.scene(), &before);
    assert!(d.records.is_empty());
    Ok(())
}
