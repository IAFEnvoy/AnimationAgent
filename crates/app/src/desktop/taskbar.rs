//! The taskbar is optional. Never fail an export when Explorer or COM is unavailable.
#[derive(Default)]
pub(super) struct Taskbar {
    last: Option<u32>,
}
impl Taskbar {
    pub fn update(&mut self, frame: &eframe::Frame, value: Option<u32>) {
        if self.last == value {
            return;
        }
        self.last = value;
        #[cfg(windows)]
        {
            let _ = show(frame, value);
        }
        #[cfg(not(windows))]
        let _ = frame;
    }
}
#[cfg(windows)]
fn show(frame: &eframe::Frame, value: Option<u32>) -> anyhow::Result<()> {
    use windows::Win32::{
        Foundation::{HWND, RPC_E_CHANGED_MODE},
        System::Com::*,
        UI::Shell::*,
    };
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let RawWindowHandle::Win32(window) = frame.window_handle()?.as_raw() else {
        return Ok(());
    };
    let hwnd = HWND(window.hwnd.get() as *mut _);
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    // The borrowed HWND lives through the call. Balance only our own COM initialization;
    // the interface must be released before leaving its apartment.
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _guard = if init == RPC_E_CHANGED_MODE {
            None
        } else {
            init.ok()?;
            Some(Guard)
        };
        let bar: ITaskbarList3 = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)?;
        bar.HrInit()?;
        match value {
            None => bar.SetProgressState(hwnd, TBPF_NOPROGRESS)?,
            Some(0 | 100..) => bar.SetProgressState(hwnd, TBPF_INDETERMINATE)?,
            Some(n) => {
                bar.SetProgressState(hwnd, TBPF_NORMAL)?;
                bar.SetProgressValue(hwnd, n.into(), 100)?;
            }
        }
    }
    Ok(())
}
