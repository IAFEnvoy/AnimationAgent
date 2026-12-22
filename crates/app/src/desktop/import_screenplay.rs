use super::*;
use crate::project::screenplay::{
    self, EpisodeTarget, ImportOptions, IssueSeverity, LoadedSource, PreparedImport,
    ProjectSnapshot, ScenePrecheck,
};
use anyhow::Context;

mod matching;
use matching::Matches;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tab {
    Scenes,
    Actors,
    Changes,
    Risks,
}

impl Tab {
    fn label(self) -> &'static str {
        match self {
            Self::Scenes => "分集与场次",
            Self::Actors => "人物映射",
            Self::Changes => "变更明细",
            Self::Risks => "风险与冲突",
        }
    }
}

struct Loaded {
    matches: Matches,
    source: LoadedSource,
    options: ImportOptions,
    plan: PreparedImport,
}

enum Edit {
    Scene {
        id: String,
        selected: bool,
    },
    Actor {
        id: String,
        target: Option<String>,
    },
    Episode {
        id: String,
        target: EpisodeTarget,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Intent {
    None,
    Cancel,
    Refresh,
    Confirm,
}

pub(super) struct State {
    matches: Matches,
    copying: Option<mpsc::Receiver<Result<PreparedImport>>>,
    path: PathBuf,
    snapshot: ProjectSnapshot,
    source: Option<LoadedSource>,
    options: ImportOptions,
    plan: Option<PreparedImport>,
    receiver: Option<mpsc::Receiver<Result<Loaded>>>,
    error: Option<String>,
    stale: bool,
    tab: Tab,
    import_only: bool,
}

impl State {
    fn start(
        path: PathBuf,
        snapshot: ProjectSnapshot,
        import_only: bool,
        tab: Tab,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let thread_path = path.clone();
        let thread_snapshot = snapshot.clone();
        std::thread::spawn(move || {
            let result = (|| -> Result<Loaded> {
                let source = screenplay::load_source(&thread_path)?;
                let options = screenplay::default_options(&thread_snapshot.project, &source)?;
                let plan = screenplay::prepare(&thread_snapshot, &source, &options)?;
                Ok(Loaded {
                    matches: Matches::scan(&source, &thread_snapshot.project),
                    source,
                    options,
                    plan,
                })
            })();
            let _ = tx.send(result);
        });
        Self {
            path,
            snapshot,
            matches: Matches::default(),
            copying: None,
            source: None,
            options: ImportOptions::default(),
            plan: None,
            receiver: Some(rx),
            error: None,
            stale: false,
            tab,
            import_only,
        }
    }

    pub(super) fn loading(&self) -> bool {
        self.receiver.is_some() || self.copying.is_some()
    }

    pub(super) fn has_plan(&self) -> bool {
        self.plan.is_some()
    }

    pub(super) fn poll(&mut self) {
        let Some(receiver) = &self.receiver else {
            return;
        };
        match receiver.try_recv() {
            Ok(result) => {
                self.receiver = None;
                match result {
                    Ok(loaded) => {
                        self.matches = loaded.matches;
                        self.source = Some(loaded.source);
                        self.options = loaded.options;
                        self.plan = Some(loaded.plan);
                        self.error = None;
                    }
                    Err(error) => {
                        self.error = Some(format!("{error:#}"));
                        self.stale = true;
                    }
                }
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.receiver = None;
                self.error = Some("读取剧本设计的后台任务已结束".into());
                self.stale = true;
            }
        }
    }

    fn replan(&mut self) {
        let Some(source) = self.source.as_ref() else {
            return;
        };
        match self.matches.preview(&self.snapshot, source, &self.options) {
            Ok(plan) => {
                self.plan = Some(plan);
                if !self.stale {
                    self.error = None;
                }
            }
            Err(error) => {
                self.plan = None;
                self.error = Some(format!("{error:#}"));
            }
        }
    }

    fn apply_changes(&mut self, changes: Vec<Edit>) {
        if changes.is_empty() {
            return;
        }
        for change in changes {
            match change {
                Edit::Scene { id, selected } => {
                    if selected {
                        self.options.selected.insert(id);
                    } else {
                        self.options.selected.remove(&id);
                    }
                }
                Edit::Actor { id, target } => {
                    self.options.actors.insert(id, target);
                }
                Edit::Episode { id, target } => {
                    self.options.episodes.insert(id, target);
                }
            }
        }
        self.replan();
    }

    fn header(&self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(R::new("剧本设计导入预览").strong().size(18.));
            ui.with_layout(e::Layout::right_to_left(e::Align::Center), |ui| {
                let project_name = self
                    .plan
                    .as_ref()
                    .map(|plan| plan.project_name.clone())
                    .unwrap_or_else(|| self.snapshot.name.clone());
                let project = format!("目标工程：{project_name}");
                ui.add(e::Label::new(project).truncate())
                    .on_hover_text(display_path(&self.snapshot.path));
            });
        });
        let source_title = self
            .plan
            .as_ref()
            .map(|plan| plan.source_title.clone())
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| {
                self.path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "未命名剧本设计".into())
            });
        ui.horizontal(|ui| {
            ui.label("来源剧本设计：");
            ui.add(e::Label::new(R::new(source_title).strong()).truncate())
                .on_hover_text(display_path(&self.path));
        });
        let path = display_path(&self.path);
        ui.add(e::Label::new(R::new(path).size(11.).color(appearance::MUTED)).truncate())
            .on_hover_text(display_path(&self.path));
        if let Some(plan) = &self.plan {
            ui.add_space(3.);
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("已采纳 {} 场", plan.accepted_scenes));
                ui.separator();
                ui.colored_label(MINT, format!("新增 {}", plan.new_scenes));
                ui.colored_label(appearance::ACCENT, format!("更新 {}", plan.updated_scenes));
                ui.colored_label(C::LIGHT_RED, format!("冲突 {}", plan.conflict_scenes));
                ui.separator();
                ui.label(format!("已选 {} 场", plan.selected_scenes));
                ui.label(format!("无变化 {}", plan.unchanged_scenes));
                ui.label(format!("跳过 {}", plan.skipped_scenes));
                ui.separator();
                ui.label(format!("映射变更 {}", plan.mapping_changes));
            });
            self.matches.banner(ui, plan);
        }
    }

    fn tab_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            for tab in [Tab::Scenes, Tab::Actors, Tab::Changes, Tab::Risks] {
                ui.selectable_value(&mut self.tab, tab, tab.label());
            }
        });
        ui.separator();
    }

    fn footer(&self, ui: &mut Ui, loading: bool, intent: &mut Intent) {
        ui.separator();
        if let Some(error) = &self.error {
            ui.add(
                e::Label::new(
                    R::new(error.clone())
                        .size(12.)
                        .color(C::LIGHT_RED),
                )
                .wrap(),
            );
        }
        let count = self.matches.count(&self.options);
        if count > 0 {
            ui.label(format!("确认后将复制 {count} 个库人物及依赖到工程；取消或刷新会放弃选择。"));
        }
        let plan = self.plan.as_ref();
        let can_confirm = !loading
            && !self.stale
            && !self.import_only
            && plan.is_some_and(|plan| plan.can_apply);
        let why = if loading {
            None
        } else if self.import_only {
            Some("当前是FAA工程文件，请先另存为 .aaproj 后再导入")
        } else if self.stale {
            Some("来源或目标工程已变化，请刷新预览后再确认")
        } else if let Some(plan) = plan {
            if plan.conflict_scenes > 0 {
                Some("存在阻断冲突，不能强制导入")
            } else if !plan.can_apply {
                Some("没有可写入的变化")
            } else {
                None
            }
        } else {
            Some("无法生成导入预览")
        };
        if let Some(why) = why {
            ui.add(
                e::Label::new(R::new(why).size(12.).color(appearance::MUTED)).wrap(),
            );
        }
        ui.horizontal(|ui| {
            if ui.button("取消").clicked() {
                *intent = Intent::Cancel;
            }
            if ui
                .add_enabled(!loading, e::Button::new("刷新预览"))
                .clicked()
            {
                *intent = Intent::Refresh;
            }
            ui.with_layout(e::Layout::right_to_left(e::Align::Center), |ui| {
                if ui
                    .add_enabled(can_confirm, e::Button::new("确认导入"))
                    .clicked()
                {
                    *intent = Intent::Confirm;
                }
            });
        });
    }

    fn ui(
        &mut self,
        ui: &mut Ui,
        scroll_height: f32,
        intent: &mut Intent,
        edits: &mut Vec<Edit>,
    ) {
        self.header(ui);
        if self.loading() {
            ui.add_space(16.);
            ui.horizontal(|ui| {
                ui.add(e::Spinner::new().size(16.));
                ui.label("正在读取并校验剧本设计…");
            });
            self.footer(ui, true, intent);
            return;
        }
        if self.plan.is_none() {
            ui.add_space(12.);
            self.footer(ui, false, intent);
            return;
        }
        self.tab_bar(ui);
        {
            let plan = self.plan.as_ref().expect("plan checked");
            e::ScrollArea::vertical()
                .id_salt(("sp04-import-tab", self.tab.label()))
                .max_height(scroll_height)
                .auto_shrink([false, true])
                .show(ui, |ui| match self.tab {
                    Tab::Scenes => self.scenes_tab(ui, plan, edits),
                    Tab::Actors => actors_tab(ui, plan, self, edits),
                    Tab::Changes => changes_tab(ui, plan),
                    Tab::Risks => risks_tab(ui, plan),
                });
        }
        self.footer(ui, false, intent);
    }

    fn scenes_tab(&self, ui: &mut Ui, plan: &PreparedImport, edits: &mut Vec<Edit>) {
        if plan.scenes.is_empty() {
            ui.weak("来源剧本设计没有场次。");
            return;
        }
        let project_episodes = project_episode_list(&self.snapshot.project);
        let mut did_episode = false;
        for episode in &plan.episodes {
            if did_episode {
                ui.add_space(8.);
            }
            did_episode = true;
            ui.push_id(("sp04-episode", &episode.source_episode_id), |ui| {
                ui.group(|ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        let title = if episode.title.trim().is_empty() {
                            "未命名分集"
                        } else {
                            episode.title.as_str()
                        };
                        ui.label(R::new(format!("来源分集 · {title}")).strong());
                        ui.weak(format!("目标：{}", episode.target_label));
                    });
                    ui.horizontal(|ui| {
                        ui.label("目标分集：");
                        if episode.target_editable {
                            let mut target = episode.target.clone();
                            let mut picked = false;
                            e::ComboBox::from_id_salt((
                                "sp04-episode-target",
                                &episode.source_episode_id,
                            ))
                            .width(280.)
                            .selected_text(episode.target_label.clone())
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_value(&mut target, EpisodeTarget::New, "新建分集")
                                    .changed()
                                {
                                    picked = true;
                                }
                                for (id, label) in &project_episodes {
                                    if ui
                                        .selectable_value(
                                            &mut target,
                                            EpisodeTarget::Existing(id.clone()),
                                            label,
                                        )
                                        .changed()
                                    {
                                        picked = true;
                                    }
                                }
                            });
                            if picked {
                                edits.push(Edit::Episode {
                                    id: episode.source_episode_id.clone(),
                                    target,
                                });
                            }
                        } else {
                            ui.add(
                                e::Label::new(episode.target_label.clone()).truncate(),
                            );
                        }
                    });
                    if let Some(issue) = &episode.issue {
                        ui.add(
                            e::Label::new(
                                R::new(issue.clone())
                                    .size(12.)
                                    .color(C::YELLOW),
                            )
                            .wrap(),
                        );
                    }
                    let scenes = plan
                        .scenes
                        .iter()
                        .filter(|scene| scene.source_episode_id == episode.source_episode_id)
                        .collect::<Vec<_>>();
                    if scenes.is_empty() {
                        ui.weak("这个分集没有来源场次。");
                        return;
                    }
                    for scene in scenes {
                        ui.add_space(3.);
                        ui.separator();
                        ui.horizontal(|ui| {
                            let mut selected = scene.selected;
                            let response = if scene.selectable {
                                ui.checkbox(&mut selected, "")
                            } else {
                                ui.add_enabled(
                                    false,
                                    e::Checkbox::new(&mut selected, ""),
                                )
                            };
                            if response.changed() {
                                edits.push(Edit::Scene {
                                    id: scene.source_scene_id.clone(),
                                    selected,
                                });
                            }
                            let title_color = if scene.selectable {
                                ui.visuals().text_color()
                            } else {
                                appearance::MUTED
                            };
                            ui.add(
                                e::Label::new(
                                    R::new(scene.title.clone())
                                        .strong()
                                        .color(title_color),
                                )
                                .truncate(),
                            )
                            .on_hover_text(scene.title.clone());
                            ui.colored_label(
                                status_color(scene.status),
                                scene.status.label(),
                            );
                        });
                        let mut stats = format!(
                            "来源顺序 {} · 新增 {} 块 · 更新 {} 块 · 无变化 {} 块 · 删除风险 {} 块",
                            scene.order,
                            scene.added_blocks,
                            scene.updated_blocks,
                            scene.unchanged_blocks,
                            scene.removed_blocks,
                        );
                        if scene.mapping_changed {
                            stats.push_str(" · 映射更新");
                        }
                        if scene.visual_notes > 0 {
                            stats.push_str(&format!(" · 画面提示 {} 条不导入", scene.visual_notes));
                        }
                        ui.weak(stats);
                        if let Some(reason) = &scene.skip_reason {
                            ui.add(
                                e::Label::new(
                                    R::new(format!("跳过：{reason}"))
                                        .size(12.)
                                        .color(appearance::MUTED),
                                )
                                .wrap(),
                            );
                        }
                    }
                });
            });
        }
    }
}

