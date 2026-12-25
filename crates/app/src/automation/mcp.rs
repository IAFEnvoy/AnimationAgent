pub(crate) mod agent_assets;
pub(crate) mod final_cut;
mod personal;
mod production;
pub(crate) mod quality;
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
            "Run independent configured agents on distinct scenes in parallel. All jobs commit together. Each job requires scene and task.",
            json!({"jobs":{"type":"array","minItems":1,"maxItems":8,"items":{"type":"object","properties":{"scene":string,"task":string},"required":["scene","task"],"additionalProperties":false}}}),
            &["jobs"],
        )];
    }
    let mut catalog = vec![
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
            r#"Atomic edits. Use the exact scene ID and revision. Commands: {"op":"title","text":"..."}, {"op":"narrate","id":"unique","text":"..."}, {"op":"dialogue","id":"unique","actor":"existing object id","text":"..."}, {"op":"text","id":"existing block","text":"..."}, {"op":"remove","id":"block"}, {"op":"action","block":"id","action":{...}}, {"op":"set_setup","setup":{...}}, {"op":"set_script","blocks":[...]}. set_script replaces ALL blocks. Block: id, type (action + duration in ms, narration/dialogue + text), actions array. Each action needs id, type, target strings and integer slotIndex (0 for action blocks), params object."#,
            json!({"scene":string,"revision":string,"commands":{"type":"array","minItems":1,"items":{"type":"object","properties":{"op":{"type":"string","enum":["title","narrate","dialogue","text","remove","action","set_setup","set_script"]}},"required":["op"]}}}),
            &["scene", "revision", "commands"],
        ),
        tracks::spec(),
        feedback::spec(),
        feedback::frame_spec(),
        feedback::contact_sheet_spec(),
        validate::spec(),
        tool(
            "check_final_cut",
            "Read-only scene preflight: validate references and local media, sample layout and speech, check clip timing, fades and volume. Not a rendered or decoded verdict. ok means no errors; review warnings and truncated.",
            json!({"scene":string,"revision":string}),
            &["scene", "revision"],
        ),
        tool(
            "check_animation_quality",
            "Sample nine performance layouts for off-camera objects and flag fast speech. Heuristics only, not rendered frames.",
            json!({"scene":string,"revision":string}),
            &["scene", "revision"],
        ),
    ];
    for (write, preview) in [
        ("apply_commands", "preview_commands"),
        ("apply_track_edits", "preview_track_edits"),
    ] {
        let mut spec = catalog.iter().find(|t| t["name"] == write).unwrap().clone();
        spec["name"] = json!(preview);
        spec["description"] = json!(format!(
            "Dry run {write} with identical arguments. Returns a bounded diff and sampled quality warnings. Does not commit. {}",
            spec["description"].as_str().unwrap_or_default()
        ));
        catalog.push(spec);
    }
    catalog.extend(tracks::project_specs());
    catalog.extend(personal::specs());
    catalog.extend(production::specs());
    catalog.push(feedback::self_check_spec());
    catalog
}
fn check_revision(s: &V, args: &V) -> Result<()> {
    ensure!(
        args["scene"] == id(s)? && args["revision"] == version(s),
        "场景或版本不匹配"
    );
    Ok(())
}
pub fn edit(s: &V, args: &V) -> Result<V> {
    check_revision(s, args)?;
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

// Use the same validation and casting implementation as the editor MCP, on
// a detached project containing exactly the Agent's current scene.
fn cast_agent_model(draft: &mut V, scene: &str, actor: &str, model: &str, parts: &V) -> Result<V> {
    let before = crate::editor::scene(draft, scene)?;
    let args = json!({"op":"cast","scene":scene,"actor":actor,"model":model,
        "part_map":parts,"revision":tracks::project_revision(draft),"scene_revision":version(before)});
    tracks::project_write(draft, "apply_character_model", &args)?.context("选角工具不可用")
}
pub fn scoped(s: &V, name: &str, args: &V) -> Result<Outcome> {
    match name {
        "list_scenes" => Ok(Outcome::Read(
            json!([{"id":s["id"],"title":s["title"],"revision":version(s)}]),
        )),
        "read_scene" if args["scene"] == s["id"] => Ok(Outcome::Read(snapshot(s))),
        "diagnose_timeline" => Ok(Outcome::Read(production::diagnose(s, args)?)),
        "list_production_tasks" => Ok(Outcome::Read(production::report(s, args, None)?)),
        "preview_scene_batch" | "apply_scene_batch" => {
            production::scene_batch(s, args, name == "apply_scene_batch")
        }
        "check_final_cut" => Ok(Outcome::Read(final_cut::check(s, args, None)?)),
        "preview_video_edits" => Ok(Outcome::Read(quality::preview(
            s,
            &tracks::video::arrange(s, args)?,
        )?)),
        "apply_video_edits" => Ok(Outcome::Write(tracks::video::arrange(s, args)?)),
        "check_animation_quality" => Ok(Outcome::Read(quality::check(s, args)?)),
        "preview_commands" => Ok(Outcome::Read(quality::preview(s, &edit(s, args)?)?)),
        "preview_track_edits" => Ok(Outcome::Read(quality::preview(
            s,
            &tracks::apply(s, args)?,
        )?)),
        "apply_commands" => Ok(Outcome::Write(edit(s, args)?)),
        "apply_track_edits" => Ok(Outcome::Write(tracks::apply(s, args)?)),
        "validate_scene" => Ok(Outcome::Read(validate::scene(s, args, None)?)),
        "preview_scene" => Ok(Outcome::Read(feedback::scene(s, args)?)),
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
    if tracks::is_project_write(name) {
        return commit_project(path, None, name, args).map(|(result, _)| result);
    }
    let project = load(path)?;
    if let Some(v) = project_read(
        &project,
        path.parent().unwrap_or(Path::new(".")),
        name,
        args,
    )? {
        return Ok(v);
    }
    if name == "list_scenes" {
        return Ok(summary(&project));
    }
    let before = scene(&project, args["scene"].as_str().context("scene required")?)?;
    if is_render(name) {
        return feedback::render(
            &project,
            path.parent().unwrap_or(Path::new(".")),
            name,
            args,
        );
    }
    match scoped(before, name, args)? {
        Outcome::Read(value) => Ok(value),
        Outcome::Write(after) => {
            let result = snapshot(&after);
            commit(path, &[(before.clone(), after)])?;
            Ok(result)
        }
    }
}
// Native image content for visual clients. Keep the legacy layout tool's JSON intact.
fn tool_result(name: &str, result: Result<V>) -> V {
    let mut data = match result {
        Ok(v) => v,
        Err(e) => return json!({"content":[{"type":"text","text":e.to_string()}],"isError":true}),
    };
    let mut blocks = vec![];
    if is_render(name) && data["frame_image"]["data"].is_string() {
        let image = data["frame_image"]
            .as_object_mut()
            .unwrap()
            .remove("data")
            .unwrap();
        blocks.push(json!({"type":"image","mimeType":"image/png","data":image}));
    }
    blocks.insert(0, json!({"type":"text","text":data.to_string()}));
    json!({"content":blocks,"isError":false})
}
pub(crate) fn project_read(project: &V, root: &Path, name: &str, args: &V) -> Result<Option<V>> {
    match name {
        "diagnose_project" => return production::project(project, root, args).map(Some),
        "preview_project_batch" => {
            return production::project_batch(&mut project.clone(), args, false).map(Some);
        }
        "list_production_tasks" | "diagnose_timeline" => {
            let (e, i) =
                tracks::scene_position(project, args["scene"].as_str().context("需要场景 ID")?)?;
            let s = &project["episodes"][e]["scenes"][i];
            return if name == "diagnose_timeline" {
                production::diagnose(s, args)
            } else {
                production::report(s, args, Some((project, root)))
            }
            .map(Some);
        }
        _ => {}
    }
    if name == "check_final_cut" {
        let s = scene(project, args["scene"].as_str().context("scene required")?)?;
        return Ok(Some(final_cut::check(s, args, Some((project, root)))?));
    }
    if name == "validate_scene" {
        let s = scene(project, args["scene"].as_str().context("需要场景 ID")?)?;
        return Ok(Some(validate::scene(s, args, Some((project, root)))?));
    }
    if matches!(name, "search_library" | "inspect_library_item") {
        return personal::read(project, name, args).map(Some);
    }
    tracks::project_read(project, name, args)
}
pub(crate) use tracks::is_project_write;
pub(crate) fn commit_project(
    path: &Path,
    expected: Option<&V>,
    name: &str,
    args: &V,
) -> Result<(V, V)> {
    ensure!(crate::package::native(path), "请先另存为 .aaproj");
    let mut output = None;
    transact(path, None, |project| {
        ensure!(
            expected.is_none_or(|old| old == project),
            "工程已在外部修改，请重新打开"
        );
        let result = if name == "import_library_item" {
            personal::import(project, &crate::package::parent(path)?, args)?
        } else {
            tracks::project_write(project, name, args)?.context("非工程写入工具")?
        };
        sync_legacy(project)?;
        output = Some((result, project.clone()));
        Ok(())
    })?;
    if name == "import_library_item"
        && let Ok(store) = crate::project::personal::Store::current()
    {
        let _ = store.flag(args["id"].as_str().unwrap_or_default(), "used");
    }
    output.context("工程修改未完成")
}
pub(crate) fn candidate_sheet(mut project: V, root: &Path, after: &V) -> Result<String> {
    let key = id(after)?;
    let mut replaced = false;
    for ep in project["episodes"].as_array_mut().context("缺少剧集")? {
        if let Some(s) = ep["scenes"]
            .as_array_mut()
            .and_then(|scenes| scenes.iter_mut().find(|s| s["id"] == key))
        {
            *s = after.clone();
            replaced = true;
            break;
        }
    }
    ensure!(replaced, "候选场景不存在");
    let duration = crate::timeline::length(after);
    let end = (duration - 1.).max(0.);
    let times = if end > 5. {
        vec![0., end * 0.25, end * 0.5, end * 0.75, end]
    } else {
        vec![0.]
    };
    let args = json!({"scene":key,"revision":version(after),"mode":"performance","times_ms":times});
    let output = feedback::render(&project, root, "render_scene_contact_sheet", &args)?;
    Ok(output["frame_image"]["data"]
        .as_str()
        .context("未生成复核画面")?
        .to_owned())
}
pub(crate) fn agent_frame(
    project: &V,
    root: &Path,
    s: &V,
    time: f32,
    setup: bool,
) -> Result<String> {
    let args = json!({"scene":s["id"],"revision":version(s),"mode":if setup{"setup"}else{"performance"},"time_ms":if setup{0.}else{time.clamp(0.,crate::timeline::length(s))}});
    let output = feedback::render(project, root, "render_scene_frame", &args)?;
    Ok(output["frame_image"]["data"]
        .as_str()
        .context("未生成画面")?
        .to_owned())
}
pub(crate) fn agent_tools() -> Vec<V> {
    tools(false)
        .into_iter()
        .filter(|spec| {
            matches!(
                spec["name"].as_str(),
                Some(
                    "list_scenes"
                        | "read_scene"
                        | "apply_commands"
                        | "apply_track_edits"
                        | "check_final_cut"
                        | "check_animation_quality"
                        | "diagnose_timeline"
                        | "list_production_tasks"
                        | "preview_scene_batch"
                        | "apply_scene_batch"
                        | "preview_commands"
                        | "preview_track_edits"
                        | "preview_scene"
                        | "validate_scene"
                )
            )
        })
        .chain([
            tracks::video::batch_spec(true),
            tracks::video::batch_spec(false),
        ])
        .collect()
}
pub(crate) fn is_render(name: &str) -> bool {
    matches!(
        name,
        "render_scene_frame" | "render_scene_contact_sheet" | "render_self_check"
    )
}
fn err(id: V, code: i32, message: &str) -> V {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}
mod feedback;
pub(crate) mod http;
mod presence;
pub(crate) use presence::counts;
pub(crate) mod source;
#[cfg(test)]
mod tests;
mod tracks;
mod validate;
pub(crate) const ENDPOINTS: [&str; 3] = ["mcp-editor", "mcp-agent", "mcp-source"];
pub fn serve(path: &Path, mode: &str) -> Result<()> {
    let delegate = mode == "mcp-agent";
    let mut source = if mode == "mcp-source" {
        Some(source::Session::open(path)?)
    } else {
        load(path)?;
        None
    };
    let catalog = if source.is_some() {
        source::tools()
    } else {
        tools(delegate)
    };
    let mut initialized = false;
    let mut _presence = None;
    let mut ready = false;
    for line in io::stdin().lock().lines() {
        let msg: V = match serde_json::from_str(&line?) {
            Ok(v) => v,
            Err(_) => {
                println!("{}", err(V::Null, -32700, "Parse error"));
                continue;
            }
        };
        if msg["jsonrpc"] != "2.0"
            || !msg["method"].is_string()
            || msg
                .get("id")
                .is_some_and(|id| !id.is_string() && !id.is_i64() && !id.is_u64())
        {
            println!("{}", err(V::Null, -32600, "Invalid Request"));
            continue;
        }
        if msg.get("id").is_none() {
            if initialized && !ready && msg["method"] == "notifications/initialized" {
                ready = true;
                if std::env::var_os("AA_MCP_SELF_TEST").is_none() {
                    _presence = presence::register(path, mode).ok();
                }
            }
            continue;
        }
        let id = msg["id"].clone();
        let p = &msg["params"];
        let result = match msg["method"].as_str() {
            Some("initialize") => {
                if initialized || !p["protocolVersion"].is_string() {
                    println!(
                        "{}",
                        err(id, -32602, "Expected one initialize with protocolVersion")
                    );
                    continue;
                }
                initialized = true;
                let requested = p["protocolVersion"].as_str().unwrap_or("");
                let protocol = match requested {
                    "2024-11-05" | "2025-03-26" | "2025-06-18" | "2025-11-25" => requested,
                    _ => "2025-06-18",
                };
                json!({"protocolVersion":protocol,"capabilities":{"tools":{}},"serverInfo":{"name":mode.replacen("mcp-","animation-",1),"version":env!("CARGO_PKG_VERSION")}})
            }
            Some("ping") => json!({}),
            _ if !ready => {
                println!("{}", err(id, -32002, "Initialize first"));
                continue;
            }
            Some("tools/list") => json!({"tools":catalog}),
            Some("tools/call") => {
                let name = p["name"].as_str().unwrap_or("");
                let empty = json!({});
                let args = p.get("arguments").unwrap_or(&empty);
                if let Err(reason) = validate_args(&catalog, name, args) {
                    println!("{}", err(id, -32602, reason));
                    continue;
                }
                let call = if let Some(session) = source.as_mut() {
                    session.call(name, args)
                } else {
                    invoke(path, delegate, name, args)
                };
                tool_result(name, call)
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

fn validate_args(catalog: &[V], name: &str, args: &V) -> std::result::Result<(), &'static str> {
    let Some(spec) = catalog.iter().find(|t| t["name"] == name) else {
        return Err("Unknown tool");
    };
    let schema = &spec["inputSchema"];
    if !args
        .as_object()
        .is_some_and(|obj| obj.keys().all(|k| schema["properties"].get(k).is_some()))
        || schema["required"]
            .as_array()
            .unwrap()
            .iter()
            .any(|k| args.get(k.as_str().unwrap()).is_none())
    {
        return Err("Invalid tool arguments");
    }
    Ok(())
}
