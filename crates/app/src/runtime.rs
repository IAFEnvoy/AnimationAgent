mod ai;
mod api;
mod automation;
mod desktop;
pub mod dialog;
mod effects;
mod engine;
mod project;
mod render;
pub use render::stage;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result, bail};
use automation::{agent, mcp};
use desktop::{inspector, library, motion, workbench};
use engine::{media, timeline};
use project::{document, editor, package};
use std::path::Path;
pub mod bridge;
pub mod services;
pub fn run(args: Vec<String>) -> Result<()> {
    let mode = args.first().map(String::as_str).unwrap_or("desktop");
    let project = || {
        args.get(1)
            .map(Path::new)
            .context("需要 .aaproj 或 .anime 路径")
    };
    match mode {
        "desktop-http" => desktop::start_http(
            project()?,
            args.get(2).map(String::as_str).unwrap_or("17863").parse()?,
        ),
        "desktop" => desktop::start(args.get(1)),
        "import-screenplay" => desktop::start_import(
            project()?,
            Path::new(args.get(2).context("需要 .aascript 剧本设计路径")?),
        ),
        "import-info" => {
            let batch = project::imports::Batch::load(vec![project()?.to_owned()], false)?;
            println!(
                "{}",
                serde_json::json!({"items":batch.items.len(),"scenes":batch.stages.len(),"notices":batch.notices})
            );
            Ok(())
        }
        "audio-info" => {
            let file = args.get(1).context("需要音频文件路径")?;
            println!("{}", media::analyze(Path::new(file), file)?);
            Ok(())
        }
        "export" => {
            let doc = document::Document::open(project()?)?;
            let ep = args
                .get(3)
                .map(|v| v.parse::<usize>())
                .transpose()?
                .unwrap_or(1)
                .checked_sub(1)
                .context("分集从 1 开始")?;
            let used = media::export(
                doc.root(),
                &doc.p,
                &doc.p["episodes"][ep],
                Path::new(args.get(2).context("缺少视频目标路径")?),
                Default::default(),
                media::Settings::parse(args.get(4..).unwrap_or_default())?,
            )?;
            println!("已导出 · {}", used.label());
            Ok(())
        }
        "share" | "estimate" => {
            let base = args.get(if mode == "share" { 3 } else { 2 }).map(Path::new);
            let plan = project::share::Plan::new(project()?, base)?;
            println!("{}", plan.summary());
            for file in &plan.sources {
                println!("{file}");
            }
            if mode == "share" {
                plan.write(Path::new(args.get(2).context("缺少 .aapack 目标")?))?;
            }
            Ok(())
        }
        "extract" => {
            let path = project::share::unpack(
                project()?,
                Path::new(args.get(2).context("缺少输出目录")?),
                args.get(3).map(Path::new),
            )?;
            println!("{}", path.display());
            Ok(())
        }
        "pack" => {
            let dest = Path::new(args.get(2).context("缺少 .aaproj 目标文件")?);
            document::Document::open(project()?)?.save_copy(dest)
        }
        "new" => editor::create(project()?),
        "mcp-http" => mcp::http::background(
            project()?,
            args.get(2).map(String::as_str).unwrap_or("editor"),
            args.get(3).map(String::as_str).unwrap_or("17863").parse()?,
        ),
        "mcp-editor" | "mcp-agent" | "mcp-source" => mcp::serve(project()?, mode),
        "agent" => {
            let result = agent::batch(
                project()?,
                serde_json::from_str(args.get(2).context("需要任务 JSON 数组")?)?,
            )?;
            println!("{result}");
            Ok(())
        }
        _ if [".fla", ".xfl", ".anicraft"]
            .iter()
            .any(|ext| mode.to_ascii_lowercase().ends_with(ext))
            || mode.ends_with(".aapack")
            || mode.ends_with(".anime")
            || package::native(Path::new(mode)) =>
        {
            desktop::start(args.first())
        }
        _ => bail!(
            "desktop | desktop-http | import-screenplay | new | share | estimate | extract | pack | import-info | audio-info | export | mcp-editor | mcp-agent | mcp-source | mcp-http | agent"
        ),
    }
}
