//! DLL-side handlers. Only the entry chosen by each cdylib is exported.
use crate::{
    agent,
    bridge::{Sink, reply},
    editor as editing, package,
};
use anyhow::{Result, bail, ensure};
use serde_json::{Value as V, from_slice};
use std::path::PathBuf;
pub fn project(op: u32, input: &[u8], sink: &mut Sink<'_>) -> Result<()> {
    match op {
        0 => reply(sink, &editing::load_local(&from_slice::<PathBuf>(input)?)?),
        1 => reply(sink, &package::index_local(&from_slice::<PathBuf>(input)?)?),
        2 => reply(sink, &package::read_local(&from_slice::<PathBuf>(input)?)?),
        3 => {
            let (path, p, source, replace): (PathBuf, V, Option<PathBuf>, bool) =
                from_slice(input)?;
            package::write_local(&path, &p, source.as_deref(), replace)?;
            reply(sink, &())
        }
        4 => {
            let (path, p, index, replace): (PathBuf, V, package::Index, bool) = from_slice(input)?;
            package::persist_local(&path, &p, &index, replace)?;
            reply(sink, &())
        }
        5 => {
            let (path, p, replace): (PathBuf, V, bool) = from_slice(input)?;
            editing::legacy(&path, &p, replace)?;
            reply(sink, &())
        }
        6..=9 => crate::project::share::dispatch(op, input, sink),
        _ => bail!("未知工程请求"),
    }
}
pub fn import(op: u32, input: &[u8], sink: &mut Sink<'_>) -> Result<()> {
    ensure!(op == 0, "未知导入请求");
    crate::project::imports::Batch::dispatch(input, sink)
}
pub fn agent(op: u32, input: &[u8], sink: &mut Sink<'_>) -> Result<()> {
    if op == 1 {
        // Run one batch per editor job. Stream decoded audio back one line at a time.
        use anyhow::Context;
        use base64::{Engine, engine::general_purpose::STANDARD};
        let (endpoint, requests): (String, Vec<V>) = from_slice(input)?;
        return tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                let client = reqwest::Client::new();
                for body in requests {
                    let reply = client
                        .post(&endpoint)
                        .timeout(std::time::Duration::from_secs(90))
                        .json(&body)
                        .send()
                        .await?
                        .error_for_status()?
                        .json::<V>()
                        .await?;
                    ensure!(
                        reply["success"] != false
                            && !matches!(&reply["error"],V::String(e) if !e.is_empty())
                            && !reply["error"].is_object(),
                        "本地 TTS 报告合成失败，请检查音色和服务状态"
                    );
                    let value = ["audioBase64", "audio", "audioUrl"]
                        .iter()
                        .filter_map(|key| reply[*key].as_str())
                        .map(str::trim)
                        .find(|v| !v.is_empty())
                        .context("本地 TTS 未返回音频，需要 audioBase64 或音频 data URL")?;
                    let raw = if value.starts_with("data:") {
                        let (mime, data) = value
                            .split_once(',')
                            .context("本地 TTS 音频 data URL 不完整")?;
                        ensure!(
                            mime.starts_with("data:audio/") && mime.ends_with(";base64"),
                            "本地 TTS 需要 Base64 音频 data URL"
                        );
                        data
                    } else {
                        ensure!(
                            !value.contains("://"),
                            "本地 TTS 不会下载外部音频地址，请返回 Base64"
                        );
                        value
                    };
                    let bytes = STANDARD.decode(raw).context("本地 TTS 音频 Base64 无效")?;
                    ensure!(!bytes.is_empty(), "本地 TTS 返回空音频");
                    // media::record_timing derives duration from the actual decoded audio,
                    // not the optional provider estimate, keeping subtitle and lip keys aligned.
                    sink(1, &bytes)?;
                }
                Ok(())
            });
    }
    if op == 5 {
        let (id, text) = from_slice(input)?;
        return agent::questions::answer(id, text);
    }
    if matches!(op, 2 | 4) {
        let (inputs, cfg) = from_slice(input)?;
        let results = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(agent::chat(inputs, cfg, op == 4, sink))?;
        return reply(sink, &results);
    }
    if op == 3 {
        let request = from_slice(input)?;
        return agent::single::dispatch(request, sink);
    }
    ensure!(op == 0, "未知 Agent 请求");
    let (path, jobs): (PathBuf, Vec<agent::Job>) = from_slice(input)?;
    let result = tokio::runtime::Runtime::new()?.block_on(agent::execute(&path, jobs))?;
    reply(sink, &result)
}
pub fn typography(op: u32, input: &[u8], sink: &mut Sink<'_>) -> Result<()> {
    ensure!(op == 0, "未知文字请求");
    let (style, txt): (V, String) = from_slice(input)?;
    sink(1, crate::render::text_image(&style, &txt).as_raw())
}

#[cfg(test)]
#[test]
fn local_tts_http_contract() -> Result<()> {
    use serde_json::json;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
    };
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let endpoint = format!("http://{}/speak", listener.local_addr()?);
    let request = json!({"text":"你好","speed":1.2,"voiceType":42,"volume":3,"codec":"mp3"});
    let input = serde_json::to_vec(&(endpoint, vec![request.clone(); 3]))?;
    let server = std::thread::spawn(move || -> Result<()> {
        for response in [
            json!({"audioBase64":"AQI=","duration":999999}),
            json!({"audioUrl":"data:audio/mpeg;base64,AwQ="}),
            json!({"success":false,"audio":"AQI="}),
        ] {
            let (mut stream, _) = listener.accept()?;
            let mut read = BufReader::new(&stream);
            let mut size = 0;
            for line in read.by_ref().lines() {
                let line = line?;
                if line.is_empty() {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    size = v.trim().parse()?;
                }
            }
            let mut buf = vec![0; size];
            read.read_exact(&mut buf)?;
            assert_eq!(from_slice::<V>(&buf)?, request);
            let body = response.to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )?;
        }
        Ok(())
    });
    let mut output = Vec::new();
    let err = agent(1, &input, &mut |tag, b| {
        assert_eq!(tag, 1);
        output.extend_from_slice(b);
        Ok(())
    })
    .unwrap_err();
    assert!(err.to_string().contains("合成失败"), "{err:#}");
    server.join().unwrap()?;
    assert_eq!(output, [1, 2, 3, 4]);
    Ok(())
}
