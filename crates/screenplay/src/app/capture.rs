use super::*;

impl ScreenplayApp {
    pub(super) fn apply_smoke_view(&mut self) {
        let Some(view) = self.smoke_view.clone() else {
            return;
        };
        match view.as_str() {
            "new" => self.new_dialog = Some(NewScript::default()),
            "character" => {
                if let Some(id) = self
                    .session
                    .as_ref()
                    .and_then(|session| session.document().entities.characters.first())
                    .map(|character| character.id.clone())
                {
                    self.selection = Selection::Character(id);
                }
            }
            "scene" => {
                if let Some(id) = self
                    .session
                    .as_ref()
                    .and_then(|session| {
                        session
                            .document()
                            .scenes
                            .iter()
                            .min_by_key(|scene| scene.order)
                    })
                    .map(|scene| scene.id.clone())
                {
                    self.selection = Selection::Scene(id);
                }
            }
            "episode" => {
                if let Some(id) = self
                    .session
                    .as_ref()
                    .and_then(|session| session.document().header().episodes.first())
                    .map(|episode| episode.id.clone())
                {
                    self.selection = Selection::Episode(id);
                }
            }
            "relation" => {
                if let Some(id) = self
                    .session
                    .as_ref()
                    .and_then(|session| session.document().relations.relations.first())
                    .map(|relation| relation.id.clone())
                {
                    self.selection = Selection::Relation(id);
                }
            }
            "source" => {
                if let Some(id) = self
                    .session
                    .as_ref()
                    .and_then(|session| session.document().sources.materials.first())
                    .map(|source| source.id.clone())
                {
                    self.selection = Selection::Source(id);
                }
            }
            "input" => self.selection = Selection::Input,
            "world" => self.selection = Selection::World,
            "story" => self.selection = Selection::Story,
            #[cfg(feature = "smoke-index")]
            "library" | "chapters" | "preview" | "evidence" | "consent" | "material-progress"
            | "source-change" | "missing" | "incremental" => {
                self.left_tab = LeftTab::Library;
                self.agent_mode = AgentMode::Create;
                self.smoke_index_view = Some(view.clone());
            }
            "about" => self.about_open = true,
            #[cfg(feature = "smoke-handoff")]
            "handoff" => self.request_handoff(),
            #[cfg(feature = "smoke-handoff")]
            "handoff-send" => self.smoke_send_handoff(),
            _ => {}
        }
    }

    #[cfg(feature = "smoke-chat")]
    pub(super) fn smoke_chat(&mut self, ctx: &e::Context) {
        let Some(question) = self.smoke_ask.clone() else {
            return;
        };
        if !self.smoke_started {
            if self.chats.usable_capability().is_none() || self.chats.has_pending() {
                return;
            }
            if self.chats.current_key() != self.current_document_key() {
                self.sync_chat_document(ctx);
            }
            if !matches!(self.selection, Selection::Scene(_))
                && let Some(id) = self
                    .session
                    .as_ref()
                    .and_then(|session| {
                        session
                            .document()
                            .scenes
                            .iter()
                            .min_by_key(|scene| scene.order)
                    })
                    .map(|scene| scene.id.clone())
            {
                self.selection = Selection::Scene(id);
            }
            self.chats.current_mut().draft = question;
            self.chat_send_requested = true;
            self.smoke_started = true;
            self.smoke_started_at = Some(std::time::Instant::now());
            return;
        }
        let elapsed = self
            .smoke_started_at
            .map(|start| start.elapsed())
            .unwrap_or_default();
        if !self.smoke_stop_requested
            && self
                .smoke_stop_after_ms
                .is_some_and(|millis| elapsed >= std::time::Duration::from_millis(millis))
            && self.chats.request_stop(ctx)
        {
            self.smoke_stop_requested = true;
        }
        if self.smoke_stop_requested
            && !self.chats.has_pending()
            && !self.smoke_after_stop_sent
            && let Some(question) = self.smoke_after_stop.clone()
        {
            self.chats.current_mut().draft = question;
            self.chat_send_requested = true;
            self.smoke_after_stop_sent = true;
        }
        if !self.smoke_switch_done
            && self
                .smoke_switch_after_ms
                .is_some_and(|millis| elapsed >= std::time::Duration::from_millis(millis))
            && let Some(path) = self.smoke_switch_to.clone()
        {
            self.smoke_switch_done = true;
            self.open_path(&path);
        }
    }

