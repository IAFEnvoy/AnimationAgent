//! SP05 end-to-end verification through the real Release workbench EXE, real
//! `aa_agent.dll`, and a local mock HTTP/SSE model endpoint. Run explicitly:
//!   cargo test -p screenplay --release --features smoke-index,smoke-workflow \
//!     --test sp05_gui_e2e -- --ignored --nocapture
//! The EXE path is `SP05_SCREENPLAY_EXE`, or the default verification target.
#![cfg(windows)]

use screenplay_core::source_index::normalize::normalize_bytes;
use screenplay_core::source_index::summary::AdaptationRange;
use screenplay_core::*;
use serde_json::{Value as V, json};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const SOURCE_NAME: &str = "长夜玉佩.txt";
const LATE_SENTINEL: &str = "第一百章独有秘密不应外发";

fn delivery_dir() -> PathBuf {
    let path = std::env::var_os("SP05_DELIVERY_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/sp05-delivery")
                .canonicalize()
                .unwrap_or_else(|_| {
                    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/sp05-delivery")
                })
        });
    std::fs::create_dir_all(path.join("fixtures")).unwrap();
    std::fs::create_dir_all(path.join("screenshots")).unwrap();
    std::fs::create_dir_all(path.join("logs")).unwrap();
    path
}

fn screenplay_exe() -> PathBuf {
    if let Some(path) = std::env::var_os("SP05_SCREENPLAY_EXE") {
        return PathBuf::from(path);
    }
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let candidates = [
        workspace.join("target/sp05-smoke-target/release/screenplay.exe"),
        workspace.join("target/release/screenplay.exe"),
    ];
    for candidate in candidates {
        if candidate.is_file() {
            return candidate;
        }
    }
    panic!("SP05_SCREENPLAY_EXE 未设置，且找不到验证版 screenplay.exe。请先构建 --features smoke-index,smoke-workflow 的 Release 验证包。");
}

fn source_text() -> String {
    let mut text = String::new();
    for index in 1..=120 {
        let title = match index {
            1 => "雨夜玉佩".to_owned(),
            2 => "旧仓库来客".to_owned(),
            3 => "灯下线索".to_owned(),
            4 => "周沉的记录".to_owned(),
            5 => "雨声里的脚步".to_owned(),
            6 => "玉佩的来历".to_owned(),
            7 => "失踪多年".to_owned(),
            8 => "第一次合作".to_owned(),
            _ => format!("长夜线索{index}"),
        };
        text.push_str(&format!("第{index}章 {title}\n"));
        text.push_str(&format!(
            "林夏在第{index}夜的旧仓库里检查失踪多年的玉佩，周沉在灯下记录线索，雨声压低了脚步。\n\n"
        ));
        for paragraph in 0..12 {
            text.push_str(&format!(
                "第{index}夜的雨落在窗棂上，灯火微微摇晃，林夏与周沉沿着旧档案寻找真相，记下第{}条线索。\n\n",
                paragraph + 1
            ));
        }
        if index == 100 {
            text.push_str("第一百章独有秘密不应外发。\n\n");
        }
    }
    text
}

fn write_source(path: &Path, text: &str) {
    std::fs::write(path, text.as_bytes()).unwrap();
}

fn new_blank_document(source_path: &Path) -> Aascript {
    let mut document = Aascript::new("长夜玉佩 · 小说取材测试", InputKind::Novel);
    document.header_mut().input.brief =
        "改编为雨夜悬疑短剧：保留林夏与周沉调查失踪玉佩的主线、旧仓库地点和克制气氛。".into();
    document.header_mut().input.target = TargetSpec {
        episodes: Some(1),
        scenes: Some(1),
        audience: "悬疑短剧观众".into(),
        episode_minutes: Some(20),
        narrative_pov: "第三人称限制视角".into(),
        narration: "克制，不解释全部真相".into(),
        ..Default::default()
    };
    document.add_constraint("保留林夏与周沉调查失踪玉佩的主线");
    document.add_constraint("雨夜旧仓库，悬疑克制，不新增核心事实");
    document.bible.style.summary = "雨夜冷色悬疑，节奏克制".into();
    document.add_style_rule("单条对白不超过 40 字");
    let fingerprint = fingerprint_file(source_path).unwrap();
    document.attach_external_source(source_path, &fingerprint).unwrap();
    // Keep the fixture portable inside the fixtures directory; never embed text.
    document.references.files[0].path = SOURCE_NAME.to_owned();
    document.references.files[0].title = "长夜玉佩".into();
    document.sources.materials[0].title = "长夜玉佩".into();
    document
}

fn save_doc(path: &Path, document: &Aascript) {
    screenplay_core::package::write(path, document, true).unwrap();
}

fn read_doc(path: &Path) -> Aascript {
    screenplay_core::package::read(path).unwrap()
}

#[derive(Clone, Debug)]
struct Captured {
    body: V,
    raw: String,
    answer_kind: String,
    received_at: Instant,
}

#[derive(Clone, Default)]
struct MockPolicy {
    long_summaries: bool,
    fail_group_at: Option<usize>,
    revision_once: bool,
    repair_once: bool,
}

struct MockServer {
    addr: SocketAddr,
    captured: Arc<Mutex<Vec<Captured>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    delay_ms: u64,
}

impl MockServer {
    fn start(delay_ms: u64) -> Self {
        Self::start_with_policy(delay_ms, MockPolicy::default())
    }

