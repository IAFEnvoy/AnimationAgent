use crate::{agent, editor::*};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value as V, json};
use std::{
    io::{self, BufRead, Write},
    path::Path,
};

fn tool(name: &str, description: &str, props: V, required: &[&str]) -> V {
    json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":props,"required":required,"additionalProperties":false}})
}
pub fn tools(delegate: bool) -> Vec<V> {
    let string = json!({"type":"string","minLength":1});
    if delegate {
        return vec![tool(
            "delegate_scenes",
            "Run independent DeepSeek agents on distinct scenes in parallel. All jobs commit together. Each job requires scene and task.",
            json!({"jobs":{"type":"array","minItems":1,"maxItems":8,"items":{"type":"object","properties":{"scene":string,"task":string},"required":["scene","task"],"additionalProperties":false}}}),
            &["jobs"],
        )];
    }
    vec![
        tool(
            "list_scenes",
            "List episode and scene IDs and revisions.",
            json!({}),
            &[],
        ),
        tool(
            "read_scene",
            "Read the scene and revision before editing.",
            json!({"scene":string}),
            &["scene"],
        ),
        tool(
            "apply_commands",
            r#"Atomic edits. Use the exact scene ID and revision. Commands: {"op":"title","text":"..."}, {"op":"narrate","id":"unique","text":"..."}, {"op":"dialogue","id":"unique","actor":"existing object id","text":"..."}, {"op":"text","id":"existing block","text":"..."}, {"op":"remove","id":"block"}, {"op":"action","block":"id","action":{...}}, {"op":"set_setup","setup":{...}}, {"op":"set_script","blocks":[...]}. Use full .anime 2.x structures for replacements."#,
            json!({"scene":string,"revision":string,"commands":{"type":"array","minItems":1,"items":{"type":"object","properties":{"op":{"type":"string","enum":["title","narrate","dialogue","text","remove","action","set_setup","set_script"]}},"required":["op"]}}}),
            &["scene", "revision", "commands"],
        ),
    ]
}
pub fn edit(s: &V, args: &V) -> Result<V> {
    ensure!(
        args["scene"] == s["id"] && args["revision"] == version(s),
        "场景或版本不匹配"
    );
    apply(s, serde_json::from_value(args["commands"].clone())?)
}
pub fn snapshot(s: &V) -> V {
    json!({"scene":s,"revision":version(s)})
}
// The internal agent gets a one-scene view. Both transports use the same tools.
pub enum Outcome {
    Read(V),
    Write(V),
}
pub fn scoped(s: &V, name: &str, args: &V) -> Result<Outcome> {
    match name {
        "list_scenes" => Ok(Outcome::Read(
            json!([{"id":s["id"],"title":s["title"],"revision":version(s)}]),
        )),
        "read_scene" if args["scene"] == s["id"] => Ok(Outcome::Read(snapshot(s))),
        "apply_commands" => Ok(Outcome::Write(edit(s, args)?)),
        _ => bail!("工具或场景越权"),
    }
}
fn invoke(path: &Path, delegate: bool, name: &str, args: &V) -> Result<V> {
    ensure!(
        tools(delegate).iter().any(|t| t["name"] == name),
        "此端点不提供该工具"
    );
    if delegate {
        return agent::batch(path, serde_json::from_value(args["jobs"].clone())?);
    }
    let project = load(path)?;
    if name == "list_scenes" {
        return Ok(summary(&project));
    }
    let before = scene(&project, args["scene"].as_str().context("scene required")?)?;
    match scoped(before, name, args)? {
        Outcome::Read(value) => Ok(value),
        Outcome::Write(after) => {
            let result = snapshot(&after);
            commit(path, &[(before.clone(), after)])?;
            Ok(result)
        }
    }
}
fn err(id: V, code: i32, message: &str) -> V {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}
pub fn serve(path: &Path, delegate: bool) -> Result<()> {
    load(path)?;
    let mut ready = false;
    for line in io::stdin().lock().lines() {
        let msg: V = match serde_json::from_str(&line?) {
            Ok(v) => v,
            Err(_) => {
                println!("{}", err(V::Null, -32700, "Parse error"));
                continue;
            }
        };
        if msg.get("id").is_none() {
            continue;
        }
        let id = msg["id"].clone();
        let p = &msg["params"];
        let result = match msg["method"].as_str() {
            Some("initialize") => {
                ready = true;
                let requested = p["protocolVersion"].as_str().unwrap_or("");
                let protocol = match requested {
                    "2024-11-05" | "2025-03-26" | "2025-06-18" | "2025-11-25" => requested,
                    _ => "2025-06-18",
                };
                json!({"protocolVersion":protocol,"capabilities":{"tools":{}},"serverInfo":{"name":if delegate{"animation-agent"}else{"animation-editor"},"version":env!("CARGO_PKG_VERSION")}})
            }
            Some("ping") => json!({}),
            _ if !ready => {
                println!("{}", err(id, -32002, "Initialize first"));
                continue;
            }
            Some("tools/list") => json!({"tools":tools(delegate)}),
            Some("tools/call") => {
                let name = p["name"].as_str().unwrap_or("");
                let (failed, text) = match invoke(path, delegate, name, &p["arguments"]) {
                    Ok(v) => (false, v.to_string()),
                    Err(e) => (true, e.to_string()),
                };
                json!({"content":[{"type":"text","text":text}],"isError":failed})
            }
            _ => {
                println!("{}", err(id, -32601, "Method not found"));
                continue;
            }
        };
        println!("{}", json!({"jsonrpc":"2.0","id":id,"result":result}));
        io::stdout().flush()?;
    }
    Ok(())
}
