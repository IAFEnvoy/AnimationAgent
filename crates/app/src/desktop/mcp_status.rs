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
    pub(super) activity: Option<String>,
    pending: Option<(String, String, String)>,
    task_id: String,
    task_state: &'static str,
    frame: Option<f32>,
    pub(super) takeover: bool,
    auto_apply: bool,
    saved: bool,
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
    #[cfg(test)]
    pub(super) fn simulate_takeover(&mut self, path: &Path, ctx: e::Context) -> Result<()> {
        self.path = path.to_owned();
        self.server = Some(crate::mcp::http::Server::live(false, ctx)?);
        self.takeover = true;
        self.auto_apply = true;
        Ok(())
    }
    pub(super) fn auto_commit(&self, path: &Path) -> bool {
        self.takeover
            && self.auto_apply
            && self.path == path
            && self.server.as_ref().is_some_and(|s| s.running())
    }
    pub(super) fn project_button(&mut self, ui: &mut Ui, doc: &Document) -> Result<()> {
        let previous = self.takeover;
        self.button(ui, &doc.path, false);
        if !previous && self.takeover {
            self.takeover = false;
            recovery::before_takeover(doc).context("备份失败，未开启 MCP 完全接管")?;
            self.takeover = true;
            self.http_note = "已备份当前工程（含未保存编辑） · 恢复中心 → MCP 完全接管前".into();
        }
        Ok(())
    }

    pub(super) fn button(&mut self, ui: &mut Ui, path: &Path, source: bool) {
        if !source && self.path != path {
            ui.ctx().request_repaint();
            return;
        }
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
        let (color, label) = if self.takeover {
            (C::YELLOW, "MCP 接管".into())
        } else if self.problem {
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
        ui.colored_label(
            C::YELLOW,
            "仅监听 127.0.0.1，无需认证。本机其他程序也能读写此文档。",
        );
        ui.label(if source {
            "共享当前素材会话，可直接编辑和另存副本。"
        } else {
            "读取当前工程，包括未保存更改。修改会写入工程，可撤销。"
        });
        if let Some(s) = &self.server {
            if s.running() {
                ui.label(format!("{} · {} 个会话", s.url, s.count()));
                if !source {
                    if ui
                        .checkbox(
                            &mut self.takeover,
                            "完全接管 · 自动启动 Agent 并直接写入场景",
                        )
                        .changed()
                    {
                        self.auto_apply = false;
                        if !self.takeover {
                            self.http_note = "已关闭接管，未提交的方案仍需确认".into();
                        }
                    }
                    ui.add(e::Label::new(R::new("开启时先备份工程到恢复中心。仅本次监听，本机程序可外发场景、产生费用并自动修改工程，不再弹出写入确认。").small().color(if self.takeover {C::YELLOW}else{appearance::MUTED})).wrap());
                }
                ui.horizontal(|ui| {
                    if ui.button("复制 HTTP 配置").clicked() {
                        ui.ctx().copy_text(format!("{:#}", s.config()));
                        self.http_note = "已复制本机 HTTP 配置".into();
                    }
                    if ui.button("复制地址").clicked() {
                        ui.ctx().copy_text(s.url.clone());
                        self.http_note = "已复制本机 MCP 地址".into();
                    }
                });
            } else {
                self.takeover = false;
                ui.colored_label(C::YELLOW, "监听已停止");
            }
            if self.saved {
                ui.weak("已记住此工程 · 下次打开自动监听");
            }
            if ui.button("关闭 HTTP 服务").clicked() {
                self.pending = None;
                self.task_id.clear();
                self.takeover = false;
                if self.saved
                    && let Err(err) = local_state::forget(path)
                {
                    self.server = None;
                    self.http_note = format!("已停止，但未清除自动启动：{err}");
                    return;
                }
                self.saved = false;
                self.server = None;
                self.http_note.clear();
            }
        } else if self.saved {
            if ui.button("忘记此工程的 HTTP 配置").clicked() {
                match local_state::forget(path) {
                    Ok(()) => {
                        self.saved = false;
                        self.http_note.clear()
                    }
                    Err(e) => self.http_note = e.to_string(),
                }
            }
        } else if ui
            .button(if source {
                "启动本机 HTTP 服务"
            } else {
                "启动 HTTP 并记住此工程"
            })
            .clicked()
        {
            match crate::mcp::http::Server::live(source, ui.ctx().clone()) {
                Ok(server) => {
                    self.http_note = if source {
                        "仅本次监听有效".into()
                    } else {
                        match local_state::remember(path, &server) {
                            Ok(()) => {
                                self.saved = true;
                                String::new()
                            }
                            Err(e) => format!("仅本次监听有效，无法保存：{e}"),
                        }
                    };
                    self.server = Some(server);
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
    pub(super) fn request_mcp_agent(&mut self, args: &V) -> Result<V> {
        ensure!(
            self.mcp_status.pending.is_none() && !self.chat.busy() && !self.doc.import_only,
            "已有待确认任务、Agent 忙碌或工程只读"
        );
        let key = args["scene"].as_str().context("需要场景 ID")?;
        let rev = version(scene(&self.doc.p, key)?);
        ensure!(args["revision"] == rev, "场景已改变");
        let task = args["task"].as_str().context("需要任务")?.trim();
        ensure!(
            !task.is_empty() && task.chars().count() <= 4000,
            "任务需 1–4000 字"
        );
        let task_id = crate::mcp::http::random()?;
        let frame = if args["visual_review"] == true {
            let ms = args
                .get("time_ms")
                .map_or(Some(0.), V::as_f64)
                .context("time_ms 需要数字")? as f32;
            ensure!(ms.is_finite() && ms >= 0., "无效时间");
            Some(ms)
        } else {
            None
        };
        let status = if self.mcp_status.takeover && frame.is_none() {
            self.start_mcp_agent(key.into(), &rev, task.into(), None)?;
            "started"
        } else {
            self.mcp_status.pending = Some((key.into(), rev, task.into()));
            "pending_confirmation"
        };
        self.mcp_status.auto_apply = self.mcp_status.takeover;
        self.mcp_status.task_id = task_id;
        self.mcp_status.task_state = status;
        self.mcp_status.frame = frame;
        Ok(json!({"status":status,"scene":key,"task_id":self.mcp_status.task_id}))
    }
    pub(super) fn mcp_task(&mut self, args: &V, control: bool) -> Result<V> {
        let id = &self.mcp_status.task_id;
        ensure!(
            !id.is_empty() && args["task_id"] == *id,
            "未知或已过期的任务"
        );
        let mut result = if self.mcp_status.task_state == "started" {
            self.chat.delegated(if control {
                Some(args["action"].as_str().context("需要 action")?)
            } else {
                None
            })?
        } else {
            ensure!(!control, "任务未启动");
            json!({"status":self.mcp_status.task_state})
        };
        result["task_id"] = json!(id);
        Ok(result)
    }
    fn start_mcp_agent(
        &mut self,
        key: String,
        rev: &str,
        mut task: String,
        frame: Option<f32>,
    ) -> Result<()> {
        ensure!(
            !self.doc.import_only
                && self.can_run_commands()
                && !self.source_editor.active()
                && !self.import_report.open,
            "工程只读、忙碌或当前不在主工程，请稍后重试"
        );
        ensure!(
            version(scene(&self.doc.p, &key)?) == rev,
            "场景已改变，请重新读取"
        );
        if frame.is_some() {
            task.push_str("\n先复核附图中的构图、遮挡、裁切和角色位置，再执行任务。区分观察与推测，不声称看过修改后的画面。");
        }
        self.chat.external(&self.doc, key, task, frame)?;
        self.chat.mark_delegated();
        self.inspector_hidden = false;
        self.workspace.request(PanelId::Agent);
        self.status = "MCP · Agent 已启动".into();
        Ok(())
    }
    pub(super) fn poll_http(&mut self, ui: &Ui) {
        if self.mcp_status.path != self.doc.path {
            self.mcp_status = Status {
                path: self.doc.path.clone(),
                open: std::env::var("ANIMATION_AGENT_SMOKE").as_deref() == Ok("mcp-panel"),
                ..Default::default()
            };
            if !self.doc.path.as_os_str().is_empty()
                && !self.doc.p.is_null()
                && !self.smoke
                && !self.safeguards.safe
                && self.pending_http.is_none()
            {
                match local_state::restore(&self.doc.path, ui.ctx().clone()) {
                    Ok(server) => {
                        self.mcp_status.saved = server.is_some();
                        self.mcp_status.server = server
                    }
                    Err(err) => {
                        self.mcp_status.saved = true;
                        self.mcp_status.open = true;
                        self.mcp_status.http_note =
                            format!("无法恢复 HTTP，请检查端口或清除配置：{err}")
                    }
                }
            }
        }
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
                    Ok(s) => {
                        status.takeover = false;
                        status.pending = None;
                        status.task_id.clear();
                        status.server = Some(s)
                    }
                    Err(e) => status.http_note = format!("启动失败：{e:#}"),
                }
            }
        }
        self.source_editor.poll_http();

        if let Some((key, rev, task)) = self.mcp_status.pending.take() {
            let mut decision = None;
            e::Window::new("MCP 请求 · 交给内置 Agent")
                .collapsible(false)
                .resizable(false)
                .default_width(390.)
                .show(ui.ctx(), |ui| {
                    ui.strong(format!("目标场景：{key}"));
                    if let Some(ms) = self.mcp_status.frame {
                        ui.colored_label(
                            C::YELLOW,
                            format!("视觉复核：将发送 {ms:.0} ms 处的舞台截图，需视觉模型。"),
                        );
                    }
                    e::ScrollArea::vertical().max_height(160.).show(ui, |ui| {
                        ui.add(e::Label::new(&task).wrap());
                    });
                    ui.separator();
                    ui.label(
                        "将向已配置的模型发送该场景和任务，可能产生费用。工作模式允许修改场景。",
                    );
                    ui.horizontal(|ui| {
                        if ui.button("拒绝").clicked() {
                            decision = Some(false)
                        }
                        if ui.button("启动并查看对话").clicked() {
                            decision = Some(true)
                        }
                    });
                });
            match decision {
                None => self.mcp_status.pending = Some((key, rev, task)),
                Some(false) => {
                    self.mcp_status.task_state = "rejected";
                    self.status = "已拒绝 MCP 任务".into()
                }
                Some(true) => {
                    if let Err(err) = self.start_mcp_agent(key, &rev, task, self.mcp_status.frame) {
                        self.mcp_status.task_state = "failed";
                        self.status = format!("MCP 任务未启动：{err}");
                    } else {
                        self.mcp_status.task_state = "started";
                    }
                }
            }
        }
        let Some(server) = self.mcp_status.server.take() else {
            return;
        };
        use crate::mcp::http::{DesktopReply, RenderPermit};
        server.drain_editor(|name, args| {
            ensure!(!self.doc.p.is_null(), "工程已关闭");
            if matches!(name, "get_agent_task" | "control_agent_task") {
                let result = self.mcp_task(args, name == "control_agent_task")?;
                return Ok(DesktopReply::Immediate(result));
            }
            if name == "request_agent_task" {
                let result = self.request_mcp_agent(args)?;
                ui.ctx().request_repaint();
                return Ok(DesktopReply::Immediate(result));
            }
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
                self.mcp_status.activity = Some(format!("MCP · {name} · 已更新工程，可撤销"));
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
                    self.mcp_status.activity = Some(format!(
                        "MCP · {name} · 已更新 {}，可撤销",
                        after["title"].as_str().unwrap_or("场景")
                    ));
                    ui.ctx().request_repaint();
                    Ok(DesktopReply::Immediate(crate::mcp::snapshot(&after)))
                }
            }
        });
        self.mcp_status.server = Some(server);
    }
}
