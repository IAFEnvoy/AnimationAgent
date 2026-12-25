//! Streamable HTTP: JSON POST responses, no unsolicited SSE stream. Loopback only.
use super::*;
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    Request, Response,
    body::{Bytes, Incoming},
    server::conn::http1,
    service::service_fn,
};
use std::{
    collections::HashMap,
    convert::Infallible,
    net::TcpListener,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

type Reply = Response<Full<Bytes>>;
type Sessions = Arc<Mutex<HashMap<String, Session>>>;
const TTL: Duration = Duration::from_secs(1800);
struct Session {
    last: Instant,
    ready: bool,
    version: String,
}
pub(crate) fn random() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| anyhow::anyhow!("无法生成随机令牌"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
pub(crate) enum DesktopReply {
    Immediate(V),
    Render(V, std::path::PathBuf, RenderPermit),
}
static RENDER_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) struct RenderPermit(());
impl RenderPermit {
    pub fn acquire() -> Result<Self> {
        ensure!(
            !RENDER_BUSY.swap(true, std::sync::atomic::Ordering::AcqRel),
            "后台画面渲染繁忙，请稍后重试"
        );
        Ok(Self(()))
    }
}
impl Drop for RenderPermit {
    fn drop(&mut self) {
        RENDER_BUSY.store(false, std::sync::atomic::Ordering::Release);
    }
}
struct Job {
    name: String,
    args: V,
    reply: oneshot::Sender<Result<V>>,
}
pub(crate) struct Server {
    pub url: String,
    pub port: u16,
    sessions: Sessions,
    jobs: mpsc::Receiver<Job>,
    stop: oneshot::Sender<()>,
}
impl Server {
    pub fn live(source: bool, ctx: egui::Context) -> Result<Self> {
        Self::start(0, if source { "source" } else { "editor" }, Some(ctx))
    }
    pub fn configured(source: bool, port: u16, ctx: egui::Context) -> Result<Self> {
        ensure!(port != 0, "请指定固定端口");
        Self::start(port, if source { "source" } else { "editor" }, Some(ctx))
    }
    pub fn config(&self) -> V {
        json!({"mcpServers":{"animation-live":{"type":"http","url":self.url}}})
    }
    pub fn count(&self) -> usize {
        self.sessions
            .lock()
            .unwrap()
            .values()
            .filter(|s| s.ready && s.last.elapsed() < TTL)
            .count()
    }
    pub fn running(&self) -> bool {
        !self.stop.is_closed()
    }
    pub fn drain(&self, mut call: impl FnMut(&str, &V) -> Result<V>) {
        self.drain_editor(|name, args| call(name, args).map(DesktopReply::Immediate));
    }
    pub fn drain_editor(&self, mut call: impl FnMut(&str, &V) -> Result<DesktopReply>) {
        for job in self.jobs.try_iter().take(16) {
            if !job.reply.is_closed() {
                match call(&job.name, &job.args) {
                    Ok(DesktopReply::Render(project, root, permit)) => {
                        std::thread::spawn(move || {
                            let _permit = permit;
                            if !job.reply.is_closed() {
                                let result =
                                    feedback::render(&project, &root, &job.name, &job.args);
                                let _ = job.reply.send(result);
                            }
                        });
                    }
                    Ok(DesktopReply::Immediate(v)) => {
                        let _ = job.reply.send(Ok(v));
                    }
                    Err(e) => {
                        let _ = job.reply.send(Err(e));
                    }
                }
            }
        }
    }
    fn start(port: u16, kind: &str, ctx: Option<egui::Context>) -> Result<Self> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let host = listener.local_addr()?.to_string();
        let url = format!("http://{host}/mcp");
        let (tx, jobs) = mpsc::sync_channel(16);
        let (stop, mut stopped) = oneshot::channel();
        let sessions = Sessions::default();
        let mut catalog = match kind {
            "source" => source::tools(),
            "editor" => tools(false),
            "agent" => tools(true),
            _ => bail!("需要 editor、source 或 agent"),
        };
        if kind == "editor" && ctx.is_some() {
            catalog.push(tool("request_agent_task","Request a new visible Agent work session. Returns pending_confirmation by default, or started if the desktop user enabled takeover for this listener. Takeover can automatically commit validated changes. Neither response means completion. Poll get_agent_task with task_id. visual_review sends a rendered frame with explicit local approval. Read the scene again after acceptance.",json!({"enqueue":{"type":"boolean","description":"Explicitly enqueue when busy; starting revision is rechecked before launch."},"additional_scenes":{"type":"array","maxItems":7,"items":{"type":"object","properties":{"scene":{"type":"string"},"revision":{"type":"string"}},"required":["scene","revision"],"additionalProperties":false}},"visual_review":{"type":"boolean"},"time_ms":{"type":"number","minimum":0},"scene":{"type":"string"},"revision":{"type":"string"},"task":{"type":"string","minLength":1,"maxLength":4000}}),&["scene","revision","task"]));
            catalog.push(tool("list_agent_tasks","Current listener only: latest delegation, pending queue and bounded history.",json!({}),&[]));
            catalog.push(tool("get_agent_task","Poll desktop delegation by task_id. awaiting_confirmation requires local approval; applied means committed. No reasoning or local chat history.",json!({"task_id":{"type":"string"}}),&["task_id"]));
            catalog.push(tool("control_agent_task","Pause at next model round, resume or stop the running delegation. Cannot approve changes or answer questions.",json!({"task_id":{"type":"string"},"action":{"type":"string","enum":["pause","resume","stop"]}}),&["task_id","action"]));
        }
        if kind == "source" {
            catalog[0]["description"] = json!(if ctx.is_some() {
                "Read the open desktop source tab including unsaved changes. Navigation and edits affect the shared desktop view."
            } else {
                "Read the background source document shared by clients of this listener. Not the desktop's unsaved changes."
            });
        }
        let state = Arc::new(State {
            host,
            sessions: sessions.clone(),
            tx,
            ctx,
            catalog,
            name: format!("animation-{kind}"),
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        std::thread::Builder::new()
            .name("aa-mcp-http".into())
            .spawn(move || {
                runtime.block_on(async move {
                    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
                        return;
                    };
                    let permits = Arc::new(tokio::sync::Semaphore::new(48));
                    loop {
                        let incoming = tokio::select! {
                            _ = &mut stopped => break,
                            incoming = listener.accept() => incoming,
                        };
                        let Ok((socket, _)) = incoming else { break };
                        let Ok(permit) = permits.clone().try_acquire_owned() else {
                            continue;
                        };
                        let state = state.clone();
                        tokio::spawn(async move {
                            let _permit = permit;
                            let service = service_fn(move |req| {
                                let state = state.clone();
                                async move { Ok::<_, Infallible>(state.handle(req).await) }
                            });
                            let conn = http1::Builder::new()
                                .keep_alive(false)
                                .max_buf_size(65536)
                                .serve_connection(hyper_util::rt::TokioIo::new(socket), service);
                            let _ = tokio::time::timeout(Duration::from_secs(180), conn).await;
                        });
                    }
                })
            })?;
        Ok(Self {
            url,
            port,
            sessions,
            jobs,
            stop,
        })
    }
}
struct State {
    host: String,
    sessions: Sessions,
    tx: mpsc::SyncSender<Job>,
    ctx: Option<egui::Context>,
    catalog: Vec<V>,
    name: String,
}
fn response(status: u16, data: V) -> Reply {
    let mut r = Response::builder()
        .status(status)
        .header("cache-control", "no-store");
    if status == 405 {
        r = r.header("allow", "POST, DELETE");
    }
    if data.is_null() {
        r.body(Full::default()).unwrap()
    } else {
        r.header("content-type", "application/json")
            .body(Full::new(Bytes::from(data.to_string())))
            .unwrap()
    }
}
impl State {
    async fn handle(&self, req: Request<Incoming>) -> Reply {
        let (parts, body) = req.into_parts();
        let header = |name: &str| {
            parts
                .headers
                .get(name)
                .and_then(|h| h.to_str().ok())
                .unwrap_or("")
        };
        if parts.uri.path() != "/mcp" {
            return response(404, V::Null);
        }
        if header("host") != self.host
            || parts.headers.contains_key("origin")
                && header("origin") != format!("http://{}", self.host)
        {
            return response(403, V::Null);
        }
        let sid = header("mcp-session-id");
        if !matches!(
            header("mcp-protocol-version"),
            "" | "2025-03-26" | "2025-06-18" | "2025-11-25"
        ) {
            return response(400, V::Null);
        }
        match parts.method.as_str() {
            "DELETE" => {
                let removed = self.sessions.lock().unwrap().remove(sid).is_some();
                return response(if removed { 204 } else { 404 }, V::Null);
            }
            "POST" => {}
            _ => return response(405, V::Null),
        }
        if !header("content-type")
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .eq_ignore_ascii_case("application/json")
        {
            return response(415, V::Null);
        }
        let Ok(Ok(bytes)) = tokio::time::timeout(
            Duration::from_secs(10),
            Limited::new(body, 4 << 20).collect(),
        )
        .await
        else {
            return response(413, V::Null);
        };
        let Ok(msg) = serde_json::from_slice::<V>(&bytes.to_bytes()) else {
            return response(400, err(V::Null, -32700, "Parse error"));
        };
        let method = msg["method"].as_str().unwrap_or("");
        let id = msg["id"].clone();
        let p = &msg["params"];
        if msg["jsonrpc"] != "2.0"
            || method.is_empty()
            || msg
                .get("id")
                .is_some_and(|i| !i.is_string() && !i.is_i64() && !i.is_u64())
        {
            return response(400, err(V::Null, -32600, "Invalid Request"));
        }
        let success = |v: V| response(200, json!({"jsonrpc":"2.0","id":id,"result":v}));
        {
            let mut sessions = self.sessions.lock().unwrap();
            sessions.retain(|_, s| s.last.elapsed() < TTL);
            if method == "initialize" {
                if !sid.is_empty() || id.is_null() || !p["protocolVersion"].is_string() {
                    return response(400, err(id, -32602, "Invalid initialization"));
                }
                if sessions.len() >= 64 {
                    return response(429, V::Null);
                }
                let Ok(key) = random() else {
                    return response(500, V::Null);
                };
                let version = match p["protocolVersion"].as_str().unwrap() {
                    v @ ("2025-03-26" | "2025-06-18" | "2025-11-25") => v,
                    _ => "2025-11-25",
                };
                let mut reply = success(
                    json!({"protocolVersion":version,"capabilities":{"tools":{}},"serverInfo":{"name":self.name,"version":env!("CARGO_PKG_VERSION")}}),
                );
                reply
                    .headers_mut()
                    .insert("mcp-session-id", key.parse().unwrap());
                sessions.insert(
                    key,
                    Session {
                        last: Instant::now(),
                        ready: false,
                        version: version.into(),
                    },
                );
                return reply;
            }
            if sid.is_empty() {
                return response(400, V::Null);
            }
            let Some(session) = sessions.get_mut(sid) else {
                return response(404, V::Null);
            };
            if !header("mcp-protocol-version").is_empty()
                && header("mcp-protocol-version") != session.version
            {
                return response(400, V::Null);
            }
            session.last = Instant::now();
            if id.is_null() {
                if method == "notifications/initialized" {
                    session.ready = true;
                }
                return response(202, V::Null);
            }
            if !session.ready && method != "ping" {
                return response(200, err(id, -32002, "Initialize first"));
            }
        }
        match method {
            "ping" => success(json!({})),
            "tools/list" => success(json!({"tools":self.catalog})),
            "tools/call" => {
                let name = p["name"].as_str().unwrap_or_default();
                let args = p.get("arguments").cloned().unwrap_or_else(|| json!({}));
                if let Err(reason) = validate_args(&self.catalog, name, &args) {
                    return response(200, err(id, -32602, reason));
                }
                let (reply, rx) = oneshot::channel();
                if self
                    .tx
                    .try_send(Job {
                        name: name.into(),
                        args,
                        reply,
                    })
                    .is_err()
                {
                    return response(503, V::Null);
                }
                if let Some(ctx) = &self.ctx {
                    ctx.request_repaint();
                }
                let result = match tokio::time::timeout(Duration::from_secs(150), rx).await {
                    Ok(Ok(r)) => r,
                    _ => return response(503, V::Null),
                };
                success(tool_result(name, result))
            }
            _ => response(200, err(id, -32601, "Method not found")),
        }
    }
}
pub(crate) fn background(path: &Path, kind: &str, port: u16) -> Result<()> {
    ensure!(port != 0, "请指定固定端口");
    let mut source = if kind == "source" {
        Some(source::Session::open(path)?)
    } else {
        load(path)?;
        None
    };
    let server = Server::start(port, kind, None)?;
    eprintln!("{}", server.url);
    while let Ok(job) = server.jobs.recv() {
        if job.reply.is_closed() {
            continue;
        }
        let result = match &mut source {
            Some(src) => src.call(&job.name, &job.args),
            None => invoke(path, kind == "agent", &job.name, &job.args),
        };
        let _ = job.reply.send(result);
    }
    Ok(())
}