    fn start_with_policy(delay_ms: u64, policy: MockPolicy) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let captured: Arc<Mutex<Vec<Captured>>> = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let captured_thread = captured.clone();
        let stop_thread = stop.clone();
        let policy_thread = policy.clone();
        let handle = thread::spawn(move || {
            while !stop_thread.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let captured = captured_thread.clone();
                        let policy = policy_thread.clone();
                        thread::spawn(move || {
                            let Ok(raw) = read_request(&stream) else {
                                return;
                            };
                            let received_at = Instant::now();
                            let mut stream = stream;
                            let body: V = serde_json::from_slice(&raw).unwrap_or(V::Null);
                            let prior_audits = captured
                                .lock()
                                .unwrap()
                                .iter()
                                .filter(|item| {
                                    workflow_input(&item.body).is_some_and(|(system, _)| {
                                        system.contains("当前角色：连续性审校")
                                    })
                                })
                                .count();
                            let prior_analysis = captured
                                .lock()
                                .unwrap()
                                .iter()
                                .filter(|item| {
                                    workflow_input(&item.body).is_some_and(|(system, _)| {
                                        system.contains("当前角色：总编剧（需求分析）")
                                    })
                                })
                                .count();
                            let group_index = captured
                                .lock()
                                .unwrap()
                                .iter()
                                .filter(|item| item.answer_kind.starts_with("group"))
                                .count();
                            let analysis_request = workflow_input(&body).is_some_and(|(system, _)| {
                                system.contains("当前角色：总编剧（需求分析）")
                            });
                            if policy.repair_once && analysis_request && prior_analysis == 0 {
                                captured.lock().unwrap().push(Captured {
                                    raw: String::from_utf8_lossy(&raw).into_owned(),
                                    body,
                                    answer_kind: "workflow-invalid-json".into(),
                                    received_at,
                                });
                                if delay_ms > 0 {
                                    thread::sleep(Duration::from_millis(delay_ms));
                                }
                                let invalid = "这是第一次故意返回的非法 JSON，用来验证同范围格式修复。";
                                let packets = vec![
                                    sse_content(invalid),
                                    sse_usage(123, 45, Some(10)),
                                    sse_done(),
                                ];
                                send_sse(&mut stream, &packets);
                                return;
                            }
                            match answer_for(&body, &policy, prior_audits) {
                                Some((content, kind)) => {
                                    if kind == "group" && policy.fail_group_at == Some(group_index) {
                                        captured.lock().unwrap().push(Captured {
                                            raw: String::from_utf8_lossy(&raw).into_owned(),
                                            body,
                                            answer_kind: "group-failed".into(),
                                            received_at,
                                        });
                                        if delay_ms > 0 {
                                            thread::sleep(Duration::from_millis(delay_ms));
                                        }
                                        send_error(&mut stream);
                                        return;
                                    }
                                    captured.lock().unwrap().push(Captured {
                                        raw: String::from_utf8_lossy(&raw).into_owned(),
                                        body,
                                        answer_kind: kind,
                                        received_at,
                                    });
                                    if delay_ms > 0 {
                                        thread::sleep(Duration::from_millis(delay_ms));
                                    }
                                    let split = content
                                        .char_indices()
                                        .nth(24)
                                        .map(|(index, _)| index)
                                        .unwrap_or(content.len());
                                    let packets = vec![
                                        sse_content(&content[..split]),
                                        sse_content(&content[split..]),
                                        sse_usage(123, 45, Some(10)),
                                        sse_done(),
                                    ];
                                    send_sse(&mut stream, &packets);
                                }
                                None => {
                                    captured.lock().unwrap().push(Captured {
                                        raw: String::from_utf8_lossy(&raw).into_owned(),
                                        body,
                                        answer_kind: "UNRECOGNIZED".into(),
                                        received_at,
                                    });
                                    if delay_ms > 0 {
                                        thread::sleep(Duration::from_millis(delay_ms));
                                    }
                                    send_error(&mut stream);
                                }
                            }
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
            delay_ms,
        }
    }
    fn base(&self) -> String {
        format!("http://{}/v1", self.addr)
    }
    fn requests(&self) -> Vec<Captured> {
        self.captured.lock().unwrap().clone()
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

fn read_request(mut stream: &TcpStream) -> std::io::Result<Vec<u8>> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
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
        assert!(buffer.len() < 128 * 1024, "request headers too large");
    };
    let head = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
    let mut content_length = 0usize;
    for line in head.split("\r\n").skip(1) {
        if let Some((name, value)) = line.split_once(':')
            && name.trim().eq_ignore_ascii_case("content-length")
        {
            content_length = value.trim().parse().unwrap_or(0);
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
    Ok(buffer[body_start..body_start + content_length].to_vec())
}

fn sse_content(text: &str) -> String {
    format!(
        "data: {}\n\n",
        json!({"choices":[{"delta":{"content":text}}]})
    )
}
fn sse_usage(prompt: u64, completion: u64, cached: Option<u64>) -> String {
    let usage = json!({
        "prompt_tokens": prompt, "completion_tokens": completion,
        "total_tokens": prompt + completion,
        "prompt_tokens_details": cached.map(|value| json!({"cached_tokens": value})),
    });
    format!("data: {}\n\n", json!({"choices":[],"usage":usage}))
}
fn sse_done() -> String {
    "data: [DONE]\n\n".to_owned()
}
fn send_sse(stream: &mut TcpStream, packets: &[String]) {
    let header = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
    if stream.write_all(header.as_bytes()).is_err() {
        return;
    }
    let body = packets.concat();
    for part in body.as_bytes().chunks(11) {
        if stream.write_all(part).is_err() {
            return;
        }
        let _ = stream.flush();
        thread::sleep(Duration::from_millis(1));
    }
}
fn send_error(stream: &mut TcpStream) {
    let body = r#"{"error":{"message":"unrecognized SP05 mock request"}}"#;
    let header = format!(
        "HTTP/1.1 500 Internal Server Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body.as_bytes());
    let _ = stream.flush();
}

fn workflow_input(body: &V) -> Option<(String, V)> {
    let messages = body["messages"].as_array()?;
    let system = messages
        .iter()
        .filter(|message| message["role"] == "system")
        .filter_map(|message| message["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let user = messages
        .iter()
        .find(|message| message["role"] == "user")?["content"]
        .as_str()?;
    let start_marker = "<workflow_input>\n";
    let start = user.find(start_marker)? + start_marker.len();
    let end = user[start..].find("\n</workflow_input>")? + start;
    let input: V = serde_json::from_str(&user[start..end]).ok()?;
    Some((system, input))
}

fn unique_prefix(text: &str) -> String {
    let chars = text.chars().collect::<Vec<_>>();
    for length in 36..=chars.len().min(180) {
        let prefix = chars[..length].iter().collect::<String>();
        if text.matches(&prefix).count() == 1 && !prefix.trim().is_empty() {
            return prefix;
        }
    }
    chars.iter().take(120).collect()
}

fn evidence_ref(input: &V) -> V {
    let chunk = &input["allowedChunks"][0];
    let excerpt = unique_prefix(chunk["text"].as_str().unwrap());
    json!({"chunkId": chunk["chunkId"], "excerpt": excerpt})
}

fn answer_for(body: &V, policy: &MockPolicy, prior_audits: usize) -> Option<(String, String)> {
    let (system, input) = workflow_input(body)?;
    let answer = if system.contains("当前输出契约：source.material v1") {
        let text = input["text"].as_str()?;
        let excerpt = unique_prefix(text);
        let chunk_id = input["chunkId"].clone();
        let title = input["chapterTitle"].as_str().unwrap_or("章");
        let quote = json!({"chunkId": chunk_id, "excerpt": excerpt});
        json!({
            "version": 1,
            "chunkId": chunk_id,
            "summary": format!("{title}：林夏在雨夜旧仓库检查失踪多年的玉佩，周沉在灯下记录线索。"),
            "characters": [
                {"name": "林夏", "aliases": [], "identity": "查案者"},
                {"name": "周沉", "aliases": [], "identity": "线索记录者"}
            ],
            "relations": [],
            "events": [{
                "key": "e1", "summary": "林夏在旧仓库发现失踪多年的玉佩",
                "participants": ["林夏", "周沉"], "prerequisites": [], "result": "两人继续追查玉佩来历",
                "time": "雨夜", "location": "旧仓库", "propsBefore": [], "propsAfter": ["发现玉佩"],
                "evidence": [quote]
            }],
            "threads": [{
                "key": "t1", "kind": "伏笔", "title": "玉佩来历",
                "state": "planted", "relatedEventKeys": ["e1"], "evidence": [quote]
            }],
            "unresolved": [],
            "evidence": [quote]
        }).to_string()
    } else if system.contains("当前输出契约：source.group v2") {
        let cards = input["children"].as_array().cloned().unwrap_or_default();
        let summary = cards.iter().filter_map(|card| card["content"]["summary"].as_str()).take(3).collect::<Vec<_>>().join("；");
        let level = input["level"].as_u64().unwrap_or(1);
        let summary = if policy.long_summaries {
            let marker = match level {
                1 => ("甲", 1_150usize),
                2 => ("乙", 6_400usize),
                _ => ("丙", 3_200usize),
            };
            format!(
                "第{level}层摘要的核心剧情、角色状态变化、关键地点、因果链、伏笔回收与未解决冲突：{}",
                marker.0.repeat(marker.1)
            )
        } else {
            format!("阶段摘要：{summary}")
        };
        json!({
            "version": 2, "groupId": input["groupId"], "childIds": input["childIds"],
            "summary": summary,
            "keyPoints": ["林夏在旧仓库检查玉佩", "周沉记录线索并保留秘密", "雨夜悬疑主线推进"],
            "characters": ["林夏", "周沉"], "characterChanges": [], "locations": ["旧仓库"],
            "events": ["发现玉佩"], "causalLinks": ["失踪玉佩引出调查"], "relations": [],
            "threads": ["玉佩来历"], "timeline": ["雨夜"], "unresolved": [], "evidence": []
        }).to_string()
    } else if system.contains("当前角色：总编剧（需求分析）") {
        json!({
            "version": 1, "inputKind": "novel",
            "summary": "林夏与周沉在雨夜旧仓库追查失踪玉佩的悬疑故事",
            "coreConflict": "玉佩失踪真相与隐瞒之间的冲突", "theme": "真相与信任",
            "targetEpisodes": 1, "targetScenes": 1,
            "constraints": [{"text": "保留林夏与周沉调查失踪玉佩的主线", "origin": "user"}],
            "conflicts": [], "notes": "使用分层索引摘要与受限原文证据，不读取整本。"
        }).to_string()
    } else if system.contains("当前角色：总编剧（故事提纲）") {
        let ev = evidence_ref(&input);
        json!({
            "version": 1, "title": "长夜玉佩",
            "logline": "林夏与周沉在雨夜旧仓库追查失踪多年的玉佩",
            "premise": "雨夜，林夏在旧仓库发现失踪多年的玉佩，周沉记录线索并隐瞒部分真相。",
            "theme": "真相需要信任", "mainConflict": "调查真相与隐瞒之间的冲突",
            "ending": "两人选择继续追查玉佩来历",
            "outline": "第一场雨夜旧仓库发现玉佩，两人完成第一次试探与合作。",
            "style": {"summary": "雨夜冷色悬疑，节奏克制", "rules": ["单条对白不超过 40 字"]},
            "worldRules": [{"text": "失踪多年的玉佩出现在旧仓库", "origin": "source", "evidence": [ev]}],
            "characters": [
                {"name": "林夏", "aliases": [], "identity": "查案者", "description": "在雨夜检查线索的人", "arcStart": "独自查案", "arcEnd": "选择与周沉合作", "facts": [{"text": "林夏在旧仓库检查玉佩", "origin": "source", "evidence": [ev]}]},
                {"name": "周沉", "aliases": [], "identity": "线索记录者", "description": "在灯下记录线索的人", "arcStart": "保留秘密", "arcEnd": "参与调查", "facts": [{"text": "周沉记录线索", "origin": "source", "evidence": [ev]}]}
            ],
            "locations": [{"name": "旧仓库", "description": "雨夜中的查案地点", "facts": [{"text": "线索来自旧仓库", "origin": "source", "evidence": [ev]}]}],
            "organizations": [],
            "props": [{"name": "玉佩", "description": "失踪多年的关键物证", "facts": [{"text": "玉佩失踪多年", "origin": "source", "evidence": [ev]}]}],
            "relations": [{"from": "林夏", "to": "周沉", "kind": "trust", "state": "试探合作", "note": "共同查案", "origin": "source", "evidence": [ev]}],
            "events": [{"key": "e1", "participants": ["林夏", "周沉"], "causes": [], "effects": [], "reason": "调查旧仓库的玉佩", "consequence": "两人开始合作", "importance": 5, "status": "kept", "mergeTarget": null, "origin": "source", "evidence": [ev]}],
            "threads": [{"key": "t1", "kind": "伏笔", "title": "玉佩来历", "description": "玉佩为何失踪多年", "status": "open", "relatedEvents": ["e1"], "origin": "source", "evidence": [ev]}],
            "episodes": [{"title": "第一集", "purpose": "雨夜旧仓库的第一次查案"}], "conflicts": []
        }).to_string()
    } else if system.contains("当前角色：分集与分场规划") {
        let ev = evidence_ref(&input);
        let episode = input["episodes"][0]["id"].as_str()?.to_owned();
        let characters = input["characters"].as_array()?.clone();
        let lin = characters.iter().find(|c| c["name"] == "林夏")?["id"].as_str()?.to_owned();
        let zhou = characters.iter().find(|c| c["name"] == "周沉")?["id"].as_str()?.to_owned();
        let location = input["locations"][0]["id"].clone();
        let event = input["events"][0]["id"].clone();
        let thread = input["threads"][0]["id"].clone();
        json!({
            "version": 1,
            "episodes": [{
                "episodeId": episode, "title": "第一集", "purpose": "雨夜旧仓库查案",
                "scenes": [{
                    "key": "s1", "title": "雨夜玉佩", "purpose": "让林夏与周沉在旧仓库第一次试探合作",
                    "cast": [lin.clone(), zhou.clone()], "locationId": location, "time": "雨夜",
                    "beats": [
                        {"who": [lin], "action": "林夏在旧仓库检查玉佩", "intent": "确认物证", "turn": "发现失踪多年的玉佩", "change": "林夏决定追查", "origin": "source", "evidence": [ev]},
                        {"who": [zhou], "action": "周沉记录线索", "intent": "保留部分秘密", "turn": "周沉同意合作", "change": "两人建立试探合作", "origin": "source", "evidence": [ev]}
                    ],
                    "lookahead": "后续追查玉佩来历", "eventIds": [event], "threadIds": [thread], "evidence": [ev]
                }]
            }], "conflicts": []
        }).to_string()
    } else if system.contains("当前角色：单场编剧") || system.contains("当前角色：定向修订") {
        let ev = evidence_ref(&input);
        let scene = &input["scene"];
        let cast = scene["plan"]["cast"].as_array()?.clone();
        let beats = scene["plan"]["beats"].as_array()?.clone();
        let lin = cast[0]["id"].clone();
        let zhou = cast[1]["id"].clone();
        let b0 = beats[0]["id"].clone();
        let b1 = beats[1]["id"].clone();
        json!({
            "version": 1,
            "blocks": [
                {"key": null, "kind": "dialogue", "speaker": lin, "text": "这枚玉佩为何会在这里？", "beat": b0, "origin": "inferred", "evidence": []},
                {"key": null, "kind": "narration", "speaker": null, "text": "雨声压低了旧仓库里的脚步，林夏在灯下检查失踪多年的玉佩。", "beat": b0, "origin": "source", "evidence": [ev]},
                {"key": null, "kind": "dialogue", "speaker": zhou, "text": "先记下线索，再查它的来历。", "beat": b1, "origin": "inferred", "evidence": []}
            ],
            "note": "索引证据驱动的小说改编场景"
        }).to_string()
    } else if system.contains("当前角色：连续性审校") {
        if policy.revision_once && prior_audits == 0 {
            let block_key = input["draft"]["blocks"].as_array()?.first()?["key"].as_str()?.to_owned();
            let beat_id = input["scene"]["plan"]["beats"].as_array()?.first()?["id"].as_str()?.to_owned();
            json!({
                "version": 1,
                "summary": "第一轮审校发现一处需要定向修订的连续性问题。",
                "issues": [{
                    "severity": "blocking",
                    "kind": "场次目标",
                    "target": "开场台词",
                    "blockKey": block_key,
                    "beatId": beat_id,
                    "message": "开场台词与节拍的证据语气不一致，需要定向修订一次。",
                    "reason": "本场节拍要求动作更克制并贴近来源证据。",
                    "suggestion": "保留原有剧情事实，调整措辞后再次审校。"
                }]
            }).to_string()
        } else {
            json!({"version": 1, "summary": "时间线与证据引用一致，审校通过。", "issues": []}).to_string()
        }
    } else if system.contains("当前角色：场记") {
        json!({"version": 1, "characters": [], "relations": [], "occurredEvents": [], "plantedThreads": [], "paidOffThreads": [], "note": "本场未新增账本状态变化"}).to_string()
    } else {
        return None;
    };
    let kind = if system.contains("source.material v1") { "material" } else if system.contains("source.group v2") { "group" } else { "workflow" };
    let mut answer = answer;
    // The description path has the same useful shape but different fact
    // authority: never use `source` origin or evidence offsets for it.
    let request_kind = input["kind"]
        .as_str()
        .or_else(|| input["input"]["kind"].as_str());
    if kind == "workflow" && request_kind == Some("description") {
        let mut value: V = serde_json::from_str(&answer).ok()?;
        fn adjust(value: &mut V) {
            match value {
                V::Object(map) => {
                    if map.get("origin").and_then(V::as_str) == Some("source") {
                        map.insert("origin".into(), json!("inferred"));
                    }
                    if map.contains_key("evidence") {
                        map.insert("evidence".into(), json!([]));
                    }
                    if map.get("inputKind").and_then(V::as_str) == Some("novel") {
                        map.insert("inputKind".into(), json!("description"));
                    }
                    for child in map.values_mut() {
                        adjust(child);
                    }
                }
                V::Array(items) => {
                    for item in items {
                        adjust(item);
                    }
                }
                _ => {}
            }
        }
        adjust(&mut value);
        answer = value.to_string();
    }
    Some((answer, kind.into()))
}

struct ConfigEnv {
    old: Option<OsString>,
}
fn configure_mock(base: &str) -> ConfigEnv {
    let old = std::env::var_os("LOCALAPPDATA");
    let dir = delivery_dir().join("isolated-config");
    write_mock_config(&dir, base);
    unsafe { std::env::set_var("LOCALAPPDATA", &dir) };
    ConfigEnv { old }
}
fn write_mock_config(dir: &Path, base: &str) {
    let folder = dir.join("AnimationAgent");
    std::fs::create_dir_all(&folder).unwrap();
    let config = json!({
        "base": base, "model": "mock-model", "key": "mock-test-key",
        "system": "", "limit": 262144, "threshold": 70, "compact": true, "thinking": false
    });
    std::fs::write(folder.join("ai.bin"), protect(&serde_json::to_vec(&config).unwrap())).unwrap();
}
impl Drop for ConfigEnv {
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
    let input = CRYPT_INTEGER_BLOB { cbData: data.len().try_into().unwrap(), pbData: data.as_ptr().cast_mut() };
    let mut output = CRYPT_INTEGER_BLOB::default();
    let ok = unsafe {
        CryptProtectData(&input, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
    };
    assert_ne!(ok, 0, "DPAPI protect failed");
    let encrypted = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
    unsafe { LocalFree(output.pbData.cast()) };
    encrypted
}

fn run_gui(exe: &Path, doc: &Path, envs: &BTreeMap<&str, String>, timeout: Duration) -> Result<(), String> {
    let mut command = Command::new(exe);
    command.arg("--open").arg(doc);
    command
        .env("ANIMATION_AGENT_SCREENPLAY_INDEX_DIR", delivery_dir().join("fixtures/gui-index"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit());
    for (key, value) in envs {
        command.env(key, value);
    }
    let mut child: Child = command.spawn().map_err(|error| format!("无法启动验证版 EXE：{error}"))?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => return Err(format!("验证版 EXE 提前退出：{status}")),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(80)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("验证版 EXE 超时（{}s）：{}", timeout.as_secs(), doc.display()));
            }
            Err(error) => return Err(format!("等待 EXE 失败：{error}")),
        }
    }
}

fn base_envs() -> BTreeMap<&'static str, String> {
    let mut envs = BTreeMap::new();
    envs.insert("ANIMATION_AGENT_SCREENPLAY_CAPTURE", String::new());
    envs.insert("ANIMATION_AGENT_SCREENPLAY_CAPTURE_EXIT", "1".into());
    envs.insert("ANIMATION_AGENT_SCREENPLAY_CAPTURE_FRAME", "12".into());
    envs
}

fn launch_capture(exe: &Path, doc: &Path, shot: &Path, extra: &[(&str, &str)], timeout: Duration) -> Result<(), String> {
    let mut envs = base_envs();
    envs.insert("ANIMATION_AGENT_SCREENPLAY_CAPTURE", shot.display().to_string());
    for (key, value) in extra {
        envs.insert(key, (*value).to_owned());
    }
    let result = run_gui(exe, doc, &envs, timeout);
    if let Err(error) = &result {
        eprintln!("GUI run failed for {}: {error}", shot.display());
    }
    result
}

fn write_request_log(name: &str, requests: &[Captured]) {
    let mut out = String::new();
    for (index, request) in requests.iter().enumerate() {
        out.push_str(&json!({
            "index": index, "kind": request.answer_kind,
            "bytes": request.raw.len(), "request": request.body
        }).to_string());
        out.push('\n');
    }
    std::fs::write(delivery_dir().join("logs").join(name), out).unwrap();
}

#[test]
#[ignore = "需要先从独立验证 target 构建带 smoke-index,smoke-workflow 的 Release EXE"]
fn sp05_real_gui_real_dll_mock_http_e2e_and_screenshots() {
    let exe = screenplay_exe();
    assert!(exe.is_file(), "EXE 不存在：{}", exe.display());
    let delivery = delivery_dir();
    let fixtures = delivery.join("fixtures");
    let shots = delivery.join("screenshots");
    // Clean only generated SP05 fixture artifacts, never user files.
    if fixtures.join("gui-index").exists() {
        std::fs::remove_dir_all(fixtures.join("gui-index")).unwrap();
    }
    let raw_text = source_text();
    assert!(normalize_bytes(raw_text.as_bytes()).unwrap().char_count() > 60_000);
    let source_path = fixtures.join(SOURCE_NAME);
    write_source(&source_path, &raw_text);
    let blank_doc = new_blank_document(&source_path);
    let blank_path = fixtures.join("sp05-导入前.aascript");
    save_doc(&blank_path, &blank_doc);

    // First launch: no index yet, view shows explicit local-index action. No
    // model endpoint is configured for this invocation and zero requests occur.
    launch_capture(&exe, &blank_path, &shots.join("00-novel-import-before-index.png"),
        &[("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"), ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1")],
        Duration::from_secs(25)).unwrap();
    assert!(shots.join("00-novel-import-before-index.png").is_file());

    // Local index build on the actual verification EXE. No key/config; must
    // not need any model service and must not embed the novel.
    let local_path = fixtures.join("sp05-本地索引.aascript");
    std::fs::copy(&blank_path, &local_path).unwrap();
    launch_capture(&exe, &local_path, &shots.join("01-long-index-local-complete.png"),
        &[("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"), ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "local"), ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1")],
        Duration::from_secs(35)).unwrap();
    let mut local_document = read_doc(&local_path);
    let normalized = normalize_bytes(raw_text.as_bytes()).unwrap();
    assert!(!local_document.sources.index.generation.is_empty(), "local index was not saved");
    assert_eq!(local_document.sources.index.chapters.len(), 120);
    assert!(local_document.sources.index.chapters.iter().any(|chapter| chapter.chunk_count > 0));
    assert!(local_document.sources.index.cards.is_empty());
    assert!(local_document.sources.materials.iter().all(|material| material.content.is_none()));
    assert_eq!(local_document.references.files[0].path, SOURCE_NAME);
    // Use a bounded selected range (first 8 chapters) for all online steps.
    let usable = local_document.sources.index.chapters.iter().filter(|chapter| chapter.chunk_count > 0).map(|chapter| chapter.key.clone()).collect::<Vec<_>>();
    assert!(usable.len() >= 8);
    local_document.sources.index.range = Some(AdaptationRange { start_chapter: usable[0].clone(), end_chapter: usable[7].clone() });
    save_doc(&local_path, &local_document);
    // Local-only views (cache loaded from SQLite, no external source read by
    // opening; explicit view only). These assert no network request below.
    let view_server = MockServer::start(0);
    let _config = configure_mock(&view_server.base());
    launch_capture(&exe, &local_path, &shots.join("02-chapter-list-and-preview.png"),
        &[("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"), ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1")],
        Duration::from_secs(25)).unwrap();
    launch_capture(&exe, &local_path, &shots.join("03-adaptation-range-and-preview.png"),
        &[("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"), ("ANIMATION_AGENT_SCREENPLAY_INDEX_CHAPTER", "2"), ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1")],
        Duration::from_secs(25)).unwrap();
    assert!(view_server.requests().is_empty(), "local browsing/search must make zero model calls");

    // Consent dialog: auto-open with material, but do NOT confirm. Zero requests.
    let consent_doc = fixtures.join("sp05-外发确认.aascript");
    std::fs::copy(&local_path, &consent_doc).unwrap();
    launch_capture(&exe, &consent_doc, &shots.join("04-consent.png"),
        &[("ANIMATION_AGENT_SCREENPLAY_SMOKE", "consent"), ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "material"), ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1")],
        Duration::from_secs(25)).unwrap();
    assert!(view_server.requests().is_empty(), "refusing/unconfirmed consent must make zero requests");
    assert_eq!(read_doc(&consent_doc).sources.index.cards.len(), 0);

    // Real material progress through DLL + delayed mock SSE; process exits on
    // capture while checkpointed, not at the end. Assert partial checkpoint.
    let progress_doc = fixtures.join("sp05-资料进度.aascript");
    std::fs::copy(&local_path, &progress_doc).unwrap();
    let progress_server = MockServer::start(240);
    drop(_config);
    let _config = configure_mock(&progress_server.base());
    launch_capture(&exe, &progress_doc, &shots.join("05-material-progress.png"),
        &[("ANIMATION_AGENT_SCREENPLAY_SMOKE", "material-progress"), ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "material"), ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_CONFIRM", "1"), ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WHEN", "material-progress")],
        Duration::from_secs(35)).unwrap();
    let progress_requests = progress_server.requests();
    assert!(progress_requests.len() >= 2, "progress screenshot should be taken after real completed chunks, got {}", progress_requests.len());
    write_request_log("sp05-progress-requests.jsonl", &progress_requests);
    let progress_saved = read_doc(&progress_doc);
    assert!(!progress_saved.sources.index.cards.is_empty(), "checkpoint must persist completed cards");
    assert!(progress_saved.sources.index.tasks.iter().any(|task| task.status == screenplay_core::source_index::summary::TaskStatus::Pending || task.status == screenplay_core::source_index::summary::TaskStatus::Done));

    // Full pipeline: materialize selected range (8 chunks -> 8 cards + group),
    // then outline/plan/scene/audit/ledger/accept through actual op 3 + HTTP/SSE.
    let e2e_doc = fixtures.join("sp05-e2e-run.aascript");
    std::fs::copy(&local_path, &e2e_doc).unwrap();
    let e2e_server = MockServer::start(8);
    drop(_config);
    let _config = configure_mock(&e2e_server.base());
    launch_capture(&exe, &e2e_doc, &shots.join("06-e2e-completed.png"),
        &[("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"), ("ANIMATION_AGENT_SCREENPLAY_AGENT_MODE", "create"),
          ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "material"), ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_CONFIRM", "1"),
          ("ANIMATION_AGENT_SCREENPLAY_WORKFLOW_START", "1"), ("ANIMATION_AGENT_SCREENPLAY_WORKFLOW_AUTO_CONFIRM", "1"),
          ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_COMPLETE", "1")],
        Duration::from_secs(120)).unwrap();
    let requests = e2e_server.requests();
    write_request_log("sp05-e2e-requests.jsonl", &requests);
    let kinds = requests.iter().map(|request| request.answer_kind.as_str()).collect::<Vec<_>>();
    eprintln!("E2E kinds: {kinds:?}");
    assert!(kinds.iter().any(|kind| *kind == "material"));
    assert!(kinds.iter().any(|kind| *kind == "group"), "hierarchical group summary was not requested: {kinds:?}");
    assert!(kinds.iter().filter(|kind| **kind == "workflow").count() >= 6, "workflow stages missing: {kinds:?}");
    assert!(!kinds.iter().any(|kind| *kind == "UNRECOGNIZED"), "unrecognized request in log");
    let final_document = read_doc(&e2e_doc);
    assert_eq!(final_document.header().workflow.phase, WorkflowPhase::Completed, "workflow did not complete");
    assert_eq!(final_document.scenes.len(), 1);
    let scene = &final_document.scenes[0];
    assert!(scene.status.is_accepted() && scene.accepted.is_some());
    assert!(final_document.sources.index.cards.len() >= 8, "cards {}", final_document.sources.index.cards.len());
    assert!(!final_document.sources.index.groups.is_empty());
    assert!(final_document.sources.index.usage.reported >= 1, "server usage must be persisted");
    assert!(final_document.sources.index.usage.total > 0);
    assert!(!final_document.sources.index.usage.label().contains("估算"));
    assert!(!final_document.sources.evidence.is_empty());
    let chars = normalized.text.chars().collect::<Vec<_>>();
    for evidence in &final_document.sources.evidence {
        let actual = chars[evidence.start as usize..evidence.end as usize].iter().collect::<String>();
        assert_eq!(actual, evidence.excerpt, "stored evidence offset must match normalized source");
        assert!(!actual.trim().is_empty());
    }
    assert!(final_document.sources.materials.iter().all(|material| material.content.is_none()));
    let doc_bytes = std::fs::metadata(&e2e_doc).unwrap().len();
    assert!(doc_bytes < 3 * 1024 * 1024, "aascript must not embed full source/cache: {doc_bytes}");
    assert_eq!(std::fs::read_to_string(&source_path).unwrap().as_bytes(), raw_text.as_bytes(), "source must remain read-only during import");
    let total_body_chars = requests.iter().map(|request| request.raw.chars().count()).max().unwrap();
    assert!(total_body_chars < 130_000, "a single request must stay bounded: {total_body_chars}");
    let fixture_text = fixtures.display().to_string();
    for request in &requests {
        assert!(!request.raw.contains(LATE_SENTINEL), "unselected chapter leaked: {}", request.answer_kind);
        assert!(
            !request.raw.contains("第9章 ") && !request.raw.contains("第10章 "),
            "chapter outside selected range 1..8 leaked: {}",
            request.answer_kind
        );
        assert!(!request.raw.contains(&fixture_text), "local fixture path leaked: {}", request.answer_kind);
        assert!(!request.raw.contains("E:\\\\Rust") && !request.raw.contains("E:\\\\Rust"), "local path leaked");
        assert!(!request.raw.contains("source-incremental") && !request.raw.contains("source-change"));
        assert!(request.raw.len() < 200_000, "request body too large ({})", request.raw.len());
    }
    // Count selected material chunks sent: one per chunk, no whole-book chunk.
    let material_bodies = requests.iter().filter(|r| r.answer_kind == "material").collect::<Vec<_>>();
    assert!(!material_bodies.is_empty());
    assert!(
        material_bodies.len() < final_document.sources.index.cards.len(),
        "repeat materialization should reuse SQLite checkpoint cards: {} network calls for {} cards",
        material_bodies.len(),
        final_document.sources.index.cards.len()
    );
    for captured in &material_bodies {
        let (_, input) = workflow_input(&captured.body).unwrap();
        assert!(input["text"].as_str().unwrap().chars().count() <= 1200);
        assert!(input.get("path").is_none() && input.get("filePath").is_none());
    }
    let final_fixture = fixtures.join("sp05-已采纳.aascript");
    std::fs::copy(&e2e_doc, &final_fixture).unwrap();

    // Disk source changed without refreshing the index: cached content remains
    // viewable offline, but an explicit online action must reject stale
    // summaries/evidence before any new request is sent.
    let stale_disk_source = fixtures.join("source-stale-disk.txt");
    write_source(
        &stale_disk_source,
        &raw_text.replace("林夏在第1夜", "林夏在未知的一夜"),
    );
    let stale_disk_doc = fixtures.join("sp05-来源未刷新.aascript");
    let mut stale_disk = read_doc(&final_fixture);
    stale_disk.references.files[0].path = "source-stale-disk.txt".into();
    save_doc(&stale_disk_doc, &stale_disk);
    let requests_before = e2e_server.requests().len();
    launch_capture(&exe, &stale_disk_doc, &shots.join("14-stale-disk-blocked.png"),
        &[("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"), ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "material"),
          ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_CONFIRM", "1"), ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1")],
        Duration::from_secs(25)).unwrap();
    assert_eq!(e2e_server.requests().len(), requests_before, "stale disk source must be rejected before any model request");
    assert_eq!(read_doc(&stale_disk_doc).sources.index.cards.len(), final_document.sources.index.cards.len());

    // Evidence highlight: re-open the saved accepted document, load SQLite
    // cache only, select saved evidence and capture. No network calls.
    let evidence_server = MockServer::start(0);
    drop(_config);
    let _config = configure_mock(&evidence_server.base());
    launch_capture(&exe, &final_fixture, &shots.join("07-evidence-highlight.png"),
        &[("ANIMATION_AGENT_SCREENPLAY_SMOKE", "evidence"), ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1")],
        Duration::from_secs(25)).unwrap();
    assert!(evidence_server.requests().is_empty(), "reopening/viewing evidence must not call model");
    // Narrow 1000x640 window.
    launch_capture(&exe, &final_fixture, &shots.join("11-narrow-1000x640.png"),
        &[("ANIMATION_AGENT_SCREENPLAY_SMOKE", "evidence"), ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1"),
          ("ANIMATION_AGENT_SCREENPLAY_WINDOW", "1000x640")],
        Duration::from_secs(25)).unwrap();
    // Normal workflow regression view after reopening accepted work.
    launch_capture(&exe, &final_fixture, &shots.join("12-workflow-regression.png"),
        &[("ANIMATION_AGENT_SCREENPLAY_SMOKE", "scene"), ("ANIMATION_AGENT_SCREENPLAY_LEFT_TAB", "review"),
          ("ANIMATION_AGENT_SCREENPLAY_AGENT_MODE", "create"), ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1")],
        Duration::from_secs(25)).unwrap();
    assert!(evidence_server.requests().is_empty());

    // Incremental: insert a preface and append a new chapter, rebind the copy to
    // that file, rebuild locally (zero model calls). Existing evidence moves
    // with identical chapter identities and accepted scene remains valid.
    let incremental_source = fixtures.join("source-incremental.txt");
    let incremental_text = format!("新增前言：这只是前插的一段文字，不属于旧稿正文。\n\n{raw_text}\n第121章 新雨夜\n这是后来新增的一章，旧章节与旧证据没有变化。\n");
    write_source(&incremental_source, &incremental_text);
    let incremental_doc = fixtures.join("sp05-增量重建.aascript");
    let mut incremental = read_doc(&final_fixture);
    incremental.references.files[0].path = "source-incremental.txt".into();
    let old_evidence = incremental.sources.evidence.clone();
    let old_accepted = incremental.scenes[0].accepted.clone();
    save_doc(&incremental_doc, &incremental);
    launch_capture(&exe, &incremental_doc, &shots.join("08-incremental-rebuild.png"),
        &[("ANIMATION_AGENT_SCREENPLAY_SMOKE", "incremental"), ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "local"), ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1")],
        Duration::from_secs(35)).unwrap();
    assert!(evidence_server.requests().is_empty(), "local incremental rebuild must not call model");
    let incremental_after = read_doc(&incremental_doc);
    assert!(!incremental_after.scenes[0].stale, "unchanged evidence should remain valid after preface insertion");
    let block_semantics = |blocks: &[ScriptBlock]| {
        blocks
            .iter()
            .map(|block| {
                (
                    block.key.clone(),
                    block.kind,
                    block.speaker.clone(),
                    block.text.clone(),
                    block.beat.clone(),
                    block.origin,
                    block.source_refs.clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        block_semantics(&incremental_after.scenes[0].accepted.as_ref().unwrap().blocks),
        block_semantics(&old_accepted.as_ref().unwrap().blocks),
        "accepted screenplay text/identity must be preserved while evidence offsets move"
    );
    assert!(incremental_after.sources.evidence.iter().zip(&old_evidence).any(|(new, old)| new.start != old.start || new.end != old.end), "preface must shift old evidence offsets");
    assert!(incremental_after.sources.index.last_change.as_ref().is_some_and(|change| change.added_chapters >= 1));
    assert!(incremental_after.sources.index.last_change.as_ref().is_some_and(|change| change.remapped_evidence > 0));
    assert!(!incremental_after.sources.index.last_change.as_ref().unwrap().message.contains("调用模型"));
    let normalized_incremental = normalize_bytes(incremental_text.as_bytes()).unwrap();
    let inc_chars = normalized_incremental.text.chars().collect::<Vec<_>>();
    for evidence in &incremental_after.sources.evidence {
        let actual = inc_chars[evidence.start as usize..evidence.end as usize].iter().collect::<String>();
        assert_eq!(actual, evidence.excerpt);
    }

    // Source semantic change breaks the old exact evidence: accepted text is
    // retained, scene becomes stale, old ledger rows are excluded.
    let changed_source = fixtures.join("source-change.txt");
    let accepted_excerpt = final_document.sources.evidence[0].excerpt.clone();
    let mut changed_text = format!("来源变化前言\n\n{raw_text}");
    if let Some(position) = changed_text.find(&accepted_excerpt) {
        changed_text.replace_range(position..position + accepted_excerpt.len(), "林夏发现原本的线索已经被人改写，玉佩也不在原处。");
    } else {
        // Replace a short distinctive phrase of the first evidence span.
        let phrase = "失踪多年的玉佩";
        changed_text = changed_text.replacen(phrase, "已经改变的信物", 3);
    }
    write_source(&changed_source, &changed_text);
    let changed_doc = fixtures.join("sp05-来源变化.aascript");
    let mut changed = read_doc(&final_fixture);
    changed.references.files[0].path = "source-change.txt".into();
    let changed_accepted = changed.scenes[0].accepted.clone();
    let ledger_before = changed.ledger.entries.len();
    save_doc(&changed_doc, &changed);
    launch_capture(&exe, &changed_doc, &shots.join("09-source-change.png"),
        &[("ANIMATION_AGENT_SCREENPLAY_SMOKE", "source-change"), ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "local"), ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1")],
        Duration::from_secs(35)).unwrap();
    assert!(evidence_server.requests().is_empty());
    let changed_after = read_doc(&changed_doc);
    assert!(changed_after.scenes[0].stale, "scene whose source evidence disappeared must be marked stale");
    assert_eq!(
        block_semantics(&changed_after.scenes[0].accepted.as_ref().unwrap().blocks),
        block_semantics(&changed_accepted.as_ref().unwrap().blocks),
        "accepted screenplay text must be preserved when source evidence is invalidated"
    );
    assert!(changed_after.ledger.entries.len() <= ledger_before);
    assert_eq!(changed_after.header().workflow.phase, WorkflowPhase::Paused);
    assert_eq!(changed_after.header().workflow.interaction.as_ref().map(|i| i.kind), Some(screenplay_core::workflow::InteractionKind::UpstreamChanged));
    assert!(changed_after.sources.index.last_change.as_ref().is_some_and(|change| !change.stale_scenes.is_empty() || change.remapped_evidence == 0));

    // Missing source file: local refresh fails operationally, saved document
    // and cache/evidence stay intact, no requests.
    let missing_doc = fixtures.join("sp05-缺失来源.aascript");
    let mut missing = read_doc(&final_fixture);
    missing.references.files[0].path = "missing-source-does-not-exist.txt".into();
    let missing_before = missing.sources.index.generation.clone();
    save_doc(&missing_doc, &missing);
    launch_capture(&exe, &missing_doc, &shots.join("10-missing-source.png"),
        &[("ANIMATION_AGENT_SCREENPLAY_SMOKE", "missing"), ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "local"), ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1")],
        Duration::from_secs(25)).unwrap();
    assert!(evidence_server.requests().is_empty());
    let missing_after = read_doc(&missing_doc);
    assert_eq!(missing_after.sources.index.generation, missing_before, "missing source must not clear old index or accepted screenplay");
    assert!(!missing_after.sources.evidence.is_empty());
    assert!(missing_after.scenes[0].accepted.is_some());

    // Old SP03/SP04 DLL downgrade: the current workbench still starts, but
    // long-source materialization is disabled because the old DLL lacks the
    // explicit `workflow_index` stage. It must not panic or silently fall back
    // to full-text/old-protocol calls; zero HTTP requests are expected.
    let legacy_dll = fixtures.join("legacy-dll/aa_agent.dll");
    if legacy_dll.is_file() {
        let legacy_dir = fixtures.join("legacy-runtime");
        std::fs::create_dir_all(&legacy_dir).unwrap();
        let legacy_exe = legacy_dir.join("screenplay.exe");
        std::fs::copy(&exe, &legacy_exe).unwrap();
        std::fs::copy(&legacy_dll, legacy_dir.join("aa_agent.dll")).unwrap();
        let legacy_doc = fixtures.join("sp05-旧DLL降级.aascript");
        std::fs::copy(&local_path, &legacy_doc).unwrap();
        let legacy_server = MockServer::start(0);
        drop(_config);
        let _config = configure_mock(&legacy_server.base());
        launch_capture(&legacy_exe, &legacy_doc, &shots.join("13-legacy-dll-downgrade.png"),
            &[("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"), ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "material"),
              ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_CONFIRM", "1"), ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1")],
            Duration::from_secs(25)).unwrap();
        assert!(legacy_server.requests().is_empty(), "old DLL must not receive unsupported workflow_index calls");
        assert_eq!(read_doc(&legacy_doc).sources.index.cards.len(), 0);
    }

    // Restore source used by final screenshot fixture? Fixtures use separate
    // paths; the canonical SOURCE_NAME was never modified by any scenario.
    assert_eq!(std::fs::read_to_string(&source_path).unwrap().as_bytes(), raw_text.as_bytes());
    // Verify required screenshots exist and are non-trivial PNGs.
    for name in [
        "00-novel-import-before-index.png", "01-long-index-local-complete.png",
        "02-chapter-list-and-preview.png", "03-adaptation-range-and-preview.png",
        "04-consent.png", "05-material-progress.png", "06-e2e-completed.png",
        "07-evidence-highlight.png", "08-incremental-rebuild.png", "09-source-change.png",
        "10-missing-source.png", "11-narrow-1000x640.png", "12-workflow-regression.png",
        "13-legacy-dll-downgrade.png",
        "14-stale-disk-blocked.png",
    ] {
        let path = shots.join(name);
        let meta = std::fs::metadata(&path).unwrap_or_else(|_| panic!("missing screenshot {}", path.display()));
        assert!(meta.len() > 10_000, "screenshot {} too small: {} bytes", name, meta.len());
    }
    let _ = e2e_server.delay_ms;
}

const R1_CROSS_SENTINEL: &str = "R1_CROSS_RANGE_OLD_SUMMARY_SENTINEL_DO_NOT_SEND_73A9";

fn small_source_text() -> String {
    let mut text = String::new();
    for index in 1..=9 {
        text.push_str(&format!("第{index}章 取证件{index}\n"));
        for paragraph in 1..=5 {
            text.push_str(&format!(
                "林夏与周沉在旧仓库核对第{index}份玉佩线索，记录员写下第{paragraph}条旁证，雨声压低脚步。\n\n"
            ));
        }
    }
    text
}

fn external_novel_document(source_path: &Path, title: &str) -> Aascript {
    let mut document = Aascript::new(title, InputKind::Novel);
    document.header_mut().input.brief =
        "按小说改编：保留林夏与周沉调查失踪玉佩的主线，不新增核心事实。".into();
    document.header_mut().input.target = TargetSpec {
        episodes: Some(1),
        scenes: Some(1),
        audience: "悬疑短剧观众".into(),
        episode_minutes: Some(20),
        narrative_pov: "第三人称限制视角".into(),
        narration: "克制，不解释全部真相".into(),
        ..Default::default()
    };
    document.add_constraint("保留林夏与周沉调查失踪玉佩的主线");
    document.add_constraint("不新增来源没有的核心事实");
    document.bible.style.summary = "雨夜冷色悬疑，节奏克制".into();
    let fingerprint = fingerprint_file(source_path).unwrap();
    document.attach_external_source(source_path, &fingerprint).unwrap();
    document.references.files[0].path = source_path.file_name().unwrap().to_string_lossy().into_owned();
    document.references.files[0].title = title.into();
    document.sources.materials[0].title = title.into();
    document
}

fn long_description_text() -> String {
    let mut text = String::new();
    let aliases = ["阿夏", "旧钟", "雨夜记录员"];
    let locations = ["旧仓库", "北岸灯塔", "钟表铺", "雨中车站"];
    for episode in 1..=42 {
        let alias = aliases[episode % aliases.len()];
        let location = locations[episode % locations.len()];
        text.push_str(&format!(
            "【片段{episode}】林夏（别名{alias}）与周沉在{location}核对失踪玉佩的第{episode}条线索。周沉保留着一封未寄出的信，信里提到二十年前的约定；这是尚未回收的伏笔。林夏想起母亲留下的半枚玉佩，决定先相信周沉一次。"
        ));
        for sentence in 1..=10 {
            text.push_str(&format!(
                "雨落在{location}的窗棂上，林夏与{alias}逐句比对档案与证词，发现每次反转都指向同一枚缺失的玉扣；周沉记录第{episode}-{sentence}条旁证，约定在下一处地点交换真相。钟表铺的老人说，先出现的结果未必是结局，前文的承诺会在后文逐一回收。"
            ));
        }
        if episode == 21 {
            text.push_str("重大反转：主动交出玉佩的人其实一直在保护林夏，周沉的沉默是为了拖延追兵。");
        }
        if episode == 42 {
            text.push_str("结局呼应开篇的雨夜约定：两人把真相写入档案，旧仓库的灯终于熄灭，但新线索仍留给未来。");
        }
        text.push_str("\n\n");
    }
    assert!(text.chars().count() > 45_000);
    text
}

fn r1_envs<'a>(extra: &[(&'a str, &'a str)]) -> BTreeMap<&'a str, String> {
    let mut envs = BTreeMap::new();
    envs.insert("ANIMATION_AGENT_SCREENPLAY_CAPTURE_EXIT", "1".into());
    envs.insert("ANIMATION_AGENT_SCREENPLAY_CAPTURE_FRAME", "12".into());
    for (key, value) in extra {
        envs.insert(key, (*value).to_owned());
    }
    envs
}

fn launch_r1(
    exe: &Path,
    doc: &Path,
    shot: &Path,
    extra: &[(&str, &str)],
    timeout: Duration,
) -> Result<(), String> {
    let mut envs = r1_envs(extra);
    envs.insert("ANIMATION_AGENT_SCREENPLAY_CAPTURE", shot.display().to_string());
    let result = run_gui(exe, doc, &envs, timeout);
    if let Err(error) = &result {
        eprintln!("R1 GUI run failed for {}: {error}", shot.display());
    }
    result
}

fn roles_in(requests: &[Captured]) -> usize {
    requests
        .iter()
        .filter(|request| {
            workflow_input(&request.body).is_some_and(|(system, _)| {
                system.contains("当前角色：定向修订")
            })
        })
        .count()
}

/// Clear only this test's generated SQLite summaries. The build/chunk cache is
/// kept; this isolates scenarios that reuse the same in-memory fixture document
/// ID but must start with no card/summary cache hits.
fn clear_r1_summary_cache(kind: Option<&str>) {
    let path = delivery_dir().join("fixtures/gui-index/index-v1.sqlite3");
    let connection = rusqlite::Connection::open(path).unwrap();
    if let Some(kind) = kind {
        connection
            .execute("DELETE FROM summaries WHERE kind=?1", rusqlite::params![kind])
            .unwrap();
    } else {
        connection.execute("DELETE FROM summaries", []).unwrap();
    }
}

#[test]
#[ignore = "需要隔离验证 Release EXE（smoke-index,smoke-workflow）与本地模拟服务"]
fn sp05_r1_recursive_gui_long_description_and_safety_e2e() {
    let exe = screenplay_exe();
    assert!(exe.is_file(), "EXE 不存在：{}", exe.display());
    let delivery = delivery_dir();
    let fixtures = delivery.join("fixtures");
    let shots = delivery.join("screenshots");
    let logs = delivery.join("logs");
    for dir in [&fixtures, &shots, &logs] {
        std::fs::create_dir_all(dir).unwrap();
    }
    // This is only the generated SP05-R1 isolated SQLite fixture directory.
    // Clear it so a clean test run really exercises all material HTTP calls;
    // no user cache or previous-round delivery is touched.
    let r1_cache = fixtures.join("gui-index");
    if r1_cache.exists() {
        std::fs::remove_dir_all(&r1_cache).unwrap();
    }
    let legacy = delivery.join("legacy-regression");
    for (from, to) in [
        ("screenshots/03-adaptation-range-and-preview.png", "03-range-selected.png"),
        ("screenshots/05-material-progress.png", "05-material-progress.png"),
        ("screenshots/08-incremental-rebuild.png", "13-incremental-rebuild.png"),
    ] {
        let source = legacy.join(from);
        let target = shots.join(to);
        if source.is_file() {
            std::fs::copy(source, &target).unwrap();
        } else {
            assert!(
                target.is_file(),
                "缺少 {}；请先运行上一轮真实 GUI 回归并输出到 {}",
                target.display(),
                legacy.display()
            );
        }
    }

    // Original 120-chapter fixture, local indexing only. No key is configured
    // to the model yet; these first launches must not contact a provider.
    let raw_text = source_text();
    let source_path = fixtures.join(SOURCE_NAME);
    write_source(&source_path, &raw_text);
    let blank = external_novel_document(&source_path, "长夜玉佩 · R1 多层摘要");
    let blank_path = fixtures.join("r1-初始来源.aascript");
    save_doc(&blank_path, &blank);
    launch_r1(
        &exe,
        &blank_path,
        &shots.join("01-initial-source.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1"),
        ],
        Duration::from_secs(25),
    )
    .unwrap();
    let local_path = fixtures.join("r1-层级本地索引.aascript");
    std::fs::copy(&blank_path, &local_path).unwrap();
    launch_r1(
        &exe,
        &local_path,
        &shots.join("01b-本地索引完成.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "local"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1"),
        ],
        Duration::from_secs(45),
    )
    .unwrap();
    let mut local_doc = read_doc(&local_path);
    assert_eq!(local_doc.sources.index.chapters.len(), 120);
    let all_keys = local_doc
        .sources
        .index
        .chapters
        .iter()
        .filter(|chapter| chapter.chunk_count > 0)
        .map(|chapter| chapter.key.clone())
        .collect::<Vec<_>>();
    local_doc.sources.index.range = Some(AdaptationRange {
        start_chapter: all_keys[0].clone(),
        end_chapter: all_keys[all_keys.len() - 1].clone(),
    });
    save_doc(&local_path, &local_doc);
    launch_r1(
        &exe,
        &local_path,
        &shots.join("03-range-selected.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1"),
        ],
        Duration::from_secs(25),
    )
    .unwrap();

    // Multi-level consent (120 chapters: L1/L2/L3), still zero HTTP requests.
    let consent_doc = fixtures.join("r1-多层外发确认.aascript");
    std::fs::copy(&local_path, &consent_doc).unwrap();
    let zero_server = MockServer::start(0);
    let mut config = configure_mock(&zero_server.base());
    launch_r1(
        &exe,
        &consent_doc,
        &shots.join("04-multilevel-consent.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "material"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1"),
        ],
        Duration::from_secs(30),
    )
    .unwrap();
    assert!(zero_server.requests().is_empty(), "未确认外发时不得有 HTTP 请求");
    assert!(read_doc(&consent_doc).sources.index.cards.is_empty());

    // Full 120-chapter hierarchy. Run 1 stops at L1 progress, run 2 at L2
    // progress, run 3 finishes all shared cache. The model is local mock only.
    let hierarchy_doc = fixtures.join("r1-层级摘要.aascript");
    std::fs::copy(&local_path, &hierarchy_doc).unwrap();
    drop(config);
    let server1 = MockServer::start_with_policy(
        5,
        MockPolicy {
            long_summaries: true,
            ..Default::default()
        },
    );
    config = configure_mock(&server1.base());
    launch_r1(
        &exe,
        &hierarchy_doc,
        &shots.join("06-L1-summary-progress.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "material"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_CONFIRM", "1"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WHEN", "summary-l1-progress"),
        ],
        Duration::from_secs(240),
    )
    .unwrap();
    let after_l1 = read_doc(&hierarchy_doc);
    assert_eq!(after_l1.sources.index.cards.len(), 120);
    assert!(after_l1.sources.index.groups.iter().any(|node| node.level == 1 && node.is_done()));
    assert_eq!(server1.requests().iter().filter(|request| request.answer_kind == "material").count(), 120);
    write_request_log("r1-hierarchy-run1.jsonl", &server1.requests());
    drop(config);
    let server2 = MockServer::start_with_policy(
        5,
        MockPolicy {
            long_summaries: true,
            ..Default::default()
        },
    );
    config = configure_mock(&server2.base());
    launch_r1(
        &exe,
        &hierarchy_doc,
        &shots.join("07-L2-summary-progress.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "material"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_CONFIRM", "1"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WHEN", "summary-l2-progress"),
        ],
        Duration::from_secs(180),
    )
    .unwrap();
    let after_l2 = read_doc(&hierarchy_doc);
    assert!(after_l2.sources.index.groups.iter().any(|node| node.level == 2 && node.is_done()));
    assert_eq!(server2.requests().iter().filter(|request| request.answer_kind == "material").count(), 0, "资料卡应从本地缓存复用");
    write_request_log("r1-hierarchy-run2.jsonl", &server2.requests());
    drop(config);
    let server3 = MockServer::start_with_policy(
        2,
        MockPolicy {
            long_summaries: true,
            ..Default::default()
        },
    );
    config = configure_mock(&server3.base());
    launch_r1(
        &exe,
        &hierarchy_doc,
        &shots.join("12-hierarchy-complete.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "material"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_CONFIRM", "1"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1"),
        ],
        Duration::from_secs(180),
    )
    .unwrap();
    let hierarchy = read_doc(&hierarchy_doc);
    let level1 = hierarchy.sources.index.groups.iter().filter(|node| node.level == 1 && node.is_done()).count();
    let level2 = hierarchy.sources.index.groups.iter().filter(|node| node.level == 2 && node.is_done()).count();
    let level3 = hierarchy.sources.index.groups.iter().filter(|node| node.level == 3 && node.is_done()).count();
    assert_eq!((level1, level2, level3), (15, 2, 0), "120 章在节点头部元数据计入预算后应停在完整的 L2 根节点");
    assert_eq!(hierarchy.sources.index.status, screenplay_core::source_index::IndexStatus::Ready);
    let allowed_refs = all_keys.iter().map(String::as_str).collect::<std::collections::BTreeSet<_>>();
    let hierarchy_coverage = screenplay_core::source_index::summary_tree::summary_tree_coverage(
        &hierarchy.sources.index,
        &allowed_refs,
    );
    assert!(hierarchy_coverage.complete, "顶层摘要必须完整覆盖全部 120 章");
    assert_eq!(hierarchy_coverage.covered_chapters.len(), 120);
    assert_eq!(hierarchy_coverage.frontier_ids.len(), 2);
    write_request_log("r1-hierarchy-run3.jsonl", &server3.requests());
    let hierarchy_requests = [server1.requests(), server2.requests(), server3.requests()].concat();
    write_request_log("r1-hierarchy-all-requests.jsonl", &hierarchy_requests);
    let max_hierarchy_body = hierarchy_requests.iter().map(|request| request.raw.len()).max().unwrap_or(0);
    assert!(max_hierarchy_body < 64 * 1024, "单次请求应远小于 64 KiB 文本/协议边界：{max_hierarchy_body}");

    // Narrow 20..=30 over an old full-book tree. Attach unique sentinel text
    // only to cross-boundary/outside ancestor summaries, keep all keys intact.
    let allowed = all_keys[19..=29].to_vec();
    let allowed_set = allowed.iter().cloned().collect::<std::collections::HashSet<_>>();
    let mut scope = hierarchy.clone();
    scope.sources.index.range = Some(AdaptationRange {
        start_chapter: allowed[0].clone(),
        end_chapter: allowed[allowed.len() - 1].clone(),
    });
    for node in &mut scope.sources.index.groups {
        if !node.member_chapters.iter().all(|key| allowed_set.contains(key)) {
            node.summary.push_str(R1_CROSS_SENTINEL);
        }
    }
    let scope_workflow = fixtures.join("r1-缩小范围-工作流.aascript");
    save_doc(&scope_workflow, &scope);
    let scope_consent = fixtures.join("r1-缩小范围-确认.aascript");
    std::fs::copy(&scope_workflow, &scope_consent).unwrap();
    let scope_material = fixtures.join("r1-缩小范围-资料重建.aascript");
    std::fs::copy(&scope_workflow, &scope_material).unwrap();

    drop(config);
    let scope_server = MockServer::start_with_policy(
        1,
        MockPolicy {
            revision_once: true,
            repair_once: true,
            ..Default::default()
        },
    );
    config = configure_mock(&scope_server.base());
    launch_r1(
        &exe,
        &scope_workflow,
        &shots.join("19-narrow-workflow-complete.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_AGENT_MODE", "create"),
            ("ANIMATION_AGENT_SCREENPLAY_WORKFLOW_START", "1"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_CONFIRM", "1"),
            ("ANIMATION_AGENT_SCREENPLAY_WORKFLOW_AUTO_CONFIRM", "1"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_COMPLETE", "1"),
        ],
        Duration::from_secs(120),
    )
    .unwrap();
    let scope_requests = scope_server.requests();
    let range_start = scope.sources.index.chapters[19].start;
    let range_end = scope.sources.index.chapters[29].end;
    let mut seen_roles = std::collections::BTreeSet::new();
    let mut allowed_chunk_total = 0usize;
    for request in &scope_requests {
        assert!(!request.raw.contains(R1_CROSS_SENTINEL), "跨范围旧摘要泄漏进真实 HTTP 请求体");
        let Some((system, input)) = workflow_input(&request.body) else {
            continue;
        };
        for role in [
            "总编剧（需求分析）", "总编剧（故事提纲）", "分集与分场规划",
            "单场编剧", "连续性审校", "定向修订", "场记",
        ] {
            if system.contains(role) {
                seen_roles.insert(role.to_owned());
            }
        }
        if let Some(chunks) = input["allowedChunks"].as_array() {
            for chunk in chunks {
                let start = chunk["start"].as_u64().unwrap();
                let end = chunk["end"].as_u64().unwrap();
                assert!(start >= range_start && end <= range_end, "外发片段越过 20–30 章：{start}–{end}");
                allowed_chunk_total += 1;
            }
        }
        if let Some(summaries) = input["sourceIndex"]["summaries"].as_array() {
            for clue in summaries {
                assert_eq!(clue["kind"], "chunk_card", "范围边界内不应使用任何跨范围旧摘要");
                let chapter_key = clue["chapterKey"].as_str().unwrap_or_default();
                assert!(allowed_set.contains(chapter_key), "摘要线索含范围外章节 {chapter_key}");
            }
        }
    }
    for role in ["总编剧（需求分析）", "总编剧（故事提纲）", "分集与分场规划", "单场编剧", "连续性审校", "定向修订", "场记"] {
        assert!(seen_roles.contains(role), "真实工作流缺少角色请求：{role}");
    }
    assert!(scope_requests.iter().any(|request| request.answer_kind == "workflow-invalid-json"), "未触发同范围格式修复");
    assert!(scope_requests.iter().filter(|request| request.answer_kind == "workflow").filter(|request| workflow_input(&request.body).is_some_and(|(system, _)| system.contains("当前角色：连续性审校"))).count() >= 2, "定向修订后应复审");
    assert!(roles_in(&scope_requests) >= 1, "应真实发出定向修订请求");
    assert!(allowed_chunk_total > 0);
    write_request_log("r1-scope-workflow-requests.jsonl", &scope_requests);
    let scope_after = read_doc(&scope_workflow);
    assert_eq!(scope_after.header().input.kind, InputKind::Novel);
    assert!(scope_after.scenes.iter().any(|scene| scene.accepted.is_some()));
    assert!(scope_after.sources.index.range_chapters().len() == 11);

    // Narrowed consent UI: verification completes in the background, consent
    // shows the user-confirmed 20–30 range, still zero model requests.
    drop(config);
    let consent_server = MockServer::start(0);
    config = configure_mock(&consent_server.base());
    launch_r1(
        &exe,
        &scope_consent,
        &shots.join("14-narrowed-range-consent.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "material"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1"),
        ],
        Duration::from_secs(30),
    )
    .unwrap();
    assert!(consent_server.requests().is_empty());

    // Material rebuilding inside the narrowed range: no cross-boundary old
    // summary may enter a real material request body.
    drop(config);
    let scope_material_server = MockServer::start(3);
    config = configure_mock(&scope_material_server.base());
    launch_r1(
        &exe,
        &scope_material,
        &shots.join("14b-scope-material-complete.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "material,material"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_CONFIRM", "1"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1"),
        ],
        Duration::from_secs(90),
    )
    .unwrap();
    let material_scope_requests = scope_material_server.requests();
    assert!(!material_scope_requests.is_empty());
    for request in &material_scope_requests {
        assert!(!request.raw.contains(R1_CROSS_SENTINEL));
    }
    write_request_log("r1-scope-material-requests.jsonl", &material_scope_requests);
    let scope_material_after = read_doc(&scope_material);
    assert!(scope_material_after.sources.index.groups.iter().all(|node| {
        node.member_chapters.iter().all(|key| allowed_set.contains(key))
    }));

    // Expired range endpoint stays failed; never silently falls back to book.
    let mut missing = hierarchy.clone();
    missing.sources.index.range.as_mut().unwrap().end_chapter = "deleted-endpoint-r1".into();
    let missing_path = fixtures.join("r1-范围端点失效.aascript");
    save_doc(&missing_path, &missing);
    drop(config);
    let missing_server = MockServer::start(0);
    config = configure_mock(&missing_server.base());
    launch_r1(
        &exe,
        &missing_path,
        &shots.join("15-missing-range-endpoint.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "material"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1"),
        ],
        Duration::from_secs(30),
    )
    .unwrap();
    assert!(missing_server.requests().is_empty(), "端点失效时请求数必须为 0");
    assert!(read_doc(&missing_path).sources.index.range_chapters().is_empty());

    // Background SHA verification progress screenshot. Use an 8 MiB valid
    // Chinese source that still satisfies byte/character limits. Test-only
    // pacing sleeps after real chunks are hashed; the displayed bytes are real.
    let mut large_text = String::from("大文件后台校验\n\n");
    while large_text.len() < 8 * 1024 * 1024 {
        large_text.push_str("雨夜里林夏与周沉在旧仓库逐页核对失踪玉佩的线索，灯火摇曳，档案翻动，远处的钟声提醒他们时间正在流逝。\n\n");
    }
    let large_source = fixtures.join("r1-后台校验大文件.txt");
    std::fs::write(&large_source, &large_text).unwrap();
    let mut large_doc = external_novel_document(&large_source, "大文件后台校验");
    large_doc.references.files[0].path = large_source.file_name().unwrap().to_string_lossy().into_owned();
    let large_doc_path = fixtures.join("r1-大文件本地索引.aascript");
    let large_doc_path_copy = large_doc_path.clone();
    save_doc(&large_doc_path, &large_doc);
    drop(config);
    let large_local_server = MockServer::start(0);
    config = configure_mock(&large_local_server.base());
    launch_r1(
        &exe,
        &large_doc_path,
        &shots.join("01c-large-local-index-complete.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "local"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1"),
        ],
        Duration::from_secs(120),
    )
    .unwrap();
    assert!(large_local_server.requests().is_empty());
    let large_ready = read_doc(&large_doc_path);
    assert!(!large_ready.sources.index.generation.is_empty());
    launch_r1(
        &exe,
        &large_doc_path_copy,
        &shots.join("02-source-verification-progress.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "material"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WHEN", "verify-progress"),
            ("ANIMATION_AGENT_SCREENPLAY_VERIFY_CHUNK_DELAY_MS", "30"),
        ],
        Duration::from_secs(120),
    )
    .unwrap();
    assert!(large_local_server.requests().is_empty(), "仅校验阶段不得开始外发");

    // 9-chapter control group for pause, cancellation/resume, failure/retry.
    let small_source = fixtures.join("r1-安全流程来源.txt");
    write_source(&small_source, &small_source_text());
    let small_blank = fixtures.join("r1-安全流程初始.aascript");
    save_doc(&small_blank, &external_novel_document(&small_source, "安全流程控制组"));
    let small_local = fixtures.join("r1-安全流程本地索引.aascript");
    std::fs::copy(&small_blank, &small_local).unwrap();
    launch_r1(
        &exe,
        &small_local,
        &shots.join("01d-small-local-ready.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "local"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1"),
        ],
        Duration::from_secs(45),
    )
    .unwrap();
    let mut small_doc = read_doc(&small_local);
    let small_keys = small_doc.sources.index.chapters.iter().map(|c| c.key.clone()).collect::<Vec<_>>();
    assert_eq!(small_keys.len(), 9);
    small_doc.sources.index.range = Some(AdaptationRange {
        start_chapter: small_keys[0].clone(),
        end_chapter: small_keys[8].clone(),
    });
    save_doc(&small_local, &small_doc);

    // Pause after first L1 checkpoint, capture the real paused UI, then use a
    // copy to resume: only the remaining summary node should be requested.
    let paused_doc = fixtures.join("r1-暂停中.aascript");
    std::fs::copy(&small_local, &paused_doc).unwrap();
    drop(config);
    let pause_server = MockServer::start(25);
    config = configure_mock(&pause_server.base());
    launch_r1(
        &exe,
        &paused_doc,
        &shots.join("08-material-paused.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "material"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_CONFIRM", "1"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_PAUSE", "1:0:2000"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WHEN", "material-paused"),
        ],
        Duration::from_secs(90),
    )
    .unwrap();
    let paused_saved = read_doc(&paused_doc);
    assert!(paused_saved.sources.index.groups.iter().any(|node| node.level == 1 && node.is_done()));
    let paused_requests = pause_server.requests();
    assert!(paused_requests.iter().any(|request| request.answer_kind == "group"));
    write_request_log("r1-pause-progress-requests.jsonl", &paused_requests);

    // Pause during the real per-chunk material phase as well: the request in
    // flight may finish, but the next material request waits for resume.
    let material_pause_doc = fixtures.join("r1-资料阶段暂停.aascript");
    std::fs::copy(&small_local, &material_pause_doc).unwrap();
    clear_r1_summary_cache(None);
    drop(config);
    let material_pause_server = MockServer::start(15);
    config = configure_mock(&material_pause_server.base());
    launch_r1(
        &exe,
        &material_pause_doc,
        &shots.join("08d-material-pause-complete.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "material"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_CONFIRM", "1"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_PAUSE", "0:2:850"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1"),
        ],
        Duration::from_secs(90),
    )
    .unwrap();
    let material_pause_times = material_pause_server
        .requests()
        .iter()
        .map(|request| request.received_at)
        .collect::<Vec<_>>();
    let material_gap = material_pause_times.windows(2).map(|w| w[1].duration_since(w[0])).max().unwrap_or_default();
    assert!(material_gap >= Duration::from_millis(650), "暂停期间仍连续发出资料卡请求：{material_gap:?}");
    assert_eq!(read_doc(&material_pause_doc).sources.index.status, screenplay_core::source_index::IndexStatus::Ready);
    clear_r1_summary_cache(None);

    let resume_doc = fixtures.join("r1-暂停后恢复.aascript");
    std::fs::copy(&paused_doc, &resume_doc).unwrap();
    drop(config);
    let resume_server = MockServer::start(8);
    config = configure_mock(&resume_server.base());
    launch_r1(
        &exe,
        &resume_doc,
        &shots.join("08b-resumed-from-checkpoint.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "material"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_CONFIRM", "1"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1"),
        ],
        Duration::from_secs(90),
    )
    .unwrap();
    let resume_requests = resume_server.requests();
    assert_eq!(resume_requests.iter().filter(|r| r.answer_kind == "material").count(), 0);
    assert_eq!(resume_requests.iter().filter(|r| r.answer_kind == "group").count(), 1, "恢复后只应请求未完成的摘要节点");
    assert_eq!(read_doc(&resume_doc).sources.index.status, screenplay_core::source_index::IndexStatus::Ready);

    // Timed pause/resume with normal delay: look at actual request arrival
    // timestamps. The pause creates a >=600 ms gap (no fabricated progress).
    let pause_timing_doc = fixtures.join("r1-暂停-计时.aascript");
    std::fs::copy(&small_local, &pause_timing_doc).unwrap();
    clear_r1_summary_cache(None);
    drop(config);
    let pause_timing_server = MockServer::start(12);
    config = configure_mock(&pause_timing_server.base());
    launch_r1(
        &exe,
        &pause_timing_doc,
        &shots.join("08c-pause-resumed-complete.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "material"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_CONFIRM", "1"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_PAUSE", "1:0:800"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1"),
        ],
        Duration::from_secs(90),
    )
    .unwrap();
    let mut times = pause_timing_server
        .requests()
        .iter()
        .map(|request| request.received_at)
        .collect::<Vec<_>>();
    times.sort();
    let max_gap = times.windows(2).map(|pair| pair[1].duration_since(pair[0])).max().unwrap_or_default();
    assert!(max_gap >= Duration::from_millis(600), "真实暂停未阻止下一次请求：{max_gap:?}");
    write_request_log("r1-pause-timed-requests.jsonl", &pause_timing_server.requests());

    // Pre-seed cards but not summary nodes, then cancel a real in-flight L1
    // request. The mock returns its late answer after ~1s; nothing may persist.
    let cancel_seed = fixtures.join("r1-取消-仅资料卡.aascript");
    std::fs::copy(&small_local, &cancel_seed).unwrap();
    drop(config);
    let seed_server = MockServer::start(5);
    config = configure_mock(&seed_server.base());
    launch_r1(
        &exe,
        &cancel_seed,
        &shots.join("01e-cards-seeded.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "material"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_CONFIRM", "1"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1"),
        ],
        Duration::from_secs(90),
    )
    .unwrap();
    let mut cancel_doc_value = read_doc(&cancel_seed);
    assert_eq!(cancel_doc_value.sources.index.cards.len(), 9);
    cancel_doc_value.sources.index.groups.clear();
    cancel_doc_value.sources.index.status = screenplay_core::source_index::IndexStatus::Partial;
    let cancel_doc = fixtures.join("r1-取消中.aascript");
    save_doc(&cancel_doc, &cancel_doc_value);
    clear_r1_summary_cache(Some("group"));
    drop(config);
    let cancel_server = MockServer::start(1000);
    config = configure_mock(&cancel_server.base());
    launch_r1(
        &exe,
        &cancel_doc,
        &shots.join("09-cancelled-safe-state.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "material"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_CONFIRM", "1"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_CANCEL", "1:0:1"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WHEN", "material-cancelled"),
        ],
        Duration::from_secs(40),
    )
    .unwrap();
    let cancelled = read_doc(&cancel_doc);
    assert!(cancelled.sources.index.groups.iter().all(|node| !node.is_done()), "取消后的迟到摘要不得写入成功节点");
    let cancel_requests = cancel_server.requests();
    assert!(cancel_requests.iter().any(|r| r.answer_kind == "group"));
    write_request_log("r1-cancel-inflight-requests.jsonl", &cancel_requests);
    // Let the local server thread reach its late answer; the cancelled EXE is
    // already gone, so it cannot pollute a new task.
    thread::sleep(Duration::from_millis(1200));
    drop(config);
    let cancel_resume_server = MockServer::start(5);
    config = configure_mock(&cancel_resume_server.base());
    launch_r1(
        &exe,
        &cancel_doc,
        &shots.join("09b-cancel-restart-complete.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "material"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_CONFIRM", "1"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1"),
        ],
        Duration::from_secs(90),
    )
    .unwrap();
    assert_eq!(cancel_resume_server.requests().iter().filter(|r| r.answer_kind == "group").count(), 2, "取消丢弃的迟到结果不应被复用，需重新请求两个 L1 节点");
    assert_eq!(read_doc(&cancel_doc).sources.index.status, screenplay_core::source_index::IndexStatus::Ready);

    // Partial failure and targeted retry. First server fails group #0 with HTTP
    // 500; group #1 succeeds. Second server must receive exactly one retry.
    let fail_doc = fixtures.join("r1-摘要部分失败.aascript");
    std::fs::copy(&small_local, &fail_doc).unwrap();
    clear_r1_summary_cache(None);
    drop(config);
    let fail_server = MockServer::start_with_policy(
        5,
        MockPolicy {
            fail_group_at: Some(0),
            ..Default::default()
        },
    );
    config = configure_mock(&fail_server.base());
    launch_r1(
        &exe,
        &fail_doc,
        &shots.join("10-summary-partial-failure.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "material"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_CONFIRM", "1"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WHEN", "material-failed"),
        ],
        Duration::from_secs(90),
    )
    .unwrap();
    let failed_saved = read_doc(&fail_doc);
    assert_eq!(failed_saved.sources.index.status, screenplay_core::source_index::IndexStatus::Partial);
    assert!(failed_saved.sources.index.groups.iter().any(|node| !node.is_done() && !node.error.is_empty()));
    assert_eq!(fail_server.requests().iter().filter(|r| r.answer_kind == "group-failed").count(), 1);
    assert_eq!(fail_server.requests().iter().filter(|r| r.answer_kind == "group").count(), 1);
    write_request_log("r1-partial-failure-requests.jsonl", &fail_server.requests());
    drop(config);
    let retry_server = MockServer::start(5);
    config = configure_mock(&retry_server.base());
    launch_r1(
        &exe,
        &fail_doc,
        &shots.join("11-failed-node-retried.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "material"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_CONFIRM", "1"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1"),
        ],
        Duration::from_secs(90),
    )
    .unwrap();
    assert_eq!(retry_server.requests().iter().filter(|r| r.answer_kind == "group").count(), 1, "重试只应请求失败节点");
    assert_eq!(retry_server.requests().iter().filter(|r| r.answer_kind == "material").count(), 0);
    let retried = read_doc(&fail_doc);
    assert_eq!(retried.sources.index.status, screenplay_core::source_index::IndexStatus::Ready);
    assert!(retried.sources.index.groups.iter().filter(|node| node.level == 1).all(|node| node.is_done()));
    write_request_log("r1-failed-retry-requests.jsonl", &retry_server.requests());

    // Long description: real EXE + real DLL, local index for an in-memory
    // description, multi-level material, format repair, one blocking audit
    // revision, re-audit, ledger, acceptance, save, close, reopen and preview.
    let brief = long_description_text();
    let mut description = Aascript::new("长夜玉佩 · 长篇故事描述 R1", InputKind::Description);
    description.header_mut().input.brief = brief.clone();
    description.header_mut().input.target = TargetSpec {
        episodes: Some(1),
        scenes: Some(1),
        audience: "悬疑短剧观众".into(),
        episode_minutes: Some(20),
        narrative_pov: "第三人称限制视角".into(),
        narration: "克制，保留既定事实".into(),
        ..Default::default()
    };
    description.add_constraint("保留林夏和周沉的既定关系、旧仓库地点与结局反转");
    description.add_constraint("补写细节标 inferred，不新增改变既定事实的 source 内容");
    description.bible.style.summary = "雨夜冷色悬疑，克制少解释".into();
    let description_path = fixtures.join("r1-长描述.aascript");
    save_doc(&description_path, &description);
    drop(config);
    let description_server = MockServer::start_with_policy(
        3,
        MockPolicy {
            revision_once: true,
            repair_once: true,
            ..Default::default()
        },
    );
    config = configure_mock(&description_server.base());
    launch_r1(
        &exe,
        &description_path,
        &shots.join("16-long-description-complete.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_AGENT_MODE", "create"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "local,material"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_CONFIRM", "1"),
            ("ANIMATION_AGENT_SCREENPLAY_WORKFLOW_START", "1"),
            ("ANIMATION_AGENT_SCREENPLAY_WORKFLOW_AUTO_CONFIRM", "1"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_COMPLETE", "1"),
        ],
        Duration::from_secs(240),
    )
    .unwrap();
    let desc_requests = description_server.requests();
    write_request_log("r1-long-description-requests.jsonl", &desc_requests);
    let desc = read_doc(&description_path);
    assert_eq!(desc.header().input.kind, InputKind::Description);
    assert_eq!(desc.header().input.brief, brief, "description 原文须完整保留，不改类型或截断");
    assert!(desc.sources.materials.iter().all(|material| material.content.is_none()));
    assert_eq!(desc.header().workflow.phase, WorkflowPhase::Completed);
    assert!(desc.scenes.iter().any(|scene| scene.accepted.is_some()));
    assert!(!desc.sources.index.cards.is_empty());
    assert!(!desc.sources.index.groups.is_empty());
    assert!(desc.sources.index.tasks.iter().any(|task| task.status == screenplay_core::source_index::summary::TaskStatus::Failed || task.status == screenplay_core::source_index::summary::TaskStatus::Done));
    let desc_roles = desc_requests.iter().filter(|r| r.answer_kind == "workflow").filter_map(|r| workflow_input(&r.body).map(|(s, _)| s)).collect::<Vec<_>>();
    assert!(desc_roles.iter().any(|s| s.contains("分集与分场规划")));
    assert!(desc_roles.iter().any(|s| s.contains("单场编剧")));
    assert!(desc_roles.iter().filter(|s| s.contains("连续性审校")).count() >= 2, "定向修订后应复审");
    assert!(desc_roles.iter().any(|s| s.contains("定向修订")), "应触发真实定向修订请求");
    assert!(desc_roles.iter().any(|s| s.contains("场记")));
    assert!(desc_requests.iter().any(|r| r.answer_kind == "workflow-invalid-json"), "应触发一次格式修复请求");
    assert!(desc.sources.index.usage.reported > 0 && desc.sources.index.usage.unknown == 0);
    assert_eq!(desc.sources.index.usage.total, desc.sources.index.usage.reported as u64 * 168);
    assert!(desc.header().workflow.usage.reported > 0 && desc.header().workflow.usage.unknown == 0);
    assert_eq!(desc.header().workflow.usage.total, desc.header().workflow.usage.reported as u64 * 168);
    for block in desc.scenes.iter().filter_map(|scene| scene.accepted.as_ref()).flat_map(|draft| &draft.blocks) {
        assert_ne!(block.origin, screenplay_core::FactOrigin::Source, "description 正式正文不应伪装成 source 原文");
        assert!(block.source_refs.is_empty());
    }
    // Reopen: zero model calls; preview the indexed source, with formal text,
    // workflow state, actual usage and cards/evidence still present.
    drop(config);
    let reopen_server = MockServer::start(0);
    config = configure_mock(&reopen_server.base());
    launch_r1(
        &exe,
        &description_path,
        &shots.join("16b-long-description-reopened.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_CHAPTER", "0"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1"),
        ],
        Duration::from_secs(40),
    )
    .unwrap();
    assert!(reopen_server.requests().is_empty());
    let reopened = read_doc(&description_path);
    assert_eq!(reopened.header().workflow.phase, WorkflowPhase::Completed);
    assert_eq!(reopened.scenes.iter().filter(|scene| scene.accepted.is_some()).count(), 1);
    assert_eq!(reopened.sources.index.usage, desc.sources.index.usage);
    assert_eq!(reopened.header().workflow.usage, desc.header().workflow.usage);

    // 1000×640 physical logical window remains usable.
    drop(config);
    let narrow_server = MockServer::start(0);
    let _narrow_config = configure_mock(&narrow_server.base());
    launch_r1(
        &exe,
        &hierarchy_doc,
        &shots.join("17-narrow-1000x640.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_WINDOW", "1000x640"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1"),
        ],
        Duration::from_secs(30),
    )
    .unwrap();
    assert!(narrow_server.requests().is_empty());

    for name in [
        "01-initial-source.png", "02-source-verification-progress.png", "03-range-selected.png",
        "04-multilevel-consent.png", "05-material-progress.png", "06-L1-summary-progress.png",
        "07-L2-summary-progress.png", "08-material-paused.png", "09-cancelled-safe-state.png",
        "10-summary-partial-failure.png", "11-failed-node-retried.png", "12-hierarchy-complete.png",
        "13-incremental-rebuild.png", "14-narrowed-range-consent.png", "15-missing-range-endpoint.png",
        "16-long-description-complete.png", "17-narrow-1000x640.png",
    ] {
        let path = shots.join(name);
        let meta = std::fs::metadata(&path).unwrap_or_else(|_| panic!("缺少 R1 截图 {}", path.display()));
        assert!(meta.len() > 10_000, "R1 截图 {} 太小：{}", name, meta.len());
    }
}