fn actors_tab(ui: &mut Ui, plan: &PreparedImport, state: &State, edits: &mut Vec<Edit>) {
    let project = &state.snapshot.project;
    if plan.actors.is_empty() {
        ui.weak("来源剧本设计没有人物。");
        return;
    }
    ui.add(
        e::Label::new(
            R::new("按姓名、别名和工程关联推荐，优先复用已有角色。选择后需确认导入；阶段仅供上场参考，不会自动布景。")
                .size(12.)
                .color(appearance::MUTED),
        )
        .wrap(),
    );
    let project_actors = project_actor_list(project);
    for actor in &plan.actors {
        ui.add_space(5.);
        ui.push_id(("sp04-actor", &actor.source_character_id), |ui| {
            ui.group(|ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(R::new(actor.source_name.clone()).strong());
                    if actor.used {
                        ui.colored_label(appearance::ACCENT, "本批使用");
                    }
                    if actor.missing {
                        ui.colored_label(C::LIGHT_RED, "映射目标不存在");
                    }
                });
                ui.add(
                    e::Label::new(
                        R::new(format!("设计人物 ID：{}", actor.source_character_id))
                            .size(11.)
                            .color(appearance::MUTED),
                    )
                    .truncate(),
                );
                ui.horizontal(|ui| {
                    ui.label("工程人物：");
                    let mut target = actor.project_actor_id.clone();
                    let mut picked = false;
                    e::ComboBox::from_id_salt((
                        "sp04-actor-target",
                        &actor.source_character_id,
                    ))
                    .width(280.)
                    .selected_text(state.matches.label(&target).unwrap_or_else(|| actor_choice_label(&target, &project_actors)))
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_value(&mut target, None, "未选角")
                            .changed()
                        {
                            picked = true;
                        }
                        for (id, label) in &project_actors {
                            if ui
                                .selectable_value(&mut target, Some(id.clone()), label)
                                .changed()
                            {
                                picked = true;
                            }
                        }
                    });
                    if picked {
                        edits.push(Edit::Actor {
                            id: actor.source_character_id.clone(),
                            target,
                        });
                    }
                });
                ui.add(
                    e::Label::new(
                        R::new(format!(
                            "现有模型：{}",
                            if actor.models.is_empty() {
                                "无".to_owned()
                            } else {
                                actor.models.join("、")
                            }
                        ))
                        .size(12.)
                        .color(appearance::MUTED),
                    )
                    .wrap(),
                );
                ui.add(
                    e::Label::new(
                        R::new(format!("音色绑定：{}", actor.voice))
                            .size(12.)
                            .color(appearance::MUTED),
                    )
                    .wrap(),
                );
                if !actor.same_name.is_empty() {
                    ui.add(
                        e::Label::new(
                            R::new(format!(
                                "同名工程人物候选（需手动选择）：{}",
                                actor.same_name.join("、")
                            ))
                            .size(12.)
                            .color(appearance::MUTED),
                        )
                        .wrap(),
                    );
                }
                state.matches.show(ui, actor, state, edits);
                if let Some(issue) = &actor.issue {
                    ui.add(
                        e::Label::new(
                            R::new(issue.clone())
                                .size(12.)
                                .color(if actor.missing {
                                    C::LIGHT_RED
                                } else {
                                    C::YELLOW
                                }),
                        )
                        .wrap(),
                    );
                }
            });
        });
    }
}

