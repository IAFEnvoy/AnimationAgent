//! External stdio clients and a separate, short-lived read-only connection test.
use super::*;
use crate::mcp::{ENDPOINTS, counts};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    thread::{self, JoinHandle},
};

fn probe(exe: &Path, path: &Path, index: usize) -> Result<String> {
    let mode = ENDPOINTS[index];
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .arg(mode)
        .arg(path)
        .env("AA_MCP_SELF_TEST", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let output = child.stdout.take().unwrap();
    let exchange = thread::spawn(move || -> Result<String> {
        let mut reader = BufReader::new(output);
        let mut request = |id: u32, method: &str, params: V| -> Result<V> {
            let mut msg = json!({"jsonrpc":"2.0","method":method,"params":params});
            if id != 0 {
                msg["id"] = json!(id);
            }
            writeln!(input, "{msg}")?;
            input.flush()?;
            if id == 0 {
                return Ok(V::Null);
            }
            let mut line = String::new();
            ensure!(
                reader.read_line(&mut line)? > 0,
                "服务提前退出，请检查文件和编辑器模块"
            );
            let mut reply: V = serde_json::from_str(&line)?;
            ensure!(
                reply["id"] == id
                    && reply["result"].is_object()
                    && reply["result"]["isError"] != true,
                "{method} 失败：{}",
                reply["error"]
            );
            Ok(reply["result"].take())
        };
        let init = request(
            1,
            "initialize",
            json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"AnimationAgent self-test","version":"1"}}),
        )?;
        ensure!(
            init["serverInfo"]["name"] == mode.replacen("mcp-", "animation-", 1),
            "服务名称不匹配"
        );
        request(0, "notifications/initialized", json!({}))?;
        request(2, "ping", json!({}))?;
        let list = request(3, "tools/list", json!({}))?;
        let tools = list["tools"].as_array().context("缺少工具列表")?;
        let expected: &[&str] = match index {
            0 => &["list_scenes", "read_scene", "apply_commands"],
            1 => &["delegate_scenes"],
            _ => &[
                "read_source",
                "navigate_source",
                "apply_source_edits",
                "save_source_copy",
            ],
        };
        ensure!(
            expected
                .iter()
                .all(|name| tools.iter().any(|t| t["name"] == *name)),
            "缺少预期工具"
        );
        if index != 1 {
            let res = request(4, "tools/call", json!({"name":expected[0],"arguments":{}}))?;
            let data: V =
                serde_json::from_str(res["content"][0]["text"].as_str().context("无读取结果")?)?;
            ensure!(
                data[if index == 0 { "episodes" } else { "layers" }].is_array(),
                "读取结果不完整"
            );
        }
        Ok(format!(
            "通过 · {} 个工具 · {}",
            tools.len(),
            init["protocolVersion"].as_str().unwrap_or_default()
        ))
    });
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            let result = exchange
                .join()
                .map_err(|_| anyhow::anyhow!("通信线程异常"))??;
            ensure!(status.success(), "服务退出异常");
            return Ok(result);
        }
        if start.elapsed() > Duration::from_secs(15) {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("连接超时（15 秒）")
        }
        thread::sleep(Duration::from_millis(40));
    }
}
#[derive(Default)]
pub(super) struct Status {
    path: PathBuf,
    pub(super) server: Option<crate::mcp::http::Server>,
    http_note: String,
    open: bool,
    last: Option<Instant>,
    active: [usize; 3],
    problem: bool,
    poll: Option<JoinHandle<Result<[usize; 3]>>>,
    test: Option<JoinHandle<Result<String>>>,
    results: [String; 3],
    testing: usize,
}
impl Status {
    pub(super) fn button(&mut self, ui: &mut Ui, path: &Path, source: bool) {
        if self.path != path {
            *self = Self {
                path: path.to_owned(),
                open: std::env::var("ANIMATION_AGENT_SMOKE").as_deref() == Ok("mcp-panel"),
                ..Default::default()
            };
        }
        let valid = !path.as_os_str().is_empty();
        if valid
            && self.poll.is_none()
            && self
                .last
                .is_none_or(|i| i.elapsed() >= Duration::from_secs(2))
        {
            let path = path.to_owned();
            self.poll = Some(thread::spawn(move || counts(&path)));
            self.last = Some(Instant::now());
        }
        if self.poll.as_ref().is_some_and(|h| h.is_finished()) {
            let result = self.poll.take().unwrap().join().ok().and_then(Result::ok);
            self.problem = result.is_none();
            self.active = result.unwrap_or_default();
        }
        if self.test.as_ref().is_some_and(|h| h.is_finished()) {
            self.results[self.testing] = match self.test.take().unwrap().join() {
                Ok(Ok(msg)) => msg,
                Ok(Err(err)) => format!("失败 · {err:#}"),
                Err(_) => "自检异常".into(),
            };
        }
        if valid {
            ui.ctx()
                .request_repaint_after(if self.poll.is_some() || self.test.is_some() {
                    Duration::from_millis(100)
                } else {
                    Duration::from_secs(2)
                });
        }
        let total =
            self.active.iter().sum::<usize>() + self.server.as_ref().map_or(0, |s| s.count());
        let (color, label) = if self.problem {
            (C::YELLOW, "MCP ?".into())
        } else if total > 0 {
            (C::from_rgb(104, 216, 162), format!("MCP {total}"))
        } else if self.server.as_ref().is_some_and(|s| s.running()) {
            (appearance::ACCENT, "MCP".into())
        } else {
            (appearance::MUTED, "MCP".into())
        };
        if ui
            .small_button(R::new(format!("● {label}")).color(color))
            .on_hover_text("当前文件的外部 MCP 连接 · 点击配置或自检")
            .clicked()
        {
            self.open = !self.open;
        }
        let mut open = self.open;
        e::Window::new("MCP 连接")
            .open(&mut open)
            .anchor(e::Align2::RIGHT_BOTTOM, vec2(-10., -34.))
            .default_width(400.)
            .resizable(false)
            .collapsible(false)
            .show(ui.ctx(), |ui| self.details(ui, source));
        self.open = open;
    }
    fn details(&mut self, ui: &mut Ui, source: bool) {
        let path = &self.path;
        ui.set_width(400.);
        if path.as_os_str().is_empty() {
            ui.label("请先打开工程或素材。");
            return;
        }
        ui.add(e::Label::new(path.display().to_string()).truncate())
            .on_hover_text(path.display().to_string());
        if self.problem {
            ui.colored_label(C::YELLOW, "无法读取连接状态");
        }
        ui.separator();
        ui.strong("Streamable HTTP · 直连当前文档");
        ui.label(if source {
            "共享当前素材会话，可直接编辑和另存副本。"
        } else {
            "读取当前工程，包括未保存更改。修改会写入工程，可撤销。"
        });
        if let Some(s) = &self.server {
            if s.running() {
                ui.label(format!("{} · {} 个会话", s.url, s.count()));
                ui.horizontal(|ui| {
                    if ui.button("复制 HTTP 配置").clicked() {
                        ui.ctx().copy_text(format!("{:#}", s.config()));
                        self.http_note = "已复制含令牌的配置，请勿分享".into();
                    }
                    if ui.button("复制令牌").clicked() {
                        ui.ctx().copy_text(s.token().to_owned());
                        self.http_note = "令牌已复制，请勿分享".into();
                    }
                });
            } else {
                ui.colored_label(C::YELLOW, "监听已停止");
            }
            if ui.button("关闭 HTTP 服务").clicked() {
                self.server = None;
                self.http_note.clear();
            }
        } else if ui.button("启动本机 HTTP 服务").clicked() {
            match crate::mcp::http::Server::live(source, ui.ctx().clone()) {
                Ok(server) => {
                    self.server = Some(server);
                    self.http_note = "仅本次监听有效，重新启动后需更新配置".into();
                }
                Err(err) => self.http_note = err.to_string(),
            }
        }
        if !self.http_note.is_empty() {
            ui.weak(&self.http_note);
        }
        ui.separator();
        ui.strong("stdio · 独立进程");
        ui.weak("客户端启动服务。自检成功不代表持续在线。");
        for &i in if source { &[2usize][..] } else { &[0, 1][..] } {
            ui.separator();
            let mode = ENDPOINTS[i];
            ui.horizontal(|ui| {
                ui.strong(["工程编辑", "Agent 派发", "素材编辑"][i]);
                ui.weak(format!("{mode} · {} 个连接", self.active[i]));
            });
            let hint = match i {
                0 => "读取场景、按版本提交修改。外部修改后请从磁盘重新加载。",
                1 => "仅向可信客户端开放，实际派发可能产生模型费用。",
                _ => "独立读取磁盘素材，不共享当前未保存编辑。只可另存新副本。",
            };
            ui.label(hint);
            ui.horizontal(|ui| {
                if ui.button("复制配置").clicked() {
                    match std::env::current_exe() {
                        Ok(exe) => {
                            let name = mode.replacen("mcp-", "animation-", 1);
                            let config =
                                json!({"mcpServers":{(name):{"command":exe,"args":[mode,path]}}});
                            ui.ctx().copy_text(format!("{config:#}"));
                            self.results[i] = "配置已复制".into();
                        }
                        Err(err) => self.results[i] = err.to_string(),
                    }
                }
                if ui
                    .add_enabled(self.test.is_none(), e::Button::new("连接自检"))
                    .clicked()
                {
                    self.testing = i;
                    let p = path.to_owned();
                    self.results[i] = "正在握手…".into();
                    self.test = Some(thread::spawn(move || {
                        probe(&std::env::current_exe()?, &p, i)
                    }));
                    ui.ctx().request_repaint();
                }
            });
            if !self.results[i].is_empty() {
                ui.label(&self.results[i]);
            }
        }
        ui.weak("自检仅握手、Ping、枚举工具及只读查询，不执行派发或写入。");
    }
}

