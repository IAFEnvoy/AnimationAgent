#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod chat;
mod index_store;
#[cfg(all(test, feature = "smoke-index"))]
mod sp05_perf;
#[cfg(all(test, feature = "smoke-index"))]
mod sp05_r1_perf;
mod theme;
mod workflow;

use anyhow::{Context, Result, bail};
use std::ffi::OsString;
use std::path::PathBuf;

#[derive(Debug, Clone, Default)]
struct Cli {
    open: Option<PathBuf>,
    project: Option<PathBuf>,
}

enum Command {
    Run(Cli),
    Print(String),
}

fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Command> {
    let mut args = args.into_iter();
    let mut cli = Cli::default();
    while let Some(argument) = args.next() {
        let text = argument.to_str().context("命令行参数不是有效的 Unicode")?;
        match text {
            "--open" => {
                let value = args.next().context("--open 需要一个 .aascript 路径")?;
                ensure_no_open(&cli, "--open")?;
                cli.open = Some(PathBuf::from(value));
            }
            "--project" => {
                let value = args.next().context("--project 需要一个 .aaproj 路径提示")?;
                ensure_no_project(&cli)?;
                cli.project = Some(PathBuf::from(value));
            }
            "--help" | "-h" => {
                return Ok(Command::Print(help()));
            }
            "--version" | "-V" => {
                return Ok(Command::Print(format!(
                    "aa_screenplay {}",
                    env!("CARGO_PKG_VERSION")
                )));
            }
            _ => bail!("未知参数：{text}（可用：--open、--project、--help、--version）"),
        }
    }
    Ok(Command::Run(cli))
}

fn ensure_no_open(cli: &Cli, flag: &str) -> Result<()> {
    anyhow::ensure!(cli.open.is_none(), "{flag} 只能指定一次");
    Ok(())
}

fn ensure_no_project(cli: &Cli) -> Result<()> {
    anyhow::ensure!(cli.project.is_none(), "--project 只能指定一次");
    Ok(())
}

fn window_size() -> [f32; 2] {
    std::env::var("ANIMATION_AGENT_SCREENPLAY_WINDOW")
        .ok()
        .and_then(|value| {
            let (width, height) = value.split_once('x')?;
            let width = width.parse().ok()?;
            let height = height.parse().ok()?;
            (width >= 1000. && height >= 640.).then_some([width, height])
        })
        .unwrap_or([1320., 860.])
}

fn help() -> String {
    [
        "AnimationAgent 剧本工作台",
        "",
        "用法：",
        "  aa_screenplay.exe",
        "  aa_screenplay.exe --open \"D:\\作品\\测试剧本.aascript\"",
        "  aa_screenplay.exe --open \"D:\\作品\\测试剧本.aascript\" --project \"D:\\作品\\测试工程.aaproj\"",
        "",
        "--open 打开 .aascript；--project 仅作为目标工程提示。工作台不写入 .aaproj；",
        "可在 工具 → 发送到动画编辑器… 中把已保存的剧本设计交给动画编辑器确认导入。",
    ]
    .join("\n")
}

fn main() {
    if let Err(error) = run() {
        let message = format!("{error:#}");
        eprintln!("{message}");
        rfd::MessageDialog::new()
            .set_title("AnimationAgent 剧本工作台")
            .set_description(message)
            .set_level(rfd::MessageLevel::Error)
            .show();
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let cli = match parse(std::env::args_os().skip(1))? {
        Command::Run(cli) => cli,
        Command::Print(text) => {
            println!("{text}");
            return Ok(());
        }
    };
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../assets/logo.png"))
                    .expect("embedded screenplay icon"),
            )
            .with_title("AnimationAgent 剧本工作台")
            .with_inner_size(window_size())
            .with_min_inner_size([1000., 640.]),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "AnimationAgent 剧本工作台",
        options,
        Box::new(move |cc| {
            theme::install_fonts(&cc.egui_ctx);
            theme::install(&cc.egui_ctx);
            Ok(Box::new(app::ScreenplayApp::new(cli, cc.egui_ctx.clone())))
        }),
    )
    .map_err(|error| anyhow::anyhow!(error.to_string()))
}
