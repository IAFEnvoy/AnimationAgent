use super::*;
use screenplay_core::handoff::project_is_open;
use std::process::Command;

#[derive(Default)]
pub(super) struct Handoff {
    open: bool,
    target: Option<PathBuf>,
    message: Option<String>,
}

struct TargetStatus {
    can_send: bool,
    message: String,
    danger: bool,
}

fn display_path(path: &Path) -> String {
    let text = path.display().to_string();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
}

fn editor_executable() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "animation-agent.exe"
    } else {
        "animation-agent"
    };
    let path = std::env::current_exe().ok()?.parent()?.join(name);
    path.is_file().then_some(path)
}

fn target_status(target: &Option<PathBuf>, editor: Option<&Path>) -> TargetStatus {
    let Some(target) = target else {
        return TargetStatus {
            can_send: false,
            message: "请选择目标动画工程。".into(),
            danger: true,
        };
    };
    if !target.is_file() {
        return TargetStatus {
            can_send: false,
            message: "目标动画工程不存在。".into(),
            danger: true,
        };
    }
    if !target
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("aaproj"))
    {
        return TargetStatus {
            can_send: false,
            message: "仅支持 .aaproj 工程；FAA工程文件（.anime）请先在动画编辑器中另存为 .aaproj。"
                .into(),
            danger: true,
        };
    }
    if editor.is_none() {
        return TargetStatus {
            can_send: false,
            message: "未找到 animation-agent.exe。请在动画编辑器中使用 文件 → 从剧本设计导入… 导入当前已保存的剧本。".into(),
            danger: true,
        };
    }
    match project_is_open(target) {
        Ok(true) => TargetStatus {
            can_send: false,
            message: "目标工程当前正在动画编辑器中打开。请在该编辑器中执行 文件 → 从剧本设计导入…，或关闭目标工程后重新发送。目标工程可能含有未保存修改，工作台不会直接写入。".into(),
            danger: false,
        },
        Ok(false) => TargetStatus {
            can_send: true,
            message: "目标工程未打开。发送后将启动动画编辑器并显示导入预览，仍需在编辑器中确认；工作台不会写入工程。".into(),
            danger: false,
        },
        Err(error) => TargetStatus {
            can_send: false,
            message: format!(
                "无法确认目标工程是否已打开：{error:#}。为避免写入冲突，请回到动画编辑器导入。"
            ),
            danger: true,
        },
    }
}

impl ScreenplayApp {
    pub(super) fn handoff_open(&self) -> bool {
        self.handoff.open
    }

    pub(super) fn request_handoff(&mut self) {
        if self.session.is_none() {
            self.status = "请先打开剧本设计。".into();
            return;
        }
        if self
            .session
            .as_ref()
            .is_some_and(|session| session.is_read_only())
        {
            self.error = Some("当前剧本是只读的，无法保存后发送。请先另存为副本。".into());
            return;
        }
        match self.save_current() {
            Ok(true) => {
                self.handoff.open = true;
                self.handoff.message = None;
                if self.handoff.target.is_none() {
                    self.handoff.target = self.project_hint.clone();
                }
            }
            Ok(false) => {
                self.status = "已取消保存，未发送。".into();
            }
            Err(error) => {
                self.error = Some(format!("保存失败：{error:#}"));
            }
        }
    }

    fn send_handoff(&mut self) -> Result<()> {
        let Some(target) = self.handoff.target.clone() else {
            bail!("请选择目标动画工程");
        };
        let editor = editor_executable().context("未找到动画编辑器 animation-agent.exe")?;
        let status = target_status(&Some(target.clone()), Some(&editor));
        ensure!(status.can_send, "{}", status.message);
        match self.save_current() {
            Ok(true) => {}
            Ok(false) => {
                self.status = "已取消保存，未发送。".into();
                return Ok(());
            }
            Err(error) => bail!("保存当前剧本失败：{error:#}"),
        }
        let Some(source) = self
            .session
            .as_ref()
            .and_then(|session| session.path())
            .map(Path::to_path_buf)
        else {
            bail!("当前剧本尚未保存");
        };
        ensure!(source.is_file(), "当前剧本文件不存在");
        ensure!(
            !project_is_open(&target).context("无法确认目标工程打开状态")?,
            "目标工程正在动画编辑器中打开，已取消启动第二个写入进程"
        );
        Command::new(&editor)
            .arg("import-screenplay")
            .arg(&target)
            .arg(&source)
            .spawn()
            .context("无法启动动画编辑器")?;
        self.handoff.open = false;
        self.handoff.message = None;
        self.status = format!("已发送到动画编辑器：{}", display_path(&target));
        Ok(())
    }