fn changes_tab(ui: &mut Ui, plan: &PreparedImport) {
    if plan.changes.is_empty() {
        ui.weak("没有对白、旁白或标题变化。");
        return;
    }
    for (index, change) in plan.changes.iter().enumerate() {
        ui.push_id(("sp04-change", index), |ui| {
            ui.group(|ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.strong(change.kind.label());
                    ui.label(&change.label);
                    ui.add(e::Label::new(R::new(&change.scene_title).size(12.)).truncate())
                        .on_hover_text(format!("来源场次：{}", change.source_scene_id));
                });
                if !change.before.is_empty() {
                    ui.add(
                        e::Label::new(
                            R::new(format!("之前：{}", change.before)).size(12.),
                        )
                        .wrap(),
                    );
                }
                if !change.after.is_empty() {
                    ui.add(
                        e::Label::new(
                            R::new(format!("之后：{}", change.after)).size(12.),
                        )
                        .wrap(),
                    );
                }
                if let Some(key) = &change.block_key {
                    ui.add(
                        e::Label::new(
                            R::new(format!("块：{key}"))
                                .size(11.)
                                .color(appearance::MUTED),
                        )
                        .truncate(),
                    );
                }
                if !change.note.is_empty() {
                    ui.add(
                        e::Label::new(
                            R::new(change.note.clone())
                                .size(11.)
                                .color(appearance::MUTED),
                        )
                        .wrap(),
                    );
                }
            });
        });
    }
}

