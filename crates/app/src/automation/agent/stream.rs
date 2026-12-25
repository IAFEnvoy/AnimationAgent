use super::*;
use std::collections::BTreeMap;

#[derive(Debug, PartialEq, Clone, Copy, serde::Serialize, Deserialize)]
pub struct Reported {
    pub input: u64,
    pub output: u64,
    pub total: u64,
    pub cached: Option<u64>,
}
impl Reported {
    pub(crate) fn parse(u: &V) -> Option<Self> {
        let input = u
            .get("prompt_tokens")
            .or_else(|| u.get("input_tokens"))?
            .as_u64()?;
        let output = u
            .get("completion_tokens")
            .or_else(|| u.get("output_tokens"))?
            .as_u64()?;
        let sum = input.checked_add(output)?;
        let total = match u.get("total_tokens") {
            None | Some(V::Null) => sum,
            Some(t) => t.as_u64()?,
        };
        let cache = u
            .pointer("/prompt_tokens_details/cached_tokens")
            .filter(|x| !x.is_null())
            .or_else(|| u.get("prompt_cache_hit_tokens"));
        let cached = match cache {
            None | Some(V::Null) => None,
            Some(c) => Some(c.as_u64()?),
        };
        (total >= sum && total <= i64::MAX as u64 && cached.is_none_or(|c| c <= input)).then_some(
            Self {
                input,
                output,
                total,
                cached,
            },
        )
    }
}

// Keep bytes until a whole SSE line arrives. Network chunks can split UTF-8.
#[derive(Default)]
pub(crate) struct Stream {
    line: Vec<u8>,
    text: String,
    reasoning: String,
    calls: BTreeMap<usize, V>,
    done: bool,
    usage: Option<Reported>,
}
impl Stream {
    pub(crate) fn is_done(&self) -> bool {
        self.done
    }

    pub(crate) fn usage(&self) -> Option<Reported> {
        self.usage
    }

    pub(crate) fn message_or(self, incomplete: &str) -> Result<V> {
        self.finish(incomplete)
    }

    pub(crate) fn feed(&mut self, bytes: &[u8], mut emit: impl FnMut(&str, &str)) -> Result<()> {
        self.feed_try(bytes, |kind, text| {
            emit(kind, text);
            Ok(())
        })
    }

    pub(crate) fn feed_try(
        &mut self,
        bytes: &[u8],
        mut emit: impl FnMut(&str, &str) -> Result<()>,
    ) -> Result<()> {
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
            // Some providers repeat cumulative usage, others send a final choices: [] packet.
            if let Some(usage) = Reported::parse(&packet["usage"]) {
                self.usage = Some(usage);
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
                emit("thinking", t)?;
            }
            if let Some(t) = d["content"].as_str().filter(|s| !s.is_empty()) {
                self.text.push_str(t);
                emit("answer", t)?;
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
        self.finish("DeepSeek 响应中断，未提交修改")
    }

    fn finish(self, incomplete: &str) -> Result<V> {
        ensure!(self.done, "{incomplete}");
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
    received: &mut bool,
    mut emit: impl FnMut(&str, &str),
) -> Result<(V, Option<Reported>)> {
    if !response.status().is_success() {
        let status = response.status();
        let err = response.json::<V>().await.unwrap_or_default();
        bail!(
            "HTTP {status} · {}",
            err["error"]["message"]
                .as_str()
                .unwrap_or("请求失败")
                .chars()
                .take(240)
                .collect::<String>()
        );
    }
    let mut stream = Stream::default();
    let result = async {
        while let Some(chunk) = response.chunk().await.map_err(|e| e.without_url())? {
            *received |= !chunk.is_empty();
            stream.feed(&chunk, &mut emit)?;
            if stream.done {
                break;
            }
        }
        stream.feed(b"\n", &mut emit)?;
        ensure!(stream.done, "模型响应中断，未提交修改");
        Ok::<_, anyhow::Error>(())
    }
    .await;
    let usage = stream.usage;
    if result.is_err() && *received {
        emit("usage", &serde_json::to_string(&usage)?);
    }
    result?;
    Ok((stream.message()?, usage))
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

#[test]
fn last_usage_packet_without_choices_wins() -> Result<()> {
    let mut s = Stream::default();
    for count in [11, 17] {
        let packet = json!({"choices":[],"usage":{"prompt_tokens":count,"completion_tokens":4}});
        s.feed(format!("data: {packet}\n").as_bytes(), |_, _| {})?;
    }
    assert_eq!(s.usage.unwrap().total, 21);
    Ok(())
}

#[test]
fn provider_usage_contracts() {
    let parse = Reported::parse;
    assert_eq!(
        parse(&json!({"input_tokens":10,"output_tokens":4,"prompt_cache_hit_tokens":6})),
        Some(Reported {
            input: 10,
            output: 4,
            total: 14,
            cached: Some(6)
        })
    );
    assert_eq!(
        parse(
            &json!({"prompt_tokens":10,"completion_tokens":4,"total_tokens":16,"prompt_tokens_details":{"cached_tokens":3},"prompt_cache_hit_tokens":6})
        ),
        Some(Reported {
            input: 10,
            output: 4,
            total: 16,
            cached: Some(3)
        })
    );
    for u in [
        V::Null,
        json!({"prompt_tokens":1}),
        json!({"prompt_tokens":1,"completion_tokens":3,"total_tokens":2}),
        json!({"input_tokens":1,"output_tokens":2,"prompt_cache_hit_tokens":3}),
    ] {
        assert_eq!(parse(&u), None);
    }
}
