//! One temporary Explorer icon per window. No persistent tray process or focus stealing.
use super::Finished;

#[derive(Default, Clone)]
pub(super) struct Tray {
    #[cfg(windows)]
    window: Option<std::sync::Arc<native::Window>>,
}
impl Tray {
    pub(super) fn attach(&mut self, _frame: &eframe::Frame) {
        #[cfg(windows)]
        if self.window.is_none() {
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(handle) = _frame.window_handle()
                && let RawWindowHandle::Win32(win) = handle.as_raw()
            {
                self.window = Some(native::Window::new(win.hwnd.get()).into());
            }
        }
    }
    pub(super) fn finished(&self, result: &anyhow::Result<Finished>) {
        // Do not expose project paths, dialogue or raw server errors on the lock screen.
        let text = match result {
            Ok(Finished::Mounted(..)) => "元件库索引已就绪。",
            Ok(Finished::Placed(_)) => "素材读取完成，请返回编辑器查看。",
            Ok(Finished::Video(..)) => "视频导出完成。",
            Ok(Finished::Batch(summary)) => summary.as_str(),
            Ok(Finished::Edit(_)) => "语音合成任务已结束，请返回编辑器查看。",
            Ok(Finished::Import(_) | Finished::MediaIndex(_)) => "素材解析完成，等待确认导入。",
            Ok(Finished::Preview(..)) => "分享包预览已生成，等待确认。",
            Ok(Finished::Shared(_)) => "工程分享包已生成。",
            Err(_) => "后台任务未完成，请返回编辑器查看详情。",
        };
        self.send(text, result.is_err());
    }
    pub(super) fn send(&self, _text: &str, _warning: bool) {
        #[cfg(windows)]
        if let Some(window) = &self.window {
            window.send(_text, _warning);
        }
    }
}

#[cfg(windows)]
mod native {
    use std::{
        sync::{Mutex, mpsc},
        time::Duration,
    };
    use windows_sys::Win32::{
        Foundation::HWND,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Shell::*, WindowsAndMessaging::*},
    };
    type Message = (String, bool);
    pub(super) struct Window {
        hwnd: isize,
        sender: Mutex<Option<mpsc::Sender<Message>>>,
    }
    fn background(hwnd: HWND) -> bool {
        let mut owner = 0;
        let mut front = 0;
        // No dereference of the borrowed HWND. Reject destroyed or recycled windows.
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut owner);
            GetWindowThreadProcessId(GetForegroundWindow(), &mut front);
        }
        owner == std::process::id() && front != owner
    }
    impl Window {
        pub(super) fn new(hwnd: isize) -> Self {
            Self {
                hwnd,
                sender: Mutex::default(),
            }
        }
        pub(super) fn send(&self, text: &str, warning: bool) {
            let hwnd = self.hwnd;
            if !background(hwnd as HWND) {
                return;
            }
            let Ok(mut sender) = self.sender.lock() else {
                return;
            };
            let message = (text.to_owned(), warning);
            if let Some(tx) = sender.as_ref()
                && tx.send(message.clone()).is_ok()
            {
                return;
            }
            let (tx, rx) = mpsc::channel();
            if std::thread::Builder::new()
                .name("tray-notice".into())
                .spawn(move || run(hwnd as HWND, rx))
                .is_ok()
            {
                let _ = tx.send(message);
                *sender = Some(tx);
            }
        }
    }
    fn wide<const N: usize>(s: &str) -> [u16; N] {
        let mut out = [0; N];
        let mut i = 0;
        for c in s.chars().take_while(|c| *c != '\0') {
            let len = c.len_utf16();
            if i + len >= N {
                break;
            }
            c.encode_utf16(&mut out[i..]);
            i += len;
        }
        out
    }
    fn run(hwnd: HWND, rx: mpsc::Receiver<Message>) {
        // LoadIcon returns a shared resource. Explorer may be absent; never fail a task.
        let icon = unsafe { LoadIconW(GetModuleHandleW(std::ptr::null()), 1usize as _) };
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 0x4141,
            hIcon: icon,
            szTip: wide("AnimationAgent"),
            szInfoTitle: wide("AnimationAgent"),
            ..Default::default()
        };
        let mut added = false;
        loop {
            let message = if added {
                match rx.recv_timeout(Duration::from_secs(30)) {
                    Ok(m) => m,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        unsafe {
                            Shell_NotifyIconW(NIM_DELETE, &data);
                        }
                        added = false;
                        continue;
                    }
                    Err(_) => break,
                }
            } else if let Ok(m) = rx.recv() {
                m
            } else {
                break;
            };
            if !background(hwnd) {
                continue;
            }
            data.szInfo = wide(&message.0);
            data.dwInfoFlags =
                NIIF_RESPECT_QUIET_TIME | if message.1 { NIIF_WARNING } else { NIIF_INFO };
            data.uFlags = NIF_ICON | NIF_TIP | NIF_INFO;
            // Retry ADD if Explorer restarted and lost our registered icon.
            added = unsafe {
                (added && Shell_NotifyIconW(NIM_MODIFY, &data) != 0)
                    || Shell_NotifyIconW(NIM_ADD, &data) != 0
            };
        }
        if added {
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &data);
            }
        }
    }
    #[test]
    fn truncation_keeps_surrogate_pairs_and_terminator() {
        assert_eq!(wide::<3>("中🎬"), [0x4e2d, 0, 0]);
        assert_eq!(wide::<4>("中🎬影"), [0x4e2d, 0xd83c, 0xdfac, 0]);
    }
}