fn risks_tab(ui: &mut Ui, plan: &PreparedImport) {
    if plan.issues.is_empty() {
        ui.weak("没有发现配音、口型、字幕或人工修改风险。");
        return;
    }
    let mut issues = plan.issues.iter().collect::<Vec<_>>();
    issues.sort_by_key(|issue| match issue.severity {
        IssueSeverity::Blocking => 0,
        IssueSeverity::Warning => 1,
        IssueSeverity::Info => 2,
    });
    for (index, issue) in issues.into_iter().enumerate() {
        ui.push_id(("sp04-issue", index), |ui| {
            ui.group(|ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(
                        severity_color(issue.severity),
                        issue.severity.label(),
                    );
                    ui.strong(issue.category);
                });
                ui.add(
                    e::Label::new(
                        R::new(issue.summary.clone())
                            .size(12.)
                            .color(severity_color(issue.severity)),
                    )
                    .wrap(),
                );
                if !issue.detail.is_empty() {
                    ui.add(
                        e::Label::new(
                            R::new(issue.detail.clone())
                                .size(12.)
                                .color(appearance::MUTED),
                        )
                        .wrap(),
                    );
                }
                if let Some(key) = &issue.block_key {
                    ui.add(
                        e::Label::new(
                            R::new(format!("块：{key}"))
                                .size(11.)
                                .color(appearance::MUTED),
                        )
                        .truncate(),
                    );
                }
                if issue.source_scene_id.is_some() || issue.project_scene_id.is_some() {
                    let source = issue
                        .source_scene_id
                        .as_deref()
                        .unwrap_or("未映射");
                    let project = issue
                        .project_scene_id
                        .as_deref()
                        .unwrap_or("未映射");
                    ui.add(
                        e::Label::new(
                            R::new(format!("来源场次：{source} · 工程场景：{project}"))
                                .size(11.)
                                .color(appearance::MUTED),
                        )
                        .truncate(),
                    )
                    .on_hover_text(format!("来源场次：{source} · 工程场景：{project}"));
                }
            });
        });
    }
}

