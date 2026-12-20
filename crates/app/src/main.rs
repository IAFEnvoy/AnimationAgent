#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use anyhow::Result;

fn main() -> Result<()> {
    if let Some(path) = std::env::var_os("ANIMATION_AGENT_STARTUP_LOG")
        && let Ok(mut log) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
    {
        use std::io::Write;
        let _ = writeln!(
            log,
            "pid={} unix_us={} main",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_micros()
        );
    }
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    #[cfg(all(windows, not(debug_assertions)))]
    let desktop = match args.first().map(String::as_str) {
        None | Some("desktop" | "desktop-http") => true,
        Some("mcp-http") => false,
        Some(_) => {
            attach_cli_console();
            false
        }
    };
    let result = aa_core::bridge::invoke("editor", 0, &args, |_, _| Ok(()));
    #[cfg(all(windows, not(debug_assertions)))]
    if desktop
        && std::env::var_os("ANIMATION_AGENT_SMOKE").is_none()
        && let Err(error) = &result
    {
        rfd::MessageDialog::new()
            .set_title("AnimationAgent 无法启动")
            .set_description(format!("{error:#}"))
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
    result
}

#[cfg(all(windows, not(debug_assertions)))]
fn attach_cli_console() {
    use windows_sys::Win32::{Foundation::INVALID_HANDLE_VALUE, System::Console::*};

    // Reuse a terminal if there is one; never allocate a console. Keep any
    // inherited handles so pipelines, file redirection and MCP stdio still work.
    // SAFETY: These APIs only inspect or update this process's console handles.
    unsafe {
        let handles = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
            .map(|kind| (kind, GetStdHandle(kind)));
        if handles
            .iter()
            .any(|&(_, h)| h.is_null() || h == INVALID_HANDLE_VALUE)
            && AttachConsole(ATTACH_PARENT_PROCESS) != 0
        {
            for (kind, handle) in handles {
                if !handle.is_null() && handle != INVALID_HANDLE_VALUE {
                    SetStdHandle(kind, handle);
                }
            }
        }
    }
}
