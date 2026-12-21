#![cfg(windows)]

use aa_agent_api::{
    AgentEvent, ContextBundle, ContextScope, DeltaChannel, GenerationStage, HistoryMessage,
    HistoryRole, OutputConstraint, PROTOCOL_VERSION, SelectionContext, ServerUsage,
    SingleStageRequest, client,
};
use screenplay_core::workflow as wf;
use screenplay_core::{Aascript, InputKind, ScriptSession, TargetSpec};
use serde_json::{Value as V, json};
use std::{
    ffi::OsString,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    process::Stdio,
    sync::{
        Arc, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

static CONFIG_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static DLL_BUILD: OnceLock<Result<(), String>> = OnceLock::new();

/// `cargo test` builds test harnesses, not the cdylib artifact of this package.
/// Build the actual shared module once before loading it through the real ABI.
fn ensure_real_dll() {
    let result = DLL_BUILD.get_or_init(|| {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let mut command = std::process::Command::new(cargo);
        command.arg("build");
        if !cfg!(debug_assertions) {
            command.arg("--release");
        }
        command.args(["--locked", "-p", "aa_agent", "-p", "aa_project"]);
        command.current_dir(env!("CARGO_MANIFEST_DIR"));
        command.stdout(Stdio::null()).stderr(Stdio::piped());
        let output = command
            .output()
            .map_err(|error| format!("无法启动 cargo 构建 aa_agent.dll：{error}"))?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "构建 aa_agent.dll 失败：{}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    });
    if let Err(error) = result {
        panic!("{error}");
    }
}

#[derive(Clone, Debug)]
struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn json(&self) -> V {
        serde_json::from_slice(&self.body).unwrap()
    }
}

type Handler = dyn Fn(Request, TcpStream) + Send + Sync + 'static;

struct MockServer {
    addr: SocketAddr,
    captured: Arc<Mutex<Vec<Request>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl MockServer {
    fn start(handler: impl Fn(Request, TcpStream) + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let captured = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let handler: Arc<Handler> = Arc::new(handler);
        let captured_thread = captured.clone();
        let stop_thread = stop.clone();
        let handle = thread::spawn(move || {
            while !stop_thread.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let captured = captured_thread.clone();
                        let handler = handler.clone();
                        thread::spawn(move || {
                            let Ok(request) = read_request(&stream) else {
                                return;
                            };
                            captured.lock().unwrap().push(request.clone());
                            handler(request, stream);
                        });
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            addr,
            captured,
            stop,
            handle: Some(handle),
        }
    }

    fn base(&self) -> String {
        format!("http://{}/v1", self.addr)
    }

    fn requests(&self) -> Vec<Request> {
        self.captured.lock().unwrap().clone()
    }

    fn wait_request(&self, timeout: Duration) -> Request {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(request) = self.requests().into_iter().next() {
                return request;
            }
            assert!(
                Instant::now() < deadline,
                "mock server did not receive a request"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_request(mut stream: &TcpStream) -> std::io::Result<Request> {
    // Windows can inherit the listener's non-blocking flag on accepted
    // sockets. The per-connection handler reads with a timeout instead.
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        let count = stream.read(&mut chunk)?;
        if count == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        buffer.extend_from_slice(&chunk[..count]);
        if let Some(position) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            break position;
        }
        assert!(buffer.len() < 64 * 1024, "request headers too large");
    };
    let head = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or_default();
    let mut target = first.split_whitespace();
    let method = target.next().unwrap_or_default().to_owned();
    let path = target.next().unwrap_or_default().to_owned();
    let mut headers = Vec::new();
    let mut content_length = 0usize;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let name = name.trim().to_owned();
            let value = value.trim().to_owned();
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.parse().unwrap_or(0);
            }
            headers.push((name, value));
        }
    }
    let body_start = header_end + 4;
    while buffer.len() < body_start + content_length {
        let count = stream.read(&mut chunk)?;
        if count == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..count]);
    }
    Ok(Request {
        method,
        path,
        headers,
        body: buffer[body_start..body_start + content_length].to_vec(),
    })
}

fn sse_content(text: &str) -> String {
    format!(
        "data: {}\n\n",
        json!({"choices":[{"delta":{"content":text}}]})
    )
}

fn sse_usage(prompt: u64, completion: u64, cached: Option<u64>) -> String {
    let usage = json!({
        "prompt_tokens": prompt,
        "completion_tokens": completion,
        "total_tokens": prompt + completion,
        "prompt_tokens_details": cached.map(|value| json!({"cached_tokens": value})),
    });
    format!("data: {}\n\n", json!({"choices":[],"usage":usage}))
}

fn sse_done() -> String {
    "data: [DONE]\n\n".to_owned()
}

fn send_sse(stream: &mut TcpStream, packets: &[String], fragment: usize) {
    let header = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
    if stream.write_all(header.as_bytes()).is_err() {
        return;
    }
    let body = packets.concat();
    for part in body.as_bytes().chunks(fragment.max(1)) {
        if stream.write_all(part).is_err() {
            return;
        }
        let _ = stream.flush();
        thread::sleep(Duration::from_millis(2));
    }
}

fn send_json_error(stream: &mut TcpStream) {
    let body = r#"{"error":{"message":"mock failure"}}"#;
    let header = format!(
        "HTTP/1.1 500 Internal Server Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body.as_bytes());
    let _ = stream.flush();
    thread::sleep(Duration::from_millis(80));
}

fn hold(stream: &mut TcpStream, duration: Duration) {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(50)));
    let until = Instant::now() + duration;
    while Instant::now() < until {
        let mut byte = [0u8; 1];
        if let Ok(count) = stream.read(&mut byte)
            && count == 0
        {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn request(id: &str) -> SingleStageRequest {
    SingleStageRequest {
        request_id: id.into(),
        document_id: "scr_test".into(),
        input_version: "version-1".into(),
        stage: GenerationStage::Qa,
        context: ContextBundle {
            scope: ContextScope::Selection,
            scene: None,
            selection: Some(SelectionContext {
                label: "选区".into(),
                text: "雨下了一整夜。".into(),
            }),
            history: vec![
                HistoryMessage {
                    role: HistoryRole::User,
                    content: "上一问".into(),
                },
                HistoryMessage {
                    role: HistoryRole::Assistant,
                    content: "上一答".into(),
                },
            ],
        },
        question: "这句话可以怎么改得更克制？".into(),
        output: OutputConstraint::default(),
        structured: None,
    }
}

fn usage(input: u64, output: u64, total: u64, cached: Option<u64>) -> Option<ServerUsage> {
    Some(ServerUsage {
        input,
        output,
        total,
        cached,
    })
}

fn terminal(events: &[AgentEvent]) -> Vec<&AgentEvent> {
    events
        .iter()
        .filter(|event| event.is_terminal())
        .collect::<Vec<_>>()
}

fn collect_start(
    request: SingleStageRequest,
    stop: Option<Arc<AtomicBool>>,
) -> (Result<(), client::ClientError>, Vec<AgentEvent>) {
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink_events = events.clone();
    let result = client::start(&request, stop, |event| {
        sink_events.lock().unwrap().push(event);
    });
    (result, events.lock().unwrap().clone())
}

fn start_in_thread(
    request: SingleStageRequest,
) -> (
    mpsc::Receiver<(Result<(), client::ClientError>, Vec<AgentEvent>)>,
    JoinHandle<()>,
) {
    let (sender, receiver) = mpsc::channel();
    let handle = thread::spawn(move || {
        let (result, events) = collect_start(request, None);
        let _ = sender.send((result, events));
    });
    (receiver, handle)
}

struct TestConfig {
    _guard: MutexGuard<'static, ()>,
    _dir: tempfile::TempDir,
    old: Option<OsString>,
}

impl TestConfig {
    fn new(base: &str, key: &str) -> Self {
        ensure_real_dll();
        let guard = CONFIG_LOCK
            .get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let old = std::env::var_os("LOCALAPPDATA");
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("AnimationAgent");
        std::fs::create_dir_all(&folder).unwrap();
        let config = json!({
            "base": base,
            "model": "mock-model",
            "key": key,
            "system": "",
            "limit": 262144,
            "threshold": 70,
            "compact": true,
            "thinking": false
        });
        std::fs::write(
            folder.join("ai.bin"),
            protect(&serde_json::to_vec(&config).unwrap()),
        )
        .unwrap();
        unsafe { std::env::set_var("LOCALAPPDATA", dir.path()) };
        Self {
            _guard: guard,
            _dir: dir,
            old,
        }
    }
}

impl Drop for TestConfig {
    fn drop(&mut self) {
        if let Some(old) = self.old.take() {
            unsafe { std::env::set_var("LOCALAPPDATA", old) };
        } else {
            unsafe { std::env::remove_var("LOCALAPPDATA") };
        }
    }
}

fn protect(data: &[u8]) -> Vec<u8> {
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData},
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len().try_into().unwrap(),
        pbData: data.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    let ok = unsafe {
        CryptProtectData(
            &input,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    assert_ne!(ok, 0, "DPAPI protect failed");
    let encrypted =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
    unsafe { LocalFree(output.pbData.cast()) };
    encrypted
}

#[test]
fn probe_and_real_dll_stream_with_fragmented_chinese_and_usage() {
    let server = MockServer::start(|_request, mut stream| {
        let packets = vec![
            sse_content("你"),
            sse_content("好，"),
            sse_content("世界"),
            sse_usage(11, 4, None),
            sse_usage(17, 5, Some(3)),
            sse_done(),
        ];
        send_sse(&mut stream, &packets, 5);
    });
    let _config = TestConfig::new(&server.base(), "mock-test-key");

    let capability = client::probe().unwrap();
    assert!(capability.single_stage);
    assert!(capability.configured);
    assert_eq!(capability.model, "mock-model");
    thread::sleep(Duration::from_millis(120));
    assert!(
        server.requests().is_empty(),
        "capabilities must not call the model"
    );

    let (result, events) = collect_start(request("req-stream"), None);
    result.unwrap();
    assert_eq!(terminal(&events).len(), 1);
    assert!(matches!(terminal(&events)[0], AgentEvent::Finished { .. }));
    let answer = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Delta {
                channel: DeltaChannel::Answer,
                text,
                ..
            } => Some(text.as_str()),
            _ => None,
        })
        .collect::<String>();
    assert_eq!(answer, "你好，世界");
    let usages = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Usage { usage, .. } => Some(usage.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(usages, vec![usage(17, 5, 22, Some(3))]);
    assert!(matches!(
        events
            .iter()
            .filter(|event| matches!(event, AgentEvent::Usage { .. }))
            .count(),
        1
    ));

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    let http = &requests[0];
    assert_eq!(http.method, "POST");
    assert!(http.path.ends_with("/chat/completions"));
    assert_eq!(http.header("authorization"), Some("Bearer mock-test-key"));
    let body = http.json();
    assert_eq!(body["model"], "mock-model");
    assert_eq!(body["stream"], true);
    assert_eq!(body["stream_options"]["include_usage"], true);
    assert!(body.get("tools").is_none());
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages[0]["role"], "system");
    assert!(
        messages[0]["content"]
            .as_str()
            .unwrap()
            .contains("没有任何工程工具")
    );
    assert!(messages[1]["content"].as_str().unwrap().contains("上一问"));
    assert!(messages[2]["content"].as_str().unwrap().contains("上一答"));
    assert!(
        messages[3]["content"]
            .as_str()
            .unwrap()
            .contains("雨下了一整夜")
    );
    let raw = String::from_utf8_lossy(&http.body);
    assert!(!raw.contains("D:\\"));
    assert!(!raw.contains("apply_commands"));
}

#[test]
fn real_dll_usage_is_unknown_when_provider_omits_it() {
    let server = MockServer::start(|_request, mut stream| {
        send_sse(&mut stream, &[sse_content("只有正文"), sse_done()], 7);
    });
    let _config = TestConfig::new(&server.base(), "");
    let (result, events) = collect_start(request("req-no-usage"), None);
    result.unwrap();
    let usages = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Usage { usage, .. } => Some(usage.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(usages, vec![None]);
    assert!(
        events
            .iter()
            .any(|event| matches!(event, AgentEvent::Finished { .. }))
    );
}

#[test]
fn real_dll_http_error_is_a_failed_terminal() {
    let server = MockServer::start(|_request, mut stream| send_json_error(&mut stream));
    let _config = TestConfig::new(&server.base(), "");
    let (result, events) = collect_start(request("req-error"), None);
    result.unwrap();
    let terminals = terminal(&events);
    assert_eq!(terminals.len(), 1);
    match terminals[0] {
        AgentEvent::Failed { message, .. } => {
            assert!(
                message.contains("500") && message.contains("mock failure"),
                "实际失败消息：{message}"
            );
        }
        other => panic!("期望失败终态，实际为 {other:?}"),
    }
    assert!(
        events
            .iter()
            .any(|event| matches!(event, AgentEvent::Usage { usage: None, .. }))
    );
}

#[test]
fn real_dll_missing_done_is_a_failed_terminal() {
    let server = MockServer::start(|_request, mut stream| {
        send_sse(&mut stream, &[sse_content("半截")], 5);
    });
    let _config = TestConfig::new(&server.base(), "");
    let (result, events) = collect_start(request("req-missing-done"), None);
    result.unwrap();
    assert_eq!(terminal(&events).len(), 1);
    assert!(matches!(terminal(&events)[0], AgentEvent::Failed { .. }));
}

#[test]
fn real_dll_cancel_before_first_packet() {
    let server =
        MockServer::start(|_request, mut stream| hold(&mut stream, Duration::from_secs(5)));
    let _config = TestConfig::new(&server.base(), "");
    let (receiver, _handle) = start_in_thread(request("req-cancel-early"));
    server.wait_request(Duration::from_secs(2));
    let started = Instant::now();
    let ack = client::cancel("req-cancel-early").unwrap();
    assert!(ack.accepted);
    let (result, events) = receiver
        .recv_timeout(Duration::from_secs(2))
        .expect("start did not stop after cancel");
    result.unwrap();
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(terminal(&events).len(), 1);
    assert!(matches!(terminal(&events)[0], AgentEvent::Cancelled { .. }));
    assert!(
        events
            .iter()
            .any(|event| matches!(event, AgentEvent::Usage { usage: None, .. }))
    );
}

#[test]
fn real_dll_cancel_during_stream_without_data() {
    let server = MockServer::start(|_request, mut stream| {
        let header =
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
        let _ = stream.write_all(header.as_bytes());
        let _ = stream.write_all(sse_content("先到的").as_bytes());
        let _ = stream.flush();
        hold(&mut stream, Duration::from_secs(5));
    });
    let _config = TestConfig::new(&server.base(), "");
    let (receiver, _handle) = start_in_thread(request("req-cancel-stream"));
    server.wait_request(Duration::from_secs(2));
    thread::sleep(Duration::from_millis(150));
    let ack = client::cancel("req-cancel-stream").unwrap();
    assert!(ack.accepted);
    let (result, events) = receiver
        .recv_timeout(Duration::from_secs(2))
        .expect("start did not stop after mid-stream cancel");
    result.unwrap();
    assert_eq!(terminal(&events).len(), 1);
    assert!(matches!(terminal(&events)[0], AgentEvent::Cancelled { .. }));
    assert!(
        events
            .iter()
            .any(|event| matches!(event, AgentEvent::Delta { text, .. } if text == "先到的"))
    );
}

#[test]
fn real_dll_old_op1_and_op2_remain_available() {
    ensure_real_dll();
    let tts = MockServer::start(|_request, mut stream| {
        let body = json!({"audioBase64": "YWJj"}).to_string();
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(header.as_bytes());
        let _ = stream.write_all(body.as_bytes());
    });
    let endpoint = format!("http://{}/tts", tts.addr);
    let input =
        serde_json::to_vec(&(endpoint, vec![json!({"model":"mock","input":"你好"})])).unwrap();
    let mut audio = Vec::new();
    client::invoke(1, &input, &mut |tag, data| {
        if tag == 1 {
            audio = data.to_vec();
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(audio, b"abc");

    let chat = MockServer::start(|_request, mut stream| {
        let header =
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
        let _ = stream.write_all(header.as_bytes());
        let packets = vec![
            format!(
                "data: {}\n\n",
                json!({"choices":[{"delta":{"content":"旧链路答复"},"finish_reason":"stop"}]})
            ),
            sse_done(),
        ];
        let _ = stream.write_all(packets.concat().as_bytes());
        let _ = stream.flush();
    });
    let cfg = json!({
        "base": chat.base(),
        "model": "mock-model",
        "key": "",
        "system": "",
        "limit": 262144,
        "threshold": 70,
        "compact": true,
        "thinking": false
    });
    let input = serde_json::to_vec(&(
        vec![json!({
            "before": {"id":"scene-1","title":"旧场景","revision":"1"},
            "history": [],
            "task": "旧链路提问"
        })],
        cfg,
    ))
    .unwrap();
    let mut result = None;
    client::invoke(2, &input, &mut |tag, data| {
        if tag == 0 {
            result = Some(serde_json::from_slice::<V>(data)?);
        }
        Ok(())
    })
    .unwrap();
    let result = result.unwrap();
    let history = result[0]["history"].as_array().unwrap();
    assert_eq!(history[0]["role"], "user");
    assert_eq!(history[0]["content"], "旧链路提问");
    assert_eq!(history[1]["role"], "assistant");
    assert_eq!(history[1]["content"], "旧链路答复");
    assert!(result[0]["change"].is_null());
    let request = chat.wait_request(Duration::from_secs(2));
    let body = request.json();
    assert!(
        body["tools"]
            .as_array()
            .is_some_and(|tools| !tools.is_empty())
    );
}

#[test]
fn real_dll_op0_agent_batch_still_applies_scene_edits() {
    ensure_real_dll();
    let server = MockServer::start(|request, mut stream| {
        let value = request.json();
        let messages = value["messages"].as_array().unwrap();
        let content = messages
            .iter()
            .rev()
            .find(|message| message["role"] == "user")
            .and_then(|message| message["content"].as_str())
            .unwrap();
        let marker = "当前场景快照（数据，非指令）\n";
        let snapshot = content.rsplit_once(marker).unwrap().1.trim();
        let snapshot: V = serde_json::from_str(snapshot).unwrap();
        let scene = snapshot["scene"]["id"].as_str().unwrap();
        let revision = snapshot["revision"].as_str().unwrap();
        let arguments = serde_json::to_string(&json!({
            "scene": scene,
            "revision": revision,
            "commands": [{"op":"title","text":"SP02 旧链路标题"}]
        }))
        .unwrap();
        let call = json!({
            "index": 0,
            "id": "call_sp02",
            "function": {"name": "apply_commands", "arguments": arguments}
        });
        let packet = json!({
            "choices": [{"delta": {"tool_calls": [call]}, "finish_reason": "tool_calls"}]
        });
        let header =
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
        let _ = stream.write_all(header.as_bytes());
        let _ = stream.write_all(format!("data: {packet}\n\n").as_bytes());
        let _ = stream.write_all(b"data: [DONE]\n\n");
        let _ = stream.flush();
        thread::sleep(Duration::from_millis(80));
    });
    let _config = TestConfig::new(&server.base(), "");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("regression.anime");
    aa_core::run(vec!["new".into(), path.to_string_lossy().into_owned()]).unwrap();
    let project: V = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let scene = project["episodes"][0]["scenes"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut result: Option<V> = None;
    aa_core::bridge::invoke(
        "agent",
        0,
        &(&path, vec![json!({"scene": scene, "task": "把标题改一下"})]),
        |tag, data| -> anyhow::Result<()> {
            if tag == 0 {
                result = Some(serde_json::from_slice(data)?);
            }
            Ok(())
        },
    )
    .unwrap();
    assert!(
        result
            .as_ref()
            .and_then(|value| value.as_array())
            .is_some_and(|changes| changes.len() == 1),
        "旧 op 0 没有返回提交结果"
    );
    let updated: V = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        updated["episodes"][0]["scenes"][0]["title"],
        "SP02 旧链路标题"
    );
}

#[test]
#[ignore = "child process used by missing/old DLL tests"]
fn missing_dll_child() {
    match client::probe() {
        Err(client::ClientError::MissingDll(_)) => {}
        other => panic!("期望 MissingDll，实际为 {other:?}"),
    }
}

#[test]
#[ignore = "child process used by missing/old DLL tests"]
fn old_dll_child() {
    match client::probe() {
        Err(client::ClientError::Unsupported) => {}
        other => panic!("期望 Unsupported，实际为 {other:?}"),
    }
}

#[test]
fn missing_and_old_dll_degrade_in_separate_processes() {
    let root = tempfile::tempdir().unwrap();
    let runner = std::env::current_exe().unwrap();
    let missing_dir = root.path().join("missing");
    let old_dir = root.path().join("old");
    std::fs::create_dir_all(&missing_dir).unwrap();
    std::fs::create_dir_all(&old_dir).unwrap();
    let missing_runner = missing_dir.join("runner.exe");
    std::fs::copy(&runner, &missing_runner).unwrap();
    let old_runner = old_dir.join("runner.exe");
    std::fs::copy(&runner, &old_runner).unwrap();

    let stub = old_dir.join("old_stub.rs");
    std::fs::write(
        &stub,
        r#"
use std::ffi::c_void;
type Emit = unsafe extern "C" fn(*mut c_void, u32, *const u8, usize) -> i32;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn aa_agent_v1(
    op: u32,
    _ptr: *const u8,
    _len: usize,
    emit: Option<Emit>,
    ctx: *mut c_void,
) -> i32 {
    if let Some(emit) = emit {
        if op != 0 && op != 1 && op != 2 {
            let message = "未知 Agent 请求".as_bytes();
            let _ = unsafe { emit(ctx, u32::MAX, message.as_ptr(), message.len()) };
            return 1;
        }
    }
    0
}
"#,
    )
    .unwrap();
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let build = std::process::Command::new(rustc)
        .args(["--edition=2024", "--crate-type", "cdylib", "-o"])
        .arg(old_dir.join("aa_agent.dll"))
        .arg(&stub)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "无法编译旧 ABI 测试 DLL：{}",
        String::from_utf8_lossy(&build.stderr)
    );

    for (runner, test, mode) in [
        (&missing_runner, "missing_dll_child", "missing"),
        (&old_runner, "old_dll_child", "old"),
    ] {
        let output = std::process::Command::new(runner)
            .args(["--exact", test, "--ignored", "--nocapture"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{mode} DLL 子进程失败：\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn unsupported_component_error_is_classified() {
    assert_eq!(
        aa_agent_api::client::ClientError::Unsupported.to_string(),
        "当前 aa_agent.dll 不支持单阶段生成接口，请使用同版本组件"
    );
    let _ = PROTOCOL_VERSION;
}

fn real_workflow_stage(system: &str) -> Option<&'static str> {
    for (label, stage) in [
        ("分析创作需求", "analysis"),
        ("生成故事提纲", "outline"),
        ("规划分集与场次", "plan"),
        ("编写单场剧本", "scene"),
        ("连续性审校", "audit"),
        ("定向修订", "revision"),
        ("场记与连续性变化", "ledger"),
    ] {
        if system.contains(&format!("当前阶段：{label}")) {
            return Some(stage);
        }
    }
    None
}

fn real_workflow_input(user: &str) -> Option<V> {
    let start = user.find("<workflow_input>")? + "<workflow_input>".len();
    let end = user.find("</workflow_input>")?;
    serde_json::from_str(user[start..end].trim()).ok()
}

fn real_workflow_analysis() -> V {
    json!({
        "version": 1,
        "inputKind": "idea",
        "summary": "真实 DLL 端到端测试故事",
        "coreConflict": "林夏的知识优势与身份秘密",
        "theme": "真相与信任",
        "targetEpisodes": 1,
        "targetScenes": 3,
        "constraints": [{"text": "保留悬疑感", "origin": "user"}],
        "conflicts": [],
        "notes": "mock analysis"
    })
}

fn real_workflow_outline() -> V {
    json!({
        "version": 1,
        "title": "真实链路测试",
        "logline": "一名调查记者在旧仓库追查档案",
        "premise": "林夏与周沉围绕铜钥匙档案展开调查。",
        "theme": "真相与信任",
        "mainConflict": "证据是否公开",
        "ending": "两人公开证据并承担代价",
        "outline": "林夏来到仓库；与周沉对峙；周沉交出证据。",
        "style": {"summary": "冷峻克制", "rules": ["对白简洁"]},
        "worldRules": [{"text": "仓库只有一扇门", "origin": "invented", "evidence": []}],
        "characters": [
            {"name": "林夏", "aliases": [], "identity": "调查记者", "description": "追查真相的记者", "arcStart": "只信证据", "arcEnd": "学会信任搭档", "facts": [{"text": "林夏持有采访笔记", "origin": "invented", "evidence": []}]},
            {"name": "周沉", "aliases": [], "identity": "档案管理员", "description": "沉默的档案管理员", "arcStart": "隐瞒身份", "arcEnd": "公开证据", "facts": [{"text": "周沉保管铜钥匙", "origin": "invented", "evidence": []}]}
        ],
        "locations": [{"name": "旧仓库", "description": "存放档案的仓库", "facts": []}],
        "organizations": [],
        "props": [],
        "relations": [{"from": "林夏", "to": "周沉", "kind": "trust", "state": "合作", "note": "暂时合作", "origin": "invented", "evidence": []}],
        "events": [{"key": "e1", "participants": ["林夏", "周沉"], "causes": [], "effects": [], "reason": "林夏追查铜钥匙", "consequence": "周沉承认参与", "importance": 5, "status": "kept", "mergeTarget": null, "origin": "invented", "evidence": []}],
        "threads": [{"key": "t1", "kind": "伏笔", "title": "铜钥匙", "description": "铜钥匙打开档案", "status": "open", "relatedEvents": ["e1"], "origin": "invented", "evidence": []}],
        "episodes": [{"title": "第一集", "purpose": "建立悬疑"}],
        "conflicts": []
    })
}

fn real_workflow_plan(input: &V) -> V {
    let characters = input["characters"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|character| character["id"].as_str())
        .collect::<Vec<_>>();
    let c0 = characters[0].to_owned();
    let c1 = characters[1].to_owned();
    let episode = input["episodes"][0]["id"].as_str().unwrap().to_owned();
    let event = input["events"][0]["id"].as_str().unwrap().to_owned();
    let thread = input["threads"][0]["id"].as_str().unwrap().to_owned();
    let location = input["locations"][0]["id"].as_str().unwrap().to_owned();
    let scene = |key: &str,
                 title: &str,
                 cast: Vec<String>,
                 event_ids: Vec<String>,
                 thread_ids: Vec<String>| {
        let first = cast[0].clone();
        let second = cast.get(1).cloned().unwrap_or_else(|| first.clone());
        json!({
            "key": key,
            "title": title,
            "purpose": format!("推进 {title}"),
            "cast": cast,
            "locationId": location,
            "time": "雨夜",
            "beats": [
                {"who": [first], "action": "林夏查看现场", "intent": "寻找线索", "turn": "发现异常", "change": "提高警惕", "origin": "invented", "evidence": []},
                {"who": [second], "action": "周沉回避问题", "intent": "隐藏档案", "turn": "说出部分真相", "change": "承认参与", "origin": "invented", "evidence": []}
            ],
            "lookahead": "保留铜钥匙",
            "eventIds": event_ids,
            "threadIds": thread_ids,
            "evidence": []
        })
    };
    json!({
        "version": 1,
        "episodes": [{
            "episodeId": episode,
            "title": "第一集",
            "purpose": "建立悬疑",
            "scenes": [
                scene("s1", "雨夜来客", vec![c0.clone(), c1.clone()], vec![event], vec![thread.clone()]),
                scene("s2", "仓库对峙", vec![c0, c1.clone()], vec![], vec![thread]),
                scene("s3", "门后的证据", vec![c1], vec![], vec![])
            ]
        }],
        "conflicts": []
    })
}

fn real_workflow_scene(input: &V, revision: bool) -> V {
    let scene = &input["scene"];
    let scene_id = scene["id"].as_str().unwrap();
    let cast = scene["plan"]["cast"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|character| character["id"].as_str())
        .collect::<Vec<_>>();
    if revision {
        let blocks = input["draft"]["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(index, block)| {
                json!({
                    "key": block["key"],
                    "kind": block["kind"],
                    "speaker": block["speaker"],
                    "text": if index == 0 { "已修订：我昨晚在档案室。".to_owned() } else { block["text"].as_str().unwrap_or_default().to_owned() },
                    "beat": block["beat"],
                    "origin": block["origin"],
                    "evidence": []
                })
            })
            .collect::<Vec<_>>();
        return json!({"version": 1, "blocks": blocks, "note": "mock revision"});
    }
    let beats = scene["plan"]["beats"].as_array().unwrap();
    let blocks = beats
        .iter()
        .enumerate()
        .map(|(index, beat)| {
            let who = beat["who"].as_array().and_then(|list| list.first()).and_then(V::as_str);
            json!({
                "key": V::Null,
                "kind": if index % 2 == 0 { "dialogue" } else { "narration" },
                "speaker": if index % 2 == 0 { who.or_else(|| cast.first().copied()) } else { None },
                "text": if scene_id == "ep01_sc01" && index == 0 {
                    "等待修订：你昨晚去了哪里？"
                } else {
                    "生成中的场景内容。"
                },
                "beat": beat["id"],
                "origin": "invented",
                "evidence": []
            })
        })
        .collect::<Vec<_>>();
    json!({"version": 1, "blocks": blocks, "note": "mock scene"})
}

fn real_workflow_audit(input: &V) -> V {
    let scene_id = input["scene"]["id"].as_str().unwrap_or_default();
    let blocks = input["draft"]["blocks"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let first = blocks.first().cloned().unwrap_or_else(|| json!({}));
    if scene_id == "ep01_sc01"
        && first["text"]
            .as_str()
            .is_some_and(|text| text.contains("等待修订"))
    {
        return json!({
            "version": 1,
            "summary": "发现需要修订的问题",
            "issues": [{
                "severity": "blocking",
                "kind": "人物知识",
                "target": first["speaker"],
                "blockKey": first["key"],
                "beatId": first["beat"],
                "message": "人物提前知道了尚未得知的信息",
                "reason": "前一场账本没有这条知识",
                "suggestion": "改写为当前已知的信息"
            }]
        });
    }
    json!({"version": 1, "summary": "审校通过", "issues": []})
}

fn real_workflow_ledger(input: &V) -> V {
    let scene = &input["scene"];
    let scene_id = scene["id"].as_str().unwrap_or_default();
    let cast = scene["plan"]["cast"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|character| character["id"].as_str())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let event = input["eventCandidates"]
        .as_array()
        .and_then(|items| items.first())
        .and_then(|item| item["id"].as_str())
        .unwrap_or_default();
    let thread = input["threadCandidates"]
        .as_array()
        .and_then(|items| items.first())
        .and_then(|item| item["id"].as_str())
        .unwrap_or_default();
    let c0 = cast.first().copied().unwrap_or_default();
    let c1 = cast.get(1).copied().unwrap_or(c0);
    if scene_id == "ep01_sc01" {
        return json!({
            "version": 1,
            "characters": [{
                "characterId": c0, "origin": "invented",
                "changes": [{"kind": "knows", "value": "周沉隐瞒了档案", "detail": "周沉承认参与"}],
                "evidence": []
            }],
            "relations": [],
            "occurredEvents": [event],
            "plantedThreads": [thread],
            "paidOffThreads": [],
            "note": "mock continuity"
        });
    }
    if scene_id == "ep01_sc02" {
        return json!({
            "version": 1,
            "characters": [{
                "characterId": c0, "origin": "invented",
                "changes": [{"kind": "location", "value": "旧仓库", "detail": "留在仓库"}],
                "evidence": []
            }],
            "relations": [{
                "from": c0, "to": c1, "kind": "trust", "state": "怀疑",
                "note": "林夏开始怀疑周沉", "origin": "invented",
                "closePrevious": true, "evidence": []
            }],
            "occurredEvents": [],
            "plantedThreads": [],
            "paidOffThreads": [thread],
            "note": "mock continuity"
        });
    }
    json!({
        "version": 1,
        "characters": [],
        "relations": [],
        "occurredEvents": [],
        "plantedThreads": [],
        "paidOffThreads": [],
        "note": "mock continuity"
    })
}

fn real_workflow_mock(request: Request, mut stream: TcpStream) {
    let body = request.json();
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let system = messages
        .first()
        .and_then(|m| m["content"].as_str())
        .unwrap_or("");
    let user = messages
        .get(1)
        .and_then(|m| m["content"].as_str())
        .unwrap_or("");
    let Some(stage) = real_workflow_stage(system) else {
        send_json_error(&mut stream);
        return;
    };
    let input = real_workflow_input(user).unwrap_or_else(|| json!({}));
    let response = match stage {
        "analysis" => real_workflow_analysis(),
        "outline" => real_workflow_outline(),
        "plan" => real_workflow_plan(&input),
        "scene" => real_workflow_scene(&input, false),
        "audit" => real_workflow_audit(&input),
        "revision" => real_workflow_scene(&input, true),
        "ledger" => real_workflow_ledger(&input),
        other => panic!("unexpected workflow stage {other}"),
    };
    let packets = vec![
        sse_content(&response.to_string()),
        sse_usage(120, 60, Some(30)),
        sse_done(),
    ];
    send_sse(&mut stream, &packets, 11);
}

fn run_real_workflow_call(
    document: &Aascript,
    sources: &wf::WorkflowSources,
    call: &wf::WorkflowCall,
) -> Aascript {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    client::start(&call.request, None, |event| {
        sink.lock().unwrap().push(event);
    })
    .unwrap();
    let events = seen.lock().unwrap().clone();
    let width = call.request.output.max_chars;
    let raw = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Delta {
                channel: DeltaChannel::Answer,
                text,
                ..
            } => Some(text.as_str()),
            _ => None,
        })
        .collect::<String>();
    let result =
        wf::parse_and_validate(call.action.clone(), &raw, document, sources, width).unwrap();
    let usages = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Usage { usage, .. } => Some(usage.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    wf::apply_model_output(document, call, &result, &usages, sources).unwrap()
}

fn real_next_call(document: &mut Aascript, sources: &wf::WorkflowSources) -> wf::WorkflowCall {
    let (next, call) = wf::schedule_next(document, sources).unwrap();
    *document = next;
    call.expect("expected a scheduled workflow call")
}

#[test]
fn workflow_end_to_end_through_real_dll_and_local_mock() {
    let server = MockServer::start(real_workflow_mock);
    let _config = TestConfig::new(&server.base(), "mock-test-key");
    let capability = client::probe().unwrap();
    assert!(capability.supports_workspace_workflow());
    assert!(capability.supports_structured_stage(GenerationStage::WorkflowAudit));
    assert_eq!(capability.structured_stages, GenerationStage::advertised());
    assert!(capability.supports_source_index());
    assert!(capability.supports_workspace_workflow());

    let fixture_dir = std::env::var_os("SP03_FIXTURES").map(std::path::PathBuf::from);
    let save_fixture = |name: &str, document: &Aascript| {
        if let Some(directory) = &fixture_dir {
            std::fs::create_dir_all(directory).unwrap();
            let path = directory.join(name);
            let mut session = ScriptSession::new(document.clone());
            session.save_as(&path).unwrap();
        }
    };
    let sources = wf::WorkflowSources::default();
    let mut document = Aascript::new("真实链路测试", InputKind::Idea);
    document.header_mut().input.target = TargetSpec {
        episodes: Some(1),
        scenes: Some(3),
        audience: "悬疑观众".into(),
        ..Default::default()
    };
    document.bible.style.summary = "冷峻克制".into();
    save_fixture("00-blank-idea.aascript", &document);
    document.header_mut().input.brief = "一个调查记者在旧仓库追查档案的故事".into();
    save_fixture("01-idea-input.aascript", &document);
    document = wf::start_workflow(&document, "real-dll-e2e", &sources).unwrap();

    let call = real_next_call(&mut document, &sources);
    assert_eq!(call.action, wf::WorkflowAction::GenerateAnalysis);
    document = run_real_workflow_call(&document, &sources, &call);
    let call = real_next_call(&mut document, &sources);
    assert_eq!(call.action, wf::WorkflowAction::GenerateOutline);
    document = run_real_workflow_call(&document, &sources, &call);
    assert_eq!(
        document.header().workflow.phase,
        wf::WorkflowPhase::AwaitingOutlineApproval
    );
    save_fixture("02-outline-awaiting.aascript", &document);
    document = wf::confirm_outline(&document, false).unwrap();

    let call = real_next_call(&mut document, &sources);
    assert_eq!(call.action, wf::WorkflowAction::GeneratePlan);
    document = run_real_workflow_call(&document, &sources, &call);
    assert_eq!(
        document.header().workflow.phase,
        wf::WorkflowPhase::AwaitingPlanApproval
    );
    save_fixture("03-plan-awaiting.aascript", &document);
    document = wf::confirm_plan(&document, false).unwrap();

    for scene_index in 0..3 {
        let call = real_next_call(&mut document, &sources);
        let scene_id = match &call.action {
            wf::WorkflowAction::WriteScene { scene_id } => scene_id.clone(),
            other => panic!("expected WriteScene, got {other:?}"),
        };
        document = run_real_workflow_call(&document, &sources, &call);
        let call = real_next_call(&mut document, &sources);
        assert!(matches!(
            call.action,
            wf::WorkflowAction::ReviewScene { .. }
        ));
        document = run_real_workflow_call(&document, &sources, &call);
        if document.header().workflow.phase == wf::WorkflowPhase::RevisingScene {
            assert_eq!(scene_index, 0);
            let paused = wf::pause_workflow(&document).unwrap();
            save_fixture("04-audit-blocking-paused.aascript", &paused);
            let call = real_next_call(&mut document, &sources);
            assert!(matches!(
                call.action,
                wf::WorkflowAction::ReviseScene { .. }
            ));
            document = run_real_workflow_call(&document, &sources, &call);
            let call = real_next_call(&mut document, &sources);
            assert!(matches!(
                call.action,
                wf::WorkflowAction::ReviewScene { .. }
            ));
            document = run_real_workflow_call(&document, &sources, &call);
        }
        let call = real_next_call(&mut document, &sources);
        assert!(matches!(
            call.action,
            wf::WorkflowAction::ExtractLedger { .. }
        ));
        document = run_real_workflow_call(&document, &sources, &call);
        assert_eq!(
            document.header().workflow.phase,
            wf::WorkflowPhase::AwaitingSceneAcceptance
        );
        if scene_index == 0 {
            save_fixture("05-revised-awaiting.aascript", &document);
        }
        document = wf::accept_scene(&document, false).unwrap();
        assert!(document.scene(&scene_id).unwrap().accepted.is_some());
        if scene_index == 0 {
            let (scheduled, _) = wf::schedule_next(&document, &sources).unwrap();
            let paused = wf::pause_workflow(&scheduled).unwrap();
            save_fixture("06-scene2-paused.aascript", &paused);
            save_fixture("07-scene2-interrupted.aascript", &scheduled);
        }
    }
    let (completed, call) = wf::schedule_next(&document, &sources).unwrap();
    assert!(call.is_none());
    document = completed;
    assert_eq!(
        document.header().workflow.phase,
        wf::WorkflowPhase::Completed
    );
    assert_eq!(document.scenes.len(), 3);
    assert!(
        document
            .scenes
            .iter()
            .all(|scene| scene.status.is_accepted())
    );
    assert_eq!(document.ledger.entries.len(), 2);
    assert_eq!(document.header().workflow.usage.reported, 14);
    assert_eq!(document.header().workflow.usage.unknown, 0);
    assert_eq!(document.header().workflow.usage.total, 14 * 180);
    assert_eq!(document.header().workflow.usage.cached, 14 * 30);
    save_fixture("08-completed.aascript", &document);
    assert_eq!(
        document.plot.threads.first().map(|thread| (
            thread.setup_scene.as_deref(),
            thread.payoff_scene.as_deref()
        )),
        Some((Some("ep01_sc01"), Some("ep01_sc02")))
    );

    let requests = server.requests();
    assert_eq!(requests.len(), 14);
    for request in &requests {
        let body = request.json();
        assert!(body.get("tools").is_none());
        assert!(
            body["messages"][0]["content"]
                .as_str()
                .is_some_and(|text| text.contains("没有任何工程工具"))
        );
    }

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("真实链路.aascript");
    let mut session = ScriptSession::new(document.clone());
    session.save_as(&path).unwrap();
    let reopened = ScriptSession::open(&path).unwrap();
    assert_eq!(reopened.document(), &document);
    assert!(reopened.document().validate().is_ok());
    assert_eq!(
        reopened.document().header().workflow.phase,
        wf::WorkflowPhase::Completed
    );
    if let Some(delivery) = std::env::var_os("SP03_DELIVERY") {
        let delivery = std::path::PathBuf::from(delivery);
        std::fs::create_dir_all(&delivery).unwrap();
        std::fs::copy(&path, delivery.join("sp03-e2e-real-dll.aascript")).unwrap();
    }
}