fn display_path(path: &Path) -> String {
    let text = path.display().to_string();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
}

fn status_color(status: ScenePrecheck) -> C {
    match status {
        ScenePrecheck::New => MINT,
        ScenePrecheck::Update => appearance::ACCENT,
        ScenePrecheck::Conflict => C::LIGHT_RED,
        ScenePrecheck::Unchanged | ScenePrecheck::Skip | ScenePrecheck::NotSelected => {
            appearance::MUTED
        }
    }
}

fn severity_color(severity: IssueSeverity) -> C {
    match severity {
        IssueSeverity::Blocking => C::LIGHT_RED,
        IssueSeverity::Warning => C::YELLOW,
        IssueSeverity::Info => appearance::MUTED,
    }
}

fn project_episode_list(project: &V) -> Vec<(String, String)> {
    arr(project, "episodes")
        .iter()
        .filter_map(|episode| {
            let id = episode["id"].as_str()?.to_owned();
            let name = episode["name"].as_str().unwrap_or("");
            let number = episode["episodeNumber"].as_u64().unwrap_or(0);
            let label = if name.is_empty() {
                format!("第 {number} 集")
            } else {
                format!("第 {number} 集 · {name}")
            };
            Some((id, label))
        })
        .collect()
}

fn project_actor_list(project: &V) -> Vec<(String, String)> {
    arr(project, "actors")
        .iter()
        .filter_map(|actor| {
            let id = actor["id"].as_str()?.to_owned();
            let name = actor["name"].as_str().unwrap_or_default();
            let name = if name.is_empty() {
                id.clone()
            } else {
                name.to_owned()
            };
            Some((id.clone(), format!("{name} · {id}")))
        })
        .collect()
}

