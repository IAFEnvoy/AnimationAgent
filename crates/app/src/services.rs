//! DLL-side handlers. Only the entry chosen by each cdylib is exported.
use crate::{
    agent,
    bridge::{Sink, reply},
    editor as editing, package,
};
use anyhow::{Result, bail, ensure};
use serde_json::{Value as V, from_slice};
use std::path::PathBuf;
pub fn editor(op: u32, input: &[u8], _: &mut Sink<'_>) -> Result<()> {
    ensure!(op == 0, "未知编辑器请求");
    crate::run(from_slice(input)?)
}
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
                    let value = reply["audioBase64"]
                        .as_str()
                        .or(reply["audio"].as_str())
                        .context("需要 audioBase64 或 data URL")?;
                    let bytes = STANDARD.decode(value.rsplit(',').next().unwrap())?;
                    sink(1, &bytes)?;
                }
                Ok(())
            });
    }
    if op == 2 {
        let (inputs, cfg) = from_slice(input)?;
        let results = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(agent::chat(inputs, cfg, sink))?;
        return reply(sink, &results);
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