    #[cfg(feature = "smoke-workflow")]
    pub(super) fn smoke_workflow(&mut self, ctx: &e::Context) {
        #[cfg(feature = "smoke-index")]
        if !self.smoke_index_ready_for_workflow() {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
            return;
        }
        if self.smoke_workflow_resume && !self.smoke_workflow_resumed {
            let Some(session) = self.session.as_ref() else {
                return;
            };
            if session.document().header().workflow.phase != WorkflowPhase::Paused
                || self.workflow.has_active()
            {
                return;
            }
            if !self.workflow_capability_ok() {
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
                return;
            }
            self.smoke_workflow_resumed = true;
            self.handle_workflow_ui_action(WorkflowUiAction::Resume, ctx);
            return;
        }
        if !self.smoke_workflow_start || self.smoke_workflow_started {
            // The first call may only start background source verification.
            // Once its event opens the real confirmation, auto-confirm just
            // as before; no request is sent before that point.
            if self.smoke_workflow_auto_confirm
                && self.workflow_confirm.is_some()
                && !self.workflow.has_active()
            {
                self.workflow_confirm = None;
                self.begin_workflow(ctx);
            }
            return;
        }
        let Some(session) = self.session.as_ref() else {
            return;
        };
        if session.document().header().workflow.phase != WorkflowPhase::Idle
            || self.workflow.has_active()
            || self.workflow_confirm.is_some()
        {
            return;
        }
        if !self.workflow_capability_ok() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
            return;
        }
        self.smoke_workflow_started = true;
        self.request_workflow_start(ctx);
        if self.smoke_workflow_auto_confirm
            && matches!(self.workflow_confirm, Some(WorkflowConfirm::Start { .. }))
        {
            self.workflow_confirm = None;
            self.begin_workflow(ctx);
        }
    }

    pub(super) fn capture(&mut self, ctx: &e::Context) {
        let Some(path) = self.capture_path.clone() else {
            return;
        };
        #[cfg(feature = "smoke-index")]
        if self.smoke_index_wait_idle && self.library.running() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            return;
        }
        if self.capture_wait_complete {
            let completed = self.session.as_ref().is_some_and(|session| {
                matches!(
                    session.document().header().workflow.phase,
                    WorkflowPhase::Completed
                        | WorkflowPhase::Failed
                        | WorkflowPhase::Cancelled
                )
            });
            if !completed {
                ctx.request_repaint_after(std::time::Duration::from_millis(60));
                return;
            }
        }
        if let Some(when) = self.capture_when.as_deref() {
            let ready = match when {
                "material-progress" => {
                    self.library.material_running() && self.library.material.done >= 2
                }
                "verify-progress" => self.library.verify.as_ref().is_some_and(|verify| {
                    verify.done_bytes > 0 && verify.done_bytes < verify.total_bytes
                }),
                "summary-l1-progress" => {
                    self.library.material_running()
                        && self.library.material.level == 1
                        && self.library.material.level_done >= 1
                }
                "summary-l2-progress" => {
                    self.library.material_running()
                        && self.library.material.level == 2
                        && self.library.material.level_done >= 1
                }
                "summary-l3-progress" => {
                    self.library.material_running()
                        && self.library.material.level >= 3
                        && self.library.material.level_done >= 1
                }
                "material-paused" => {
                    self.library.material_running()
                        && self.library.paused.load(Ordering::SeqCst)
                        && self.library.material.level >= 1
                        && self.library.material.level_done >= 1
                }
                "material-cancelled" => {
                    !self.library.material_running()
                        && self
                            .library
                            .notice
                            .as_deref()
                            .is_some_and(|notice| notice.contains("取消"))
                }
                "material-failed" => {
                    !self.library.material_running() && self.library.material.failed > 0
                }
                "local-progress" => {
                    self.library.local_running() && self.library.progress_done > 0
                }
                "workflow-progress" => {
                    self.workflow.has_active()
                        || self
                            .session
                            .as_ref()
                            .is_some_and(|session| {
                                session.document().header().workflow.phase
                                    != WorkflowPhase::Idle
                                    && session.document().header().workflow.phase
                                        != WorkflowPhase::Completed
                            })
                }
                _ => true,
            };
            if !ready {
                ctx.request_repaint_after(std::time::Duration::from_millis(40));
                return;
            }
        }
        if self.capture_done.load(Ordering::SeqCst) {
            if self.capture_exit && !self.force_close {
                self.force_close = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            return;
        }
        if !self.capture_requested {
            if ctx.cumulative_frame_nr() >= self.capture_frame {
                self.capture_requested = true;
                let done = self.capture_done.clone();
                ctx.request_screenshot(move |image| {
                    if let Some(parent) = path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    if let Err(error) = save_screenshot(&path, &image) {
                        eprintln!("无法保存工作台截图 {}：{error:#}", path.display());
                    }
                    done.store(true, Ordering::SeqCst);
                });
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        } else {
            // The screenshot callback does not itself request another egui pass.
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }
    }
}

fn save_screenshot(path: &Path, image: &e::ColorImage) -> Result<()> {
    let file =
        File::create(path).with_context(|| format!("无法创建截图文件：{}", path.display()))?;
    let mut encoder = png::Encoder::new(
        BufWriter::new(file),
        image.width() as u32,
        image.height() as u32,
    );
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().context("无法写入 PNG 头")?;
    let mut bytes = Vec::with_capacity(image.pixels().len() * 4);
    for pixel in image.pixels() {
        bytes.extend_from_slice(&pixel.to_array());
    }
    writer
        .write_image_data(&bytes)
        .context("无法写入 PNG 像素")?;
    Ok(())
}