#[cfg(feature = "smoke-sp06")]
#[test]
#[ignore = "SP06: requires installed editor, verification workbench and fresh output directory"]
fn sp06_editor_exit_during_generation() {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX,
    };
    let editor = PathBuf::from(std::env::var_os("SP06_EDITOR").unwrap());
    let output = PathBuf::from(std::env::var_os("SP05_DELIVERY_DIR").unwrap());
    assert!(output.is_absolute() && !output.exists());
    let dir = delivery_dir();
    let exe = screenplay_exe();
    let source = dir.join("fixtures").join(SOURCE_NAME);
    write_source(&source, &source_text());
    let doc = dir.join("fixtures/sp06.aascript");
    save_doc(&doc, &new_blank_document(&source));
    let server = MockServer::start(380);
    let _config = configure_mock(&server.base());
    launch_r1(
        &exe,
        &doc,
        &dir.join("screenshots/index.png"),
        &[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "local"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_IDLE", "1"),
        ],
        Duration::from_secs(45),
    )
    .unwrap();
    let mut draft = read_doc(&doc);
    let chapters = &draft.sources.index.chapters;
    assert_eq!(chapters.len(), 120);
    draft.sources.index.range = Some(AdaptationRange {
        start_chapter: chapters[0].key.clone(),
        end_chapter: chapters[7].key.clone(),
    });
    save_doc(&doc, &draft);
    assert!(server.requests().is_empty());
    let mut writer = Command::new(exe)
        .arg("--open")
        .arg(&doc)
        .env(
            "ANIMATION_AGENT_SCREENPLAY_INDEX_DIR",
            dir.join("fixtures/gui-index"),
        )
        .env(
            "ANIMATION_AGENT_SCREENPLAY_CAPTURE",
            dir.join("screenshots/completed.png"),
        )
        .envs(r1_envs(&[
            ("ANIMATION_AGENT_SCREENPLAY_SMOKE", "chapters"),
            ("ANIMATION_AGENT_SCREENPLAY_AGENT_MODE", "create"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO", "material"),
            ("ANIMATION_AGENT_SCREENPLAY_INDEX_AUTO_CONFIRM", "1"),
            ("ANIMATION_AGENT_SCREENPLAY_WORKFLOW_START", "1"),
            ("ANIMATION_AGENT_SCREENPLAY_WORKFLOW_AUTO_CONFIRM", "1"),
            ("ANIMATION_AGENT_SCREENPLAY_CAPTURE_WAIT_COMPLETE", "1"),
        ]))
        .spawn()
        .unwrap();
    let start = Instant::now();
    let mut paired = None;
    let mut after = None;
    let mut peak = 0;
    loop {
        if let Some(status) = writer.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        if start.elapsed() > Duration::from_secs(120) {
            let _ = writer.kill();
            let _ = writer.wait();
            panic!("generation timed out");
        }
        let mut mem = PROCESS_MEMORY_COUNTERS_EX::default();
        let size = std::mem::size_of_val(&mem) as u32;
        if unsafe {
            GetProcessMemoryInfo(
                writer.as_raw_handle(),
                (&mut mem as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                size,
            )
        } != 0
        {
            peak = peak.max(mem.PeakWorkingSetSize);
        }
        if paired.is_none() && !server.requests().is_empty() {
            let mut app = Command::new(&editor)
                .arg("desktop")
                .arg(editor.parent().unwrap().join("examples/stage.aaproj"))
                .env("ANIMATION_AGENT_SMOKE", "canvas")
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(30);
            while app.try_wait().unwrap().is_none() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(50));
            }
            if app.try_wait().unwrap().is_none() {
                let _ = app.kill();
            }
            paired = Some(app.wait().unwrap());
            after = Some(server.requests().len());
        }
        thread::sleep(Duration::from_millis(80));
    }
    let requests = server.requests();
    eprintln!(
        "SP06 requests at editor exit: {after:?}, total: {}, peak WS bytes: {peak}",
        requests.len()
    );
    assert!(paired.unwrap().success());
    assert!(
        requests[after.unwrap()..]
            .iter()
            .any(|r| r.answer_kind == "workflow")
    );
    let done = read_doc(&doc);
    assert_eq!(done.header().workflow.phase, WorkflowPhase::Completed);
    assert!(done.scenes[0].accepted.is_some());
}

#[allow(dead_code)]
#[path = "../src/index_store/mod.rs"]
mod index_store;
#[path = "qa09/serial.rs"]
mod qa09;
