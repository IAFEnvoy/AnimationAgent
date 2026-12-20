use super::*;
use std::collections::BTreeMap;

// Keep bytes until a whole SSE line arrives. Network chunks can split UTF-8.
#[derive(Default)]
struct Stream {
    line: Vec<u8>,
    text: String,
    reasoning: String,
    calls: BTreeMap<usize, V>,
    done: bool,
}
impl Stream {
    fn feed(&mut self, bytes: &[u8], mut emit: impl FnMut(&str, &str)) -> Result<()> {
        for part in bytes.split_inclusive(|b| *b == b'\n') {
            if self.done {
                break;
            }
            self.line.extend_from_slice(part);
            ensure!(self.line.len() < 4 * 1024 * 1024, "响应行过长");
            if !part.ends_with(b"\n") {
                continue;
            }
            let line = std::mem::take(&mut self.line);
            let Some(data) = std::str::from_utf8(&line)?.trim().strip_prefix("data:") else {
                continue;
            };
            if data.trim() == "[DONE]" {
                self.done = true;
                break;
            }
            let packet: V = serde_json::from_str(data)?;
            if let Some(err) = packet["error"]["message"].as_str() {
                bail!("{err}")
            }
            let choice = &packet["choices"][0];
            if let Some(end) = choice["finish_reason"].as_str() {
                ensure!(
                    matches!(end, "stop" | "tool_calls"),
                    "模型输出未完成 ({end})"
                );
            }
            let d = &choice["delta"];
            if let Some(t) = d["reasoning_content"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| d["reasoning"].as_str())
            {
                self.reasoning.push_str(t);
                emit("thinking", t);
            }
            if let Some(t) = d["content"].as_str().filter(|s| !s.is_empty()) {
                self.text.push_str(t);
                emit("answer", t);
            }
            for call in d["tool_calls"].as_array().into_iter().flatten() {
                let i = call["index"].as_u64().context("工具索引缺失")? as usize;
                ensure!(i < 128, "工具索引异常");
                let entry = self.calls.entry(i).or_insert_with(
                    || json!({"type":"function","id":"","function":{"name":"","arguments":""}}),
                );
                for (dst, src) in [
                    ("/id", &call["id"]),
                    ("/function/name", &call["function"]["name"]),
                    ("/function/arguments", &call["function"]["arguments"]),
                ] {
                    if let Some(fragment) = src.as_str()
                        && let Some(V::String(value)) = entry.pointer_mut(dst)
                    {
                        value.push_str(fragment);
                    }
                }
            }
        }
        Ok(())
    }
    fn message(self) -> Result<V> {
        ensure!(self.done, "DeepSeek 响应中断，未提交修改");
        let mut msg = json!({"role":"assistant","content":self.text});
        if !self.reasoning.is_empty() {
            msg["reasoning_content"] = V::String(self.reasoning)
        }
        if !self.calls.is_empty() {
            ensure!(
                self.calls.values().all(|v| v["id"] != ""),
                "工具调用 ID 缺失"
            );
            msg["tool_calls"] = V::Array(self.calls.into_values().collect());
        }
        Ok(msg)
    }
}
pub(super) async fn read(
    mut response: reqwest::Response,
    mut emit: impl FnMut(&str, &str),
) -> Result<V> {
    if !response.status().is_success() {
        let status = response.status();
        let err = response.json::<V>().await.unwrap_or_default();
        bail!(
            "DeepSeek {status} · {}",
            err["error"]["message"]
                .as_str()
                .unwrap_or("请求失败")
                .chars()
                .take(240)
                .collect::<String>()
        );
    }
    let mut stream = Stream::default();
    while let Some(chunk) = response.chunk().await? {
        stream.feed(&chunk, &mut emit)?;
        if stream.done {
            break;
        }
    }
    stream.feed(b"\n", emit)?;
    stream.message()
}

#[test]
fn fragmented_stream_preserves_history() -> Result<()> {
    let mut s = Stream::default();
    for d in [
        json!({"reasoning_content":"思","reasoning":"思"}),
        json!({"reasoning":"考","content":"答"}),
        json!({"tool_calls":[{"index":1,"id":"b","function":{"name":"read_scene","arguments":"{"}},{"index":0,"id":"a","function":{"name":"list_scenes","arguments":"{}"}}]}),
        json!({"tool_calls":[{"index":1,"function":{"arguments":"}"}}]}),
    ] {
        for b in format!("data: {}\r\n\r\n", json!({"choices":[{"delta":d}]})).bytes() {
            s.feed(&[b], |_, _| {})?;
        }
    }
    s.feed(b"data: [DONE]\n", |_, _| {})?;
    let msg = s.message()?;
    assert_eq!(msg["reasoning_content"], "思考");
    assert_eq!(msg["content"], "答");
    assert_eq!(msg["tool_calls"][1]["function"]["arguments"], "{}");
    assert_eq!(msg["tool_calls"][0]["id"], "a");
    assert!(Stream::default().message().is_err());
    Ok(())
}