fn actor_choice_label(target: &Option<String>, actors: &[(String, String)]) -> String {
    let Some(id) = target else {
        return "未选角".into();
    };
    actors
        .iter()
        .find(|(candidate, _)| candidate == id)
        .map(|(_, label)| label.clone())
        .unwrap_or_else(|| format!("映射不存在 · {id}"))
}

fn workbench_executable() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "screenplay.exe"
    } else {
        "screenplay"
    };
    let path = std::env::current_exe().ok()?.parent()?.join(name);
    path.is_file().then_some(path)
}

impl Studio {
    pub(super) fn workbench_available() -> bool {
        workbench_executable().is_some()
    }

    pub(super) fn start_workbench(&mut self, open: Option<PathBuf>) -> Result<()> {
        let exe = workbench_executable().context("未找到 screenplay.exe")?;
        let mut command = std::process::Command::new(exe);
        if let Some(path) = open {
            command.arg("--open").arg(path);
        }
        if !self.doc.path.as_os_str().is_empty() {
            command.arg("--project").arg(&self.doc.path);
        }
        command.spawn().context("无法启动动画剧本工作台")?;
        self.status = "已启动动画剧本工作台".into();
        Ok(())
    }

    pub(super) fn pick_screenplay_import(&mut self) -> Result<()> {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("剧本设计", &["aascript"])
            .pick_file()
        {
            self.begin_screenplay_import(path)?;
        }
        Ok(())
    }

    pub(super) fn begin_screenplay_import(&mut self, path: PathBuf) -> Result<()> {
        ensure!(
            self.import_screenplay.is_none(),
            "已有剧本设计导入预览在进行"
        );
        ensure!(self.worker.is_none(), "请等待当前任务完成");
        ensure!(self.importing.is_none(), "请先完成素材导入");
        ensure!(!self.chat.busy(), "请等待当前任务完成");
        ensure!(!self.source_editor.active(), "请先结束当前源文件编辑");
        ensure!(!self.doc.p.is_null(), "请先打开动画工程");
        ensure!(!self.doc.path.as_os_str().is_empty(), "当前工程没有文件路径");
        let snapshot = self.doc.screenplay_snapshot();
        self.import_screenplay = Some(State::start(
            path,
            snapshot,
            self.doc.import_only,
            Tab::Scenes,
        ));
        self.status = "正在读取剧本设计…".into();
        Ok(())
    }

