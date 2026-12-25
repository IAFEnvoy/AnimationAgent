use super::*;
use std::{
    fs::File,
    io::{Read, Seek, Write},
};
#[derive(Default)]
pub(super) struct Guard {
    attempt: Option<File>,
    composing: bool,
    pub(super) ime_block: bool,
    shortcut_focus_block: bool,
    pub(super) safe: bool,
    last_check: Option<Instant>,
}
// The open lock distinguishes a stalled peer from a previous failed launch.
fn attempt(path: &Path) -> Result<(File, u8)> {
    let mut f = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    f.try_lock()?;
    let mut b = [0u8];
    f.read_exact(&mut b).ok();
    f.rewind()?;
    f.write_all(&[b[0].saturating_add(1)])?;
    f.sync_data()?;
    Ok((f, b[0]))
}
impl Guard {
    pub(super) fn start() -> Self {
        let mut g = Self::default();
        let smoke = std::env::var_os("ANIMATION_AGENT_SMOKE").is_some();
        if !smoke && let Some(root) = std::env::var_os("LOCALAPPDATA") {
            let dir = PathBuf::from(root).join("AnimationAgent");
            if std::fs::create_dir_all(&dir).is_ok()
                && let Ok((file, prior)) = attempt(&dir.join("startup-attempts"))
            {
                g.attempt = Some(file);
                if prior >= 2 {
                    g.safe = crate::dialog::confirm(
                        "启动恢复",
                        "前两次启动未进入编辑器。是否仅加载内置特效并临时使用默认工作区？不会删除原有布局或插件。",
                    );
                }
            }
        }
        g.safe |= std::env::var_os("ANIMATION_AGENT_SAFE_MODE").is_some_and(|v| v == "1");
        if g.safe {
            crate::effects::bundled_only();
        }
        g
    }
    pub(super) fn ready(&mut self) {
        if let Some(file) = self.attempt.take() {
            let _ = file.set_len(0);
        }
    }
    pub(super) fn input(&mut self, raw: &e::RawInput, had_widget_focus: bool) {
        self.ime_block = self.composing;
        self.shortcut_focus_block = had_widget_focus || !raw.focused;
        for event in &raw.events {
            match event {
                e::Event::Ime(ime) => {
                    self.ime_block = true;
                    match ime {
                        e::ImeEvent::Preedit { text, .. } => self.composing = !text.is_empty(),
                        e::ImeEvent::DeleteSurrounding { .. } => {}
                        _ => self.composing = false,
                    }
                }
                e::Event::WindowFocused(false) => {
                    self.composing = false;
                    self.ime_block = true;
                }
                e::Event::PointerButton { pressed: true, .. } => {
                    self.composing = false;
                    self.shortcut_focus_block = true;
                }
                _ => {}
            }
        }
        if !raw.focused {
            self.composing = false;
            self.ime_block = true;
        }
    }
    pub(super) fn blocks_shortcuts(&self, ctx: &e::Context) -> bool {
        self.ime_block || self.shortcut_focus_block || ctx.egui_wants_keyboard_input()
    }
    pub(super) fn check_window(&mut self, _ui: &Ui, _frame: &eframe::Frame) {
        if self
            .last_check
            .is_some_and(|t| t.elapsed() < Duration::from_secs(1))
            || _ui.input(|i| i.pointer.any_down())
        {
            return;
        }
        self.last_check = Some(Instant::now());
        #[cfg(windows)]
        {
            use windows_sys::Win32::{
                Foundation::RECT, Graphics::Gdi::*, UI::WindowsAndMessaging::*,
            };
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            let Ok(handle) = _frame.window_handle() else {
                return;
            };
            let RawWindowHandle::Win32(win) = handle.as_raw() else {
                return;
            };
            let h = win.hwnd.get() as *mut _;
            // Work in Win32 physical coordinates so mixed-DPI monitor origins are not rescaled.
            unsafe {
                if IsIconic(h) != 0 || IsZoomed(h) != 0 || IsWindowVisible(h) == 0 {
                    return;
                }
                let mut r = RECT::default();
                if GetWindowRect(h, &mut r) == 0 {
                    return;
                }
                r.bottom = r.bottom.min(r.top + 28);
                if !MonitorFromRect(&r, MONITOR_DEFAULTTONULL).is_null() {
                    return;
                }
                let mut m = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m) != 0 {
                    SetWindowPos(
                        h,
                        std::ptr::null_mut(),
                        m.rcWork.left + 8,
                        m.rcWork.top + 8,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                    );
                }
            }
        }
    }
}
#[test]
fn launch_counter_resets_only_on_success() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("count");
    for expected in 0..=2 {
        let (file, n) = attempt(&path)?;
        assert_eq!(n, expected);
        assert!(attempt(&path).is_err());
        if n == 2 {
            Guard {
                attempt: Some(file),
                ..Default::default()
            }
            .ready();
        }
    }
    assert_eq!(attempt(&path)?.1, 0);
    Ok(())
}
#[test]
fn ime_commit_still_blocks_that_frame() {
    let mut g = Guard::default();
    let mut raw = e::RawInput {
        focused: true,
        ..Default::default()
    };
    raw.events.push(e::Event::Ime(e::ImeEvent::Preedit {
        text: "ma".into(),
        active_range_chars: None,
    }));
    g.input(&raw, false);
    assert!(g.ime_block);
    raw.events = vec![e::Event::Ime(e::ImeEvent::DeleteSurrounding {
        before_chars: 1,
        after_chars: 0,
    })];
    g.input(&raw, false);
    assert!(g.ime_block);
    raw.events.clear();
    g.input(&raw, false);
    assert!(g.ime_block);
    raw.events
        .push(e::Event::Ime(e::ImeEvent::Commit("马".into())));
    g.input(&raw, false);
    assert!(g.ime_block);
    raw.events.clear();
    g.input(&raw, false);
    assert!(!g.ime_block);
}
#[test]
fn focus_transitions_block_global_shortcuts_for_the_frame() {
    let mut g = Guard::default();
    let ctx = e::Context::default();
    let mut raw = e::RawInput {
        focused: true,
        ..Default::default()
    };
    g.input(&raw, true);
    assert!(g.blocks_shortcuts(&ctx));
    raw.events.push(e::Event::PointerButton {
        pos: e::Pos2::ZERO,
        button: e::PointerButton::Primary,
        pressed: true,
        modifiers: e::Modifiers::NONE,
    });
    g.input(&raw, false);
    assert!(g.blocks_shortcuts(&ctx));
    raw.events = vec![
        e::Event::WindowFocused(false),
        e::Event::WindowFocused(true),
    ];
    g.input(&raw, false);
    assert!(g.blocks_shortcuts(&ctx));
    raw.events.clear();
    g.input(&raw, false);
    assert!(!g.blocks_shortcuts(&ctx));
}