    #[cfg(feature = "smoke-handoff")]
    pub(super) fn smoke_send_handoff(&mut self) {
        self.request_handoff();
        if self.handoff_open()
            && let Err(error) = self.send_handoff()
        {
            self.error = Some(format!("{error:#}"));
        }
    }

    pub(super) fn show_handoff_dialog(&mut self, ctx: &e::Context) {
        if !self.handoff.open {
            return;
        }
        let mut keep_open = true;
        let mut close = false;
        let mut choose = false;
        let mut send = false;
        let mut target = self.handoff.target.clone();
        let source = self
            .session
            .as_ref()
            .and_then(|session| session.path())
            .map(Path::to_path_buf);
        let editor = editor_executable();
        let status = target_status(&target, editor.as_deref());
        let message = self.handoff.message.clone();
        let source_ready = self
            .session
            .as_ref()
            .is_some_and(|session| session.path().is_some() && !session.is_read_only());
        e::Window::new("发送到动画编辑器")
            .open(&mut keep_open)
            .anchor(Align2::CENTER_CENTER, e::Vec2::ZERO)
            .collapsible(false)
            .resizable(false)
            .default_width(600.)
            .show(ctx, |ui| {
                ui.set_width(600.);
                ui.label(R::new("发送到动画编辑器").strong().size(18.));
                ui.label("发送前会保存当前剧本；工作台只传递文件路径，不会写入 .aaproj 工程。");
                ui.add_space(8.);
                ui.label(R::new("来源剧本设计").size(12.).color(theme::MUTED));
                ui.horizontal(|ui| {
                    if let Some(source) = &source {
                        let display = display_path(source);
                        ui.add(e::Label::new(display.clone()).truncate())
                            .on_hover_text(display.clone());
                        if ui.button("复制路径").clicked() {
                            ui.ctx().copy_text(display);
                        }
                    } else {
                        ui.weak("尚未保存");
                    }
                });
                ui.add_space(6.);
                ui.label(R::new("目标动画工程").size(12.).color(theme::MUTED));
                ui.horizontal(|ui| {
                    if let Some(target) = &target {
                        let display = display_path(target);
                        ui.add(e::Label::new(display.clone()).truncate())
                            .on_hover_text(display.clone());
                        if ui.button("复制路径").clicked() {
                            ui.ctx().copy_text(display);
                        }
                    } else {
                        ui.weak("尚未选择");
                    }
                });
                if ui.button("选择目标工程…").clicked() {
                    choose = true;
                }
                ui.add_space(8.);
                ui.separator();
                ui.add(
                    e::Label::new(
                        R::new(status.message.clone()).size(12.).color(if status.danger {
                            theme::DANGER
                        } else if status.can_send {
                            theme::ACCENT
                        } else {
                            C::YELLOW
                        }),
                    )
                    .wrap(),
                );
                if let Some(message) = &message {
                    ui.add(
                        e::Label::new(
                            R::new(message.clone()).size(12.).color(theme::DANGER),
                        )
                        .wrap(),
                    );
                }
                if source.is_some() && !source_ready {
                    ui.add(
                        e::Label::new(
                            R::new("当前剧本只读，无法保存发送。请先另存为副本。")
                                .size(12.)
                                .color(theme::DANGER),
                        )
                        .wrap(),
                    );
                }
                ui.add_space(6.);
                ui.label(
                    R::new("目标工程若已在动画编辑器中打开，请回到该编辑器使用 文件 → 从剧本设计导入…，不要另起第二个写入进程。")
                        .size(12.)
                        .color(theme::MUTED),
                );
                ui.add_space(8.);
                ui.horizontal(|ui| {
                    if ui.button("关闭").clicked() {
                        close = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                status.can_send && source_ready,
                                e::Button::new("发送到动画编辑器"),
                            )
                            .clicked()
                        {
                            send = true;
                        }
                    });
                });
            });
        if close {
            keep_open = false;
        }
        if choose
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("AnimationAgent 工程", &["aaproj"])
                .pick_file()
        {
            target = Some(path);
            self.handoff.message = None;
        }
        self.handoff.target = target;
        if send {
            match self.send_handoff() {
                Ok(()) => {
                    keep_open = false;
                }
                Err(error) => {
                    self.handoff.message = Some(format!("{error:#}"));
                }
            }
        }
        self.handoff.open = keep_open;
        if self.handoff.open {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
    }
}
