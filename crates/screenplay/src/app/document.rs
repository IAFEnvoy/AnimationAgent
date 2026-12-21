use super::*;

impl ScreenplayApp {
    pub(super) fn open_path(&mut self, path: &Path) {
        if let Some(current) = self.session.as_ref().and_then(|session| session.path())
            && same_file(current, path)
        {
            return;
        }
        // Keep the current document and its write lock until the replacement is valid.
        match ScriptSession::open(path) {
            Ok(mut session) => {
                let mut recovery_note = None;
                match wf::recover_interrupted(session.document()) {
                    Ok((recovered, changed)) => {
                        if changed {
                            let recovery = format!(
                                "检测到上次中断的创作任务，已恢复到安全暂停状态，未自动发起请求。"
                            );
                            if session.is_read_only() {
                                *session.document_mut() = recovered;
                                recovery_note = Some(format!(
                                    "{recovery} 当前文档为只读，恢复状态未写回文件。"
                                ));
                            } else {
                                let fallback = recovered.clone();
                                match session.commit_prepared(recovered) {
                                    Ok(()) => recovery_note = Some(recovery),
                                    Err(error) => {
                                        *session.document_mut() = fallback;
                                        recovery_note = Some(format!(
                                            "{recovery} 但保存恢复检查点失败：{error:#}；未自动请求模型。"
                                        ));
                                    }
                                }
                            }
                        }
                    }
                    Err(error) => {
                        recovery_note = Some(format!(
                            "检测到未结束的创作任务，但恢复失败：{error}；不会自动发起请求。"
                        ));
                    }
                }
                let read_only = session.is_read_only();
                let read_only_reason = session.read_only_reason().map(str::to_owned);
                let document_id = session.document().header().id.clone();
                self.workflow.forget_active();
                self.workflow.set_current_key(&document_id);
                self.selection = Selection::Story;
                self.dirty = false;
                self.selected_text = None;
                self.selected_text_chars = 0;
                self.selected_text_truncated = false;
                self.new_dialog = None;
                self.workflow_confirm = None;
                self.workflow_notice = recovery_note.clone();
                self.create_settings_open = false;
                self.status = if read_only {
                    format!(
                        "{} · {}",
                        read_only_reason
                            .as_deref()
                            .unwrap_or("只读：另一个窗口正在编辑"),
                        path.display()
                    )
                } else {
                    format!("已打开 {}", path.display())
                };
                if let Some(note) = recovery_note {
                    self.status = format!("{note} · {}", path.display());
                }
                self.session = Some(session);
                self.reset_library_for_document();
                self.startup_error = None;
            }
            Err(error) => {
                self.error = Some(format!("无法打开剧本：{error:#}"));
                self.startup_error = Some(format!("{error:#}"));
            }
        }
    }

    pub(super) fn request_new(&mut self) {
        if self.dirty && self.session.is_some() {
            self.confirm = Some(Confirm {
                action: PendingAction::New,
            });
        } else {
            self.after_unsaved(PendingAction::New);
        }
    }

    fn request_open(&mut self, path: PathBuf) {
        if self.dirty && self.session.is_some() {
            self.confirm = Some(Confirm {
                action: PendingAction::Open(path),
            });
        } else {
            self.after_unsaved(PendingAction::Open(path));
        }
    }

    pub(super) fn pick_open(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("AnimationAgent 剧本", &["aascript"])
            .pick_file()
        {
            self.request_open(path);
        }
    }