#[test]
#[ignore = "requires AA_MCP_EXE, AA_MCP_PROJECT and AA_MCP_SOURCE"]
fn release_stdio_probes() -> Result<()> {
    let exe = PathBuf::from(std::env::var("AA_MCP_EXE")?);
    for i in 0..3 {
        let p = PathBuf::from(std::env::var(if i == 2 {
            "AA_MCP_SOURCE"
        } else {
            "AA_MCP_PROJECT"
        })?);
        println!("{} {}", ENDPOINTS[i], probe(&exe, &p, i)?);
    }
    Ok(())
}

impl Studio {
    pub(super) fn poll_http(&mut self, ui: &Ui) {
        if !self.source_editor.busy()
            && let Some((target, port)) = self.pending_http.take()
        {
            let source = self.source_editor.active();
            let status = if source {
                self.source_editor.http_status(&target)
            } else if self.doc.path == target {
                Some(&mut self.mcp_status)
            } else {
                None
            };
            if let Some(status) = status {
                status.path = target;
                status.open = true;
                match crate::mcp::http::Server::configured(source, port, ui.ctx().clone()) {
                    Ok(s) => status.server = Some(s),
                    Err(e) => status.http_note = format!("启动失败：{e:#}"),
                }
            }
        }
        self.source_editor.poll_http();
        if self.mcp_status.path != self.doc.path {
            self.mcp_status.server = None;
            return;
        }
        let Some(server) = self.mcp_status.server.take() else {
            return;
        };
        use crate::mcp::http::{DesktopReply, RenderPermit};
        server.drain_editor(|name, args| {
            ensure!(!self.doc.p.is_null(), "工程已关闭");
            if name == "list_scenes" {
                return Ok(DesktopReply::Immediate(summary(&self.doc.p)));
            }
            if let Some(value) = crate::mcp::project_read(&self.doc.p, self.doc.root(), name, args)?
            {
                return Ok(DesktopReply::Immediate(value));
            }
            if crate::mcp::is_project_write(name) {
                ensure!(
                    !self.doc.dirty()
                        && !self.doc.import_only
                        && !self.chat.busy()
                        && self.worker.is_none()
                        && self.importing.is_none()
                        && !ui.input(|i| i.pointer.any_down()),
                    "请先保存工程并结束编辑"
                );
                recovery::before_agent(&self.doc, "MCP 工程修改前")?;
                let (value, next) =
                    crate::mcp::commit_project(&self.doc.path, Some(&self.doc.p), name, args)?;
                self.stop();
                self.doc.install_merge(next);
                if let Some(view) = &mut self.view {
                    view.stage.clear();
                }
                self.status = "MCP 已更新工程，可撤销".into();
                ui.ctx().request_repaint();
                return Ok(DesktopReply::Immediate(value));
            }
            let before = scene(&self.doc.p, args["scene"].as_str().context("需要场景 ID")?)?;
            if crate::mcp::is_render(name) {
                let permit = RenderPermit::acquire()?;
                return Ok(DesktopReply::Render(
                    self.doc.p.clone(),
                    self.doc.root().to_owned(),
                    permit,
                ));
            }
            match crate::mcp::scoped(before, name, args)? {
                crate::mcp::Outcome::Read(data) => Ok(DesktopReply::Immediate(data)),
                crate::mcp::Outcome::Write(after) => {
                    ensure!(
                        !self.doc.dirty()
                            && !self.chat.busy()
                            && self.worker.is_none()
                            && self.importing.is_none()
                            && !ui.input(|i| i.pointer.any_down()),
                        "工程正在编辑或尚未保存，请稍后重新读取"
                    );
                    ensure!(!self.doc.import_only, "请先将导入的工程保存为 .aaproj");
                    let before = before.clone();
                    let changes = [(before, after.clone())];
                    recovery::before_agent(&self.doc, "MCP 场景修改前")?;
                    commit(&self.doc.path, &changes)?;
                    self.doc.accepted(&changes)?;
                    self.stop();
                    if let Some(view) = &mut self.view {
                        view.stage.clear();
                    }
                    self.status = "MCP 已更新场景，可撤销".into();
                    ui.ctx().request_repaint();
                    Ok(DesktopReply::Immediate(crate::mcp::snapshot(&after)))
                }
            }
        });
        self.mcp_status.server = Some(server);
    }
}