    pub(super) fn screenplay_import_dialog(&mut self, ui: &mut Ui) -> Result<()> {
        let Some(mut state) = self.import_screenplay.take() else {
            return Ok(());
        };
        state.poll();
        if let Some(rx) = &state.copying {
            let result = match rx.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => {
                    e::Modal::new(e::Id::unique("screenplay-copy-cast")).show(ui.ctx(), |ui| {
                        ui.spinner();
                        ui.label("正在校验并复制库人物及模型…");
                    });
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(80));
                    self.import_screenplay = Some(state);
                    return Ok(());
                }
                Err(_) => Err(anyhow::anyhow!("素材复制任务异常结束")),
            };
            state.copying = None;
            match result {
                Ok(plan) => {
                    for actor in &plan.actors {
                        state.options.actors.insert(actor.source_character_id.clone(),actor.project_actor_id.clone());
                    }
                    state.plan = Some(plan);
                    state.matches = Matches::default();
                    self.import_screenplay = Some(state);
                    self.confirm_screenplay_import();
                    return Ok(());
                }
                Err(error) => {
                    state.error = Some(format!("{error:#}"));
                    state.stale = true;
                }
            }
        }
        let screen = ui.ctx().content_rect();
        let width = (screen.width() - 80.).clamp(560., 920.);
        let scroll_height = (screen.height() - 250.).max(160.);
        let mut intent = Intent::None;
        let mut edits = Vec::new();
        {
            let modal = e::Modal::new(e::Id::unique("sp04-screenplay-import"))
                .frame(e::Frame::window(&ui.ctx().global_style()))
                .show(ui.ctx(), |ui| {
                    ui.set_width(width);
                    state.ui(ui, scroll_height, &mut intent, &mut edits);
                });
            if modal.should_close() {
                intent = Intent::Cancel;
            }
        }
        if state.loading() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(80));
        }
        if !matches!(intent, Intent::Cancel | Intent::Refresh) {
            let changed = !edits.is_empty();
            state.apply_changes(edits);
            if changed {
                ui.ctx().request_repaint();
            }
        }
        match intent {
            Intent::None => {
                self.import_screenplay = Some(state);
            }
            Intent::Cancel => {
                self.status = "已取消导入预览".into();
            }
            Intent::Refresh => {
                let snapshot = self.doc.screenplay_snapshot();
                let import_only = self.doc.import_only;
                let path = state.path;
                self.import_screenplay =
                    Some(State::start(path, snapshot, import_only, state.tab));
                self.status = "正在刷新剧本设计预览…".into();
            }
            Intent::Confirm => {
                self.import_screenplay = Some(state);
                self.confirm_screenplay_import();
            }
        }
        Ok(())
    }

    fn confirm_screenplay_import(&mut self) {
        let Some(mut state) = self.import_screenplay.take() else {
            return;
        };
        if state.stale || state.loading() || state.import_only {
            self.import_screenplay = Some(state);
            return;
        }
        let Some(plan) = state.plan.as_ref() else {
            self.import_screenplay = Some(state);
            return;
        };
        if !plan.can_apply {
            self.import_screenplay = Some(state);
            return;
        }
        if let Err(error) = screenplay::verify_source_unchanged(plan) {
            state.error = Some(format!("{error:#}"));
            state.stale = true;
            self.import_screenplay = Some(state);
            return;
        }
        if state.matches.count(&state.options) > 0 {
            if self.doc.path != state.snapshot.path
                || crate::project::document::project_hash(&self.doc.p) != state.snapshot.current_hash
            {
                state.stale = true;
                state.error = Some("工程已变化，请刷新后再复制人物".into());
                self.import_screenplay = Some(state);
                return;
            }
            let Some(source) = state.source.clone() else {
                self.import_screenplay = Some(state);
                return;
            };
            let matches = state.matches.clone();
            let options = state.options.clone();
            let snapshot = state.snapshot.clone();
            let (tx,rx) = mpsc::channel();
            state.copying = Some(rx);
            std::thread::spawn(move || {
                let result = crate::project::personal::Store::current().and_then(|db| {
                    matches.materialize(&db,snapshot,&source,options)
                });
                let _ = tx.send(result);
            });
            self.import_screenplay = Some(state);
            return;
        }
        let path = plan.project_path.clone();
        let current = plan.project_hash.clone();
        let base = plan.project_base_hash.clone();
        let candidate = plan.candidate.clone();
        let focus = plan.focus_scene_id.clone();
        let source_title = plan.source_title.clone();
        let changes = plan.changes.len();
        let title = if source_title.trim().is_empty() {
            "剧本设计".to_owned()
        } else {
            source_title
        };
        match self.doc.commit_screenplay_import(&path, &current, &base, candidate) {
            Ok(()) => {
                self.stop();
                self.reset();
                if let Some(view) = &mut self.view {
                    view.stage.clear();
                }
                self.setup = false;
                self.time = 0.;
                if let Some(focus) = focus {
                    self.select_scene_by_id(&focus);
                }
                self.workspace.request(PanelId::Script);
                self.status = format!("已从「{title}」导入 {changes} 项变化");
            }
            Err(error) => {
                state.error = Some(format!("{error:#}"));
                state.stale = true;
                self.import_screenplay = Some(state);
                self.status = "剧本设计导入未提交，请刷新预览".into();
            }
        }
    }

    fn select_scene_by_id(&mut self, id: &str) {
        let found = arr(&self.doc.p, "episodes")
            .iter()
            .enumerate()
            .find_map(|(episode_index, episode)| {
                arr(episode, "scenes")
                    .iter()
                    .position(|scene| scene["id"] == id)
                    .map(|scene_index| (episode_index, scene_index))
            });
        if let Some((episode, scene)) = found {
            self.doc.select(episode, scene);
        }
    }

    #[cfg(feature = "smoke-sp04")]
    pub(super) fn sp04_smoke(&mut self) {
        let Some(mode) = std::env::var("ANIMATION_AGENT_SMOKE").ok() else {
            return;
        };
        let Some(mode) = mode.strip_prefix("sp04-") else {
            return;
        };
        match mode {
            "scenes" | "actors" | "changes" | "risks" => {
                let tab = match mode {
                    "scenes" => Tab::Scenes,
                    "actors" => Tab::Actors,
                    "changes" => Tab::Changes,
                    _ => Tab::Risks,
                };
                if let Some(state) = self.import_screenplay.as_mut()
                    && state.plan.is_some()
                    && !state.loading()
                {
                    state.tab = tab;
                    self.sp04_capture_ready = true;
                }
            }
            "workbench" => {
                if !self.sp04_applied {
                    self.sp04_applied = true;
                    if let Err(error) = self.start_workbench(None) {
                        self.status = format!("{error:#}");
                    }
                    self.sp04_capture_ready = true;
                }
            }
            "applied" => {
                if self.sp04_applied {
                    if self.import_screenplay.is_none() {
                        self.sp04_capture_ready = true;
                    }
                    return;
                }
                let ready = self
                    .import_screenplay
                    .as_ref()
                    .and_then(|state| state.plan.as_ref())
                    .is_some_and(|plan| plan.can_apply);
                if ready {
                    self.sp04_applied = true;
                    self.confirm_screenplay_import();
                    if self.import_screenplay.is_none() {
                        self.sp04_capture_ready = true;
                    }
                }
            }
            "undo" | "redo" => {
                if !self.sp04_applied {
                    let ready = self
                        .import_screenplay
                        .as_ref()
                        .and_then(|state| state.plan.as_ref())
                        .is_some_and(|plan| plan.can_apply);
                    if ready {
                        self.sp04_applied = true;
                        self.confirm_screenplay_import();
                    }
                } else if !self.sp04_undo_done {
                    self.sp04_undo_done = true;
                    let _ = super::commands::Command::Undo.run(self);
                    if mode == "undo" {
                        self.sp04_capture_ready = true;
                    }
                } else if mode == "redo" && !self.sp04_capture_ready {
                    let _ = super::commands::Command::Redo.run(self);
                    self.sp04_capture_ready = true;
                }
            }
            _ => {}
        }
    }
}
