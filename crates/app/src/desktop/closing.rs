use super::*;
impl Studio {
    fn sync_title(&mut self, ui: &Ui) {
        let title = if self.doc.p.is_null() {
            if self.source_editor.dirty() {
                "* AnimationAgent".to_owned()
            } else {
                "AnimationAgent".to_owned()
            }
        } else {
            format!(
                "{}{} — AnimationAgent",
                st(&self.doc.p["meta"], "name"),
                if self.doc.dirty() || self.source_editor.dirty() {
                    " *"
                } else {
                    ""
                }
            )
        };
        let title = if self.safeguards.safe {
            format!("[安全启动 · 已停用用户特效] {title}")
        } else {
            title
        };
        if self.window_title != title {
            ui.ctx()
                .send_viewport_cmd(e::ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Target {
    Project,
    Exit,
}
#[derive(Default)]
pub(super) struct State {
    pub(super) request: Option<Target>,
    pub(super) approved: bool,
    pub(super) checkpoint: Option<(Instant, String)>,
    error: String,
}
#[derive(Clone, Copy)]
enum Choice {
    Save,
    Discard,
    Cancel,
}

impl Studio {
    pub(super) fn manual_checkpoint(&mut self, ui: &Ui) {
        if self.smoke || self.doc.import_only || !self.doc.path.is_absolute() {
            return;
        }
        let interval = Duration::from_secs(self.recovery.backup_policy().checkpoint_secs);
        let remaining = self
            .closing
            .checkpoint
            .as_ref()
            .map_or(Duration::ZERO, |(at, _)| {
                interval.saturating_sub(at.elapsed())
            });
        if remaining.is_zero() {
            let rev = version(&self.doc.p);
            if !self
                .closing
                .checkpoint
                .as_ref()
                .is_some_and(|(_, v)| *v == rev)
            {
                if let Err(err) = self.recovery.checkpoint(&self.doc, true) {
                    self.closing.checkpoint = Some((Instant::now(), String::new()));
                    self.notices.error(&format!("创建恢复点失败：{err:#}"));
                    ui.ctx().request_repaint_after(interval);
                    return;
                }
            }
            self.closing.checkpoint = Some((Instant::now(), rev));
            ui.ctx().request_repaint_after(interval);
        } else {
            ui.ctx().request_repaint_after(remaining);
        }
    }
    fn decide_close(&mut self, choice: Choice) -> Result<()> {
        let Some(target) = self.closing.request else {
            return Ok(());
        };
        match choice {
            Choice::Cancel => {
                self.closing.request = None;
                self.closing.error.clear();
                self.last_change = None;
                return Ok(());
            }
            Choice::Save => {
                self.save_with_recovery()?;
                ensure!(!self.doc.dirty(), "仍有未保存内容");
            }
            Choice::Discard => {
                self.recovery.finish_pending_for(&self.doc.path)?;
            }
        }
        self.closing.request = None;
        if target == Target::Project {
            self.install_document(Document::default());
            self.status = "已关闭工程".into();
        } else {
            self.closing.approved = true;
        }
        Ok(())
    }
    pub(super) fn close_ui(&mut self, ui: &mut Ui) {
        let native = ui.input(|i| i.viewport().close_requested());
        if native {
            ui.ctx().send_viewport_cmd(e::ViewportCommand::CancelClose);
            self.closing.request = Some(Target::Exit);
        }
        if let Some(target) = self.closing.request {
            if self.source_editor.block_close()
                || self.worker.is_some()
                || self.importing.is_some()
                || self.chat.busy()
            {
                self.status = "请先处理未保存的素材或等待任务结束".into();
                self.closing.request = None;
                ui.ctx().request_repaint();
            } else {
                let mut choice = None;
                if self.doc.dirty() {
                    self.stop();
                    e::Modal::new(e::Id::unique("unsaved-project")).show(ui.ctx(), |ui| {
                        ui.set_width(360.);
                        ui.heading("未保存的更改");
                        ui.add_space(8.);
                        let action = if target == Target::Exit {
                            "退出软件"
                        } else {
                            "关闭工程"
                        };
                        ui.label(format!(
                            "是否在{action}前保存「{}」的更改？",
                            st(&self.doc.p["meta"], "name")
                        ));
                        if self.doc.import_only {
                            ui.weak("保存将创建 .aaproj 副本，原文件保持不变。");
                        }
                        if !self.closing.error.is_empty() {
                            ui.colored_label(C::LIGHT_RED, &self.closing.error);
                        }
                        ui.add_space(14.);
                        ui.horizontal(|ui| {
                            if ui.button("保存").clicked() {
                                choice = Some(Choice::Save);
                            }
                            if ui.button("不保存").clicked() {
                                choice = Some(Choice::Discard);
                            }
                            if ui.button("取消").clicked()
                                || ui.input(|i| i.key_pressed(e::Key::Escape))
                            {
                                choice = Some(Choice::Cancel);
                            }
                        });
                    });
                } else {
                    choice = Some(Choice::Discard);
                }
                if let Some(c) = choice {
                    if let Err(err) = self.decide_close(c) {
                        self.closing.error = format!("无法关闭：{err:#}");
                        self.notices.error(&self.closing.error);
                    }
                    ui.ctx().request_repaint();
                }
            }
        }
        self.sync_title(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Result<(tempfile::TempDir, Studio)> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("close.aaproj");
        std::fs::write(&path, include_bytes!("../../../../examples/stage.aaproj"))?;
        let mut app = Studio {
            smoke: true,
            doc: Document::open(&path)?,
            ..Default::default()
        };
        app.doc.p["meta"]["name"] = json!("尚未保存");
        app.closing.request = Some(Target::Exit);
        Ok((dir, app))
    }
    #[test]
    fn cancel_and_discard_do_not_write() -> Result<()> {
        let (_dir, mut app) = fixture()?;
        assert!(!app.preferences.auto_write());
        let bytes = std::fs::read(&app.doc.path)?;
        app.decide_close(Choice::Cancel)?;
        assert!(app.doc.dirty() && !app.closing.approved && app.closing.request.is_none());
        app.closing.request = Some(Target::Exit);
        app.decide_close(Choice::Discard)?;
        assert!(app.closing.approved);
        assert_eq!(bytes, std::fs::read(&app.doc.path)?);
        Ok(())
    }
    #[test]
    fn save_error_keeps_editor_open() -> Result<()> {
        let (_dir, mut app) = fixture()?;
        std::fs::remove_file(&app.doc.path)?;
        assert!(app.decide_close(Choice::Save).is_err());
        assert!(!app.closing.approved && app.closing.request.is_some() && app.doc.dirty());
        Ok(())
    }
    #[test]
    fn native_close_cancelled_until_saved_and_title_tracks_edits() -> Result<()> {
        let (_dir, mut app) = fixture()?;
        app.closing.request = None;
        let mut input = e::RawInput::default();
        input
            .viewports
            .get_mut(&e::ViewportId::ROOT)
            .unwrap()
            .events
            .push(e::ViewportEvent::Close);
        let ctx = e::Context::default();
        let out = ctx.run_ui(input, |ui| app.close_ui(ui));
        assert!(
            out.viewport_output[&e::ViewportId::ROOT]
                .commands
                .contains(&e::ViewportCommand::CancelClose)
        );
        assert!(app.window_title.contains("尚未保存 *") && !app.closing.approved);
        app.decide_close(Choice::Save)?;
        assert!(app.closing.approved && !app.doc.dirty());
        assert_eq!(Document::open(&app.doc.path)?.p["meta"]["name"], "尚未保存");
        let _ = ctx.run_ui(Default::default(), |ui| app.sync_title(ui));
        assert!(!app.window_title.contains('*'));
        Ok(())
    }
}
