//! Synchronous, versioned byte protocol. Neither allocation nor panic crosses the ABI.
use anyhow::{Context, Result, ensure};
use std::{
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};
pub type Emit = unsafe extern "C" fn(*mut c_void, u32, *const u8, usize) -> i32;
pub type Entry = unsafe extern "C" fn(u32, *const u8, usize, Option<Emit>, *mut c_void) -> i32;
pub type Sink<'a> = dyn FnMut(u32, &[u8]) -> Result<()> + 'a;
pub type Handler = fn(u32, &[u8], &mut Sink<'_>) -> Result<()>;
const ERROR: u32 = u32::MAX;
static MODULE: OnceLock<&'static str> = OnceLock::new();
pub(crate) fn domain() -> &'static str {
    MODULE.get().copied().unwrap_or("local")
}

#[macro_export]
macro_rules! component {
    ($entry:ident,$handler:path) => {
        /// # Safety
        /// Input is readable for len bytes; emit and ctx remain valid until return.
        /// The receiver must copy borrowed data synchronously and never unwind.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $entry(
            op: u32,
            ptr: *const u8,
            len: usize,
            emit: Option<$crate::bridge::Emit>,
            ctx: *mut std::ffi::c_void,
        ) -> i32 {
            unsafe {
                $crate::bridge::serve((env!("CARGO_PKG_NAME"), $handler), op, ptr, len, emit, ctx)
            }
        }
    };
}

/// # Safety
/// The input, callback, and context must satisfy the component entry contract.
pub unsafe fn serve(
    (name, handler): (&'static str, Handler),
    op: u32,
    ptr: *const u8,
    len: usize,
    emit: Option<Emit>,
    ctx: *mut c_void,
) -> i32 {
    let Some(emit) = emit else { return -1 };
    if ptr.is_null() || len > isize::MAX as usize {
        return -1;
    }
    MODULE.get_or_init(|| name);
    let mut send = |tag, bytes: &[u8]| -> Result<()> {
        let status = unsafe { emit(ctx, tag, bytes.as_ptr(), bytes.len()) };
        ensure!(status == 0, "接收端取消");
        Ok(())
    };
    match catch_unwind(AssertUnwindSafe(|| {
        let data = unsafe { std::slice::from_raw_parts(ptr, len) };
        handler(op, data, &mut send).map_err(|e| format!("{e:#}"))
    })) {
        Ok(Ok(())) => 0,
        Ok(Err(e)) => {
            let _ = send(ERROR, e.as_bytes());
            1
        }
        Err(_) => {
            let _ = send(ERROR, b"component panic");
            2
        }
    }
}
#[cfg(not(test))]
fn entry(name: &'static str) -> Result<Entry> {
    use std::{collections::HashMap, sync::Mutex};
    static CACHE: OnceLock<Mutex<HashMap<&'static str, (libloading::Library, Entry)>>> =
        OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some((_, f)) = cache.lock().unwrap().get(name) {
        return Ok(*f);
    }
    let base = format!("aa_{name}");
    let path = std::env::current_exe()?.with_file_name(libloading::library_filename(&base));
    let what = || format!("无法加载 {}，请恢复同版本组件", path.display());
    #[cfg(windows)]
    let lib: libloading::Library = {
        use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
        unsafe { Library::load_with_flags(&path, LOAD_LIBRARY_SEARCH_SYSTEM32) }
            .with_context(what)?
            .into()
    };
    #[cfg(not(windows))]
    let lib = unsafe { libloading::Library::new(&path) }.with_context(what)?;
    let f = unsafe {
        *lib.get::<Entry>(format!("{base}_v1\0").as_bytes())
            .with_context(what)?
    };
    Ok(cache.lock().unwrap().entry(name).or_insert((lib, f)).1)
}

#[cfg(not(test))]
struct Receiver<'a> {
    sink: &'a mut Sink<'a>,
    error: Option<anyhow::Error>,
}
#[cfg(not(test))]
unsafe extern "C" fn receive(ctx: *mut c_void, tag: u32, ptr: *const u8, len: usize) -> i32 {
    if ctx.is_null() || ptr.is_null() || len > isize::MAX as usize {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let r = unsafe { &mut *ctx.cast::<Receiver>() };
        let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
        if r.error.is_some() {
            return 1;
        }
        if tag == ERROR {
            r.error = Some(anyhow::anyhow!("{}", String::from_utf8_lossy(bytes)));
            return 0;
        }
        if let Err(e) = (r.sink)(tag, bytes) {
            r.error = Some(e);
            return 1;
        }
        0
    }))
    .unwrap_or(-1)
}
pub fn invoke(
    name: &'static str,
    op: u32,
    input: &impl serde::Serialize,
    sink: impl FnMut(u32, &[u8]) -> Result<()>,
) -> Result<()> {
    invoke_bytes(name, op, &serde_json::to_vec(input)?, sink)
}
pub(crate) fn invoke_bytes(
    name: &'static str,
    op: u32,
    bytes: &[u8],
    mut sink: impl FnMut(u32, &[u8]) -> Result<()>,
) -> Result<()> {
    ensure!(
        matches!(
            name,
            "import" | "typography" | "agent" | "project"
        ),
        "未知组件"
    );

    #[cfg(test)]
    {
        let f: Handler = match name {
            "agent" => crate::services::agent,
            "import" => crate::services::import,
            "project" => crate::services::project,
            "typography" => crate::services::typography,
            _ => unreachable!(),
        };
        f(op, bytes, &mut sink)
    }
    #[cfg(not(test))]
    {
        if name == "agent" {
            return aa_agent_api::client::invoke(op, bytes, &mut sink);
        }
        let f = entry(name)?;
        let mut r = Receiver {
            sink: &mut sink,
            error: None,
        };
        let rc = unsafe {
            f(
                op,
                bytes.as_ptr(),
                bytes.len(),
                Some(receive),
                std::ptr::from_mut(&mut r).cast(),
            )
        };
        if let Some(e) = r.error {
            return Err(e);
        }
        ensure!(rc == 0, "aa_{name} 调用失败 ({rc})");
        Ok(())
    }
}
pub(crate) fn request<T: serde::de::DeserializeOwned>(
    name: &'static str,
    op: u32,
    input: &impl serde::Serialize,
) -> Result<T> {
    let mut output = None;
    invoke(name, op, input, |tag, bytes| {
        ensure!(tag == 0 && output.is_none(), "组件返回重复结果");
        output = Some(serde_json::from_slice(bytes)?);
        Ok(())
    })?;
    output.context("组件未返回结果")
}
pub(crate) fn reply(sink: &mut Sink<'_>, v: &impl serde::Serialize) -> Result<()> {
    sink(0, &serde_json::to_vec(v)?)
}
