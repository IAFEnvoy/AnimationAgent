#[cfg(any(not(test), not(windows)))]
use anyhow::Context;
use anyhow::{Result, ensure};
#[cfg(test)]
use local::abi;
use std::{ffi::c_void, path::Path};
#[cfg(not(test))]
#[path = "../audio/abi.rs"]
mod abi;

#[cfg(not(test))]
pub(super) fn preflight() -> Result<()> {
    entry().map(|_| ())
}

#[cfg(not(test))]
fn entry() -> Result<abi::Decode> {
    use std::sync::OnceLock;
    struct Decoder {
        _library: libloading::Library,
        decode: abi::Decode,
    }
    static MODULE: OnceLock<Decoder> = OnceLock::new();
    if let Some(module) = MODULE.get() {
        return Ok(module.decode);
    }
    let file = std::env::current_exe()?.with_file_name(libloading::library_filename("aa_audio"));
    // Only load the application component adjacent to the EXE. Don't search a
    // project directory, PATH or the effects library for native code.
    let load = || -> Result<Decoder> {
        #[cfg(windows)]
        let library: libloading::Library = {
            use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
            unsafe { Library::load_with_flags(&file, LOAD_LIBRARY_SEARCH_SYSTEM32)? }.into()
        };
        #[cfg(not(windows))]
        let library = unsafe { libloading::Library::new(&file)? };
        // Each exported name has the fixed C signature documented in audio/abi.rs.
        let version =
            unsafe { library.get::<unsafe extern "C" fn() -> u32>(b"aa_audio_abi_version\0")?() };
        ensure!(
            version == abi::VERSION,
            "音频 ABI 不匹配，期望 {}，实际 {version}",
            abi::VERSION
        );
        let decode = unsafe { *library.get::<abi::Decode>(b"aa_audio_decode_v1\0")? };
        Ok(Decoder {
            _library: library,
            decode,
        })
    };
    let module =
        load().with_context(|| format!("无法加载音频模块 {}，请恢复同版本文件", file.display()))?;
    Ok(MODULE.get_or_init(|| module).decode)
}

// Cargo's unit-test profile does not necessarily produce a sibling cdylib.
// Exercise the identical C entry point here. Installer tests load the real DLL.
#[cfg(test)]
#[path = "../audio/lib.rs"]
mod local;
#[cfg(test)]
fn entry() -> Result<abi::Decode> {
    ensure!(
        local::aa_audio_abi_version() == abi::VERSION,
        "ABI mismatch"
    );
    Ok(local::aa_audio_decode_v1)
}

type Sink<'a> = dyn FnMut(&[f32], u32) -> Result<()> + 'a;
unsafe extern "C" fn receive(ctx: *mut c_void, data: *const f32, count: usize, rate: u32) -> i32 {
    if ctx.is_null()
        || data.is_null()
        || !count.is_multiple_of(2)
        || count > isize::MAX as usize / 4
        || rate == 0
    {
        return 1;
    }
    std::panic::catch_unwind(|| {
        // decode_v1 borrows the output exclusively and calls us synchronously.
        let sink = unsafe { &mut *ctx.cast::<&mut Sink<'_>>() };
        let data = unsafe { std::slice::from_raw_parts(data, count) };
        i32::from(sink(data, rate).is_err())
    })
    .unwrap_or(1)
}
pub(crate) fn decode(file: &Path) -> Result<(Vec<f32>, f64)> {
    let mut samples = Vec::new();
    let mut rate = 0;
    stream_decode(file, &mut |data, hz| {
        samples.try_reserve(data.len())?;
        samples.extend_from_slice(data);
        rate = hz;
        Ok(())
    })?;
    ensure!(rate > 0 && !samples.is_empty(), "解码器未返回音频数据");
    Ok((samples, rate as f64))
}
pub(crate) fn stream_decode(file: &Path, mut output: &mut Sink<'_>) -> Result<()> {
    #[cfg(windows)]
    let path = {
        use std::os::windows::ffi::OsStrExt;
        file.as_os_str().encode_wide().collect::<Vec<_>>()
    };
    #[cfg(not(windows))]
    let path = file
        .to_str()
        .context("无效的音频路径")?
        .encode_utf16()
        .collect::<Vec<_>>();
    let decode = entry()?;

    let mut error = [0u8; 1024];
    // All buffers live until the synchronous call completes.
    let status = unsafe {
        decode(
            path.as_ptr(),
            path.len(),
            Some(receive),
            std::ptr::from_mut(&mut output).cast(),
            error.as_mut_ptr(),
            error.len(),
        )
    };
    let end = error.iter().position(|&c| c == 0).unwrap_or(error.len());
    ensure!(
        status == 0,
        "音频解码失败 {} ({status}) {}",
        file.display(),
        String::from_utf8_lossy(&error[..end])
    );
    Ok(())
}