    pub(super) fn request_close(&mut self, ctx: &e::Context) {
        if self.dirty && self.session.is_some() {
            self.confirm = Some(Confirm {
                action: PendingAction::Close,
            });
        } else {
            self.force_close = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    pub(super) fn save_current(&mut self) -> Result<bool> {
        let Some(session) = self.session.as_ref() else {
            return Ok(false);
        };
        if session.is_read_only() {
            bail!(
                "{}",
                session
                    .read_only_reason()
                    .unwrap_or("当前文档是只读的，请另存为")
            );
        }
        let needs_path = session.path().is_none();
        if needs_path {
            return self.save_as_dialog();
        }
        let path = session
            .path()
            .map(Path::to_path_buf)
            .context("文档尚未保存")?;
        self.session.as_mut().expect("session checked").save()?;
        self.dirty = false;
        self.status = format!("已保存 {}", path.display());
        Ok(true)
    }

    pub(super) fn save_as_dialog(&mut self) -> Result<bool> {
        let Some(session) = self.session.as_ref() else {
            return Ok(false);
        };
        let title = session.document().title().to_owned();
        let mut path = rfd::FileDialog::new()
            .add_filter("AnimationAgent 剧本", &["aascript"])
            .set_file_name(format!("{}.aascript", safe_file_stem(&title)))
            .save_file();
        let Some(mut path) = path.take() else {
            return Ok(false);
        };
        if !path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("aascript"))
        {
            path.set_extension("aascript");
        }
        self.session
            .as_mut()
            .expect("session checked")
            .save_as(&path)?;
        self.dirty = false;
        self.status = format!("已保存 {}", path.display());
        Ok(true)
    }

    pub(super) fn after_unsaved(&mut self, action: PendingAction) {
        match action {
            PendingAction::Close => {
                self.workflow.forget_active();
                self.session = None;
                self.library.reset_for_document();
                self.dirty = false;
                self.selected_text = None;
                self.selected_text_chars = 0;
                self.selected_text_truncated = false;
                self.force_close = true;
                // Closing is requested by the viewport command in `show_confirm`.
            }
            PendingAction::New => {
                self.workflow.forget_active();
                self.workflow.set_current_key("");
                self.workflow_notice = None;
                self.workflow_confirm = None;
                self.agent_mode = AgentMode::Chat;
                self.session = None;
                self.library.reset_for_document();
                self.dirty = false;
                self.selected_text = None;
                self.selected_text_chars = 0;
                self.selected_text_truncated = false;
                self.selection = Selection::Story;
                self.new_dialog = Some(NewScript::default());
                self.status = "新建剧本".into();
            }
            PendingAction::Open(path) => self.open_path(&path),
        }
    }

    pub(super) fn create_from_form(&mut self, form: &NewScript) -> Result<()> {
        let title = form.title.trim();
        ensure!(!title.is_empty(), "请填写剧本标题");
        if form.kind == InputKind::Novel {
            ensure!(form.source_path.is_some(), "小说模式需要选择来源文件");
        } else {
            ensure!(!form.brief.trim().is_empty(), "请填写原始创意或故事描述");
        }
        let mut document = Aascript::new(title, form.kind);
        document.header_mut().input.brief = form.brief.trim().into();
        document.header_mut().input.target = TargetSpec {
            episodes: (form.target_episodes > 0).then_some(form.target_episodes),
            scenes: (form.target_scenes > 0).then_some(form.target_scenes),
            audience: form.audience.trim().into(),
            ..Default::default()
        };
        for line in form
            .constraints
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
        {
            document.add_constraint(line);
        }
        for line in form
            .style
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
        {
            document.add_style_rule(line);
        }
        if let Some(path) = &form.source_path
            && form.kind == InputKind::Novel
        {
            let fingerprint = fingerprint_file(path)?;
            document.attach_external_source(path, &fingerprint)?;
        }
        let document_id = document.header().id.clone();
        self.session = Some(ScriptSession::new(document));
        self.library.reset_for_document();
        self.workflow.forget_active();
        self.workflow.set_current_key(&document_id);
        self.workflow_confirm = None;
        self.workflow_notice = None;
        self.agent_mode = AgentMode::Chat;
        self.mark_edited();
        self.selection = Selection::Input;
        self.new_dialog = None;
        self.startup_error = None;
        self.status = "已创建剧本，尚未保存".into();
        Ok(())
    }

    pub(super) fn add_character(&mut self) {
        if let Some(session) = self.session.as_mut() {
            let id = session.document_mut().add_character("新人物");
            self.selection = Selection::Character(id);
            self.mark_edited();
            self.status = "已添加人物".into();
        }
    }

    pub(super) fn add_episode(&mut self) {
        if let Some(session) = self.session.as_mut() {
            match session.document_mut().add_episode("新分集") {
                Ok(id) => {
                    self.selection = Selection::Episode(id);
                    self.mark_edited();
                    self.status = "已添加分集".into();
                }
                Err(error) => self.status = format!("{error:#}"),
            }
        }
    }

    pub(super) fn add_relation(&mut self) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let doc = session.document();
        let characters = doc.entities.characters.as_slice();
        let scene = doc.scenes.iter().min_by_key(|scene| scene.order);
        let (Some(from), Some(to), Some(scene)) = (characters.first(), characters.get(1), scene)
        else {
            self.status = "请先创建两个人物和一个场次".into();
            return;
        };
        let from = from.id.clone();
        let to = to.id.clone();
        let scene = scene.id.clone();
        if let Some(session) = self.session.as_mut() {
            match session
                .document_mut()
                .add_relation(&from, &to, "关系", "", &scene)
            {
                Ok(id) => {
                    self.selection = Selection::Relation(id);
                    self.mark_edited();
                    self.status = "已添加关系".into();
                }
                Err(error) => self.status = format!("{error:#}"),
            }
        }
    }

    pub(super) fn validate_document(&mut self) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        session.document_mut().sync_script_index();
        match session.document().validate() {
            Ok(()) => self.status = "文档校验通过".into(),
            Err(error) => {
                self.error = Some(format!("文档校验失败：{error:#}"));
            }
        }
    }

    pub(super) fn mark_edited(&mut self) {
        self.dirty = true;
        self.doc_epoch = self.doc_epoch.wrapping_add(1);
        self.clear_selected_text();
    }

    pub(super) fn clear_selected_text(&mut self) {
        self.selected_text = None;
        self.selected_text_chars = 0;
        self.selected_text_truncated = false;
        if self.chats.current().preference == ContextPreference::Selection {
            self.chats.current_mut().preference = ContextPreference::Auto;
        }
    }

    pub(super) fn repair_selection(&mut self) {
        let valid = match (&self.selection, self.session.as_ref()) {
            (Selection::Input | Selection::Story | Selection::World, _) => true,
            (Selection::Character(id), Some(session)) => session.document().character(id).is_some(),
            (Selection::Relation(id), Some(session)) => session
                .document()
                .relations
                .relations
                .iter()
                .any(|relation| &relation.id == id),
            (Selection::Source(id), Some(session)) => session
                .document()
                .sources
                .materials
                .iter()
                .any(|source| &source.id == id),
            (Selection::Episode(id), Some(session)) => session.document().episode(id).is_some(),
            (Selection::Scene(id), Some(session)) => session.document().scene(id).is_some(),
            _ => false,
        };
        if !valid {
            self.selection = Selection::Story;
        }
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn safe_file_stem(title: &str) -> String {
    let mut stem = title
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect::<String>();
    stem = stem.trim_matches(['.', ' ']).to_owned();
    if stem.is_empty() {
        stem = "未命名剧本".into();
    }
    stem
}
