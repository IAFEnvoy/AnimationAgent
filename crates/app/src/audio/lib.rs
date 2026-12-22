//! Audio decoder DLL. Keep the exports synchronous and allocation ownership local.
pub(crate) mod abi;
use abi::{Emit, VERSION};
use anyhow::{Context, Result, ensure};
use std::{
    ffi::c_void,
    fs::File,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
};
use symphonia::core::{audio::SampleBuffer, io::MediaSourceStream, probe::Hint};

#[unsafe(no_mangle)]
pub extern "C" fn aa_audio_abi_version() -> u32 {
    VERSION
}

const _: abi::Decode = aa_audio_decode_v1;

/// # Safety
/// Path is readable for len UTF-16 units. Error storage is writable for cap bytes.
/// The caller owns ctx and keeps the callback valid until return. The callback
/// must not unwind or retain the borrowed interleaved PCM block.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aa_audio_decode_v1(
    path: *const u16,
    len: usize,
    emit: Option<Emit>,
    ctx: *mut c_void,
    error: *mut u8,
    cap: usize,
) -> i32 {
    if path.is_null() || len == 0 || len > 32768 || emit.is_none() || error.is_null() || cap == 0 {
        return -1;
    }
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<()> {
        let units = unsafe { std::slice::from_raw_parts(path, len) };
        #[cfg(windows)]
        let file = {
            use std::os::windows::ffi::OsStringExt;
            PathBuf::from(std::ffi::OsString::from_wide(units))
        };
        #[cfg(not(windows))]
        let file = PathBuf::from(String::from_utf16(units)?);
        let emit = emit.unwrap();
        decode(&file, |block, rate| {
            let rc = unsafe { emit(ctx, block.as_ptr(), block.len(), rate) };
            ensure!(rc == 0, "主程序拒绝音频数据");
            Ok(())
        })
    }));
    let (status, message) = match result {
        Ok(Ok(())) => return 0,
        Ok(Err(e)) => (1, e.to_string()),
        Err(_) => (2, "解码器内部异常".to_owned()),
    };
    let count = message.len().min(cap - 1);
    unsafe {
        std::ptr::copy_nonoverlapping(message.as_ptr(), error, count);
        *error.add(count) = 0;
    }
    status
}

fn decode(file: &Path, mut emit: impl FnMut(&[f32], u32) -> Result<()>) -> Result<()> {
    let mut hint = Hint::new();
    if let Some(ext) = file.extension().and_then(|v| v.to_str()) {
        hint.with_extension(ext);
    }
    let stream = MediaSourceStream::new(Box::new(File::open(file)?), Default::default());
    let mut input = symphonia::default::get_probe()
        .format(&hint, stream, &Default::default(), &Default::default())?
        .format;
    // Video tracks in Symphonia 0.5 have neither audio parameters nor an audio codec.
    // A recognized audio stream with an unavailable decoder must not look like silence.
    let Some(track) = input.tracks().iter().find(|track| {
        let params = &track.codec_params;
        params.sample_rate.is_some()
            || params.channels.is_some()
            || params.codec != symphonia::core::codecs::CODEC_TYPE_NULL
    }) else {
        // A video-only container is valid: successful decode with zero PCM blocks.
        return Ok(());
    };
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &Default::default())
        .context("内置解码器不支持此音轨编码，请将音轨转为 AAC-LC 后重试")?;
    let tid = track.id;
    let mut samples = Vec::new();
    let mut emitted = false;
    while let Ok(packet) = input.next_packet() {
        if packet.track_id() != tid {
            continue;
        }
        let Ok(buf) = decoder.decode(&packet) else {
            continue;
        };
        let rate = buf.spec().rate;
        let channels = buf.spec().channels.count();
        ensure!(rate > 0 && channels > 0, "无效的音频参数");
        samples.clear();
        let mut pcm = SampleBuffer::<f32>::new(buf.capacity() as u64, *buf.spec());
        pcm.copy_interleaved_ref(buf);
        for frame in pcm.samples().chunks_exact(channels) {
            samples.extend([frame[0], frame[channels.min(2) - 1]])
        }
        if !samples.is_empty() {
            emit(&samples, rate)?;
            emitted = true;
        }
    }
    ensure!(emitted, "不能解码音频");
    Ok(())
}

#[cfg(test)]
#[test]
fn rejects_null_buffers_and_stops_on_callback_error() {
    unsafe extern "C" fn stop(ctx: *mut c_void, data: *const f32, len: usize, rate: u32) -> i32 {
        if !data.is_null() && len > 0 && len.is_multiple_of(2) && rate > 0 {
            unsafe {
                *ctx.cast::<u32>() += 1;
            }
        }
        1
    }
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .find(|p| p.join("examples/chimes.wav").is_file())
        .unwrap()
        .join("examples/chimes.wav")
        .to_string_lossy()
        .encode_utf16()
        .collect::<Vec<_>>();
    let mut calls = 0u32;
    let ctx = std::ptr::from_mut(&mut calls).cast();
    let mut error = [255; 8];
    let rc = unsafe {
        aa_audio_decode_v1(
            std::ptr::null(),
            1,
            Some(stop),
            ctx,
            error.as_mut_ptr(),
            error.len(),
        )
    };
    assert_eq!(rc, -1);
    let rc = unsafe {
        aa_audio_decode_v1(
            path.as_ptr(),
            path.len(),
            Some(stop),
            ctx,
            error.as_mut_ptr(),
            error.len(),
        )
    };
    assert_eq!(rc, 1);
    assert_eq!(calls, 1);
    assert_eq!(error[7], 0);
}

#[test]
fn video_tracks_use_builtin_audio_decoder() -> Result<()> {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .map(|base| base.join("app/src/audio/fixtures"))
        .find(|dir| dir.is_dir())
        .context("缺少音频测试素材")?;
    let mut peak = 0f32;
    decode(&fixtures.join("tone.mp4"), |pcm, rate| {
        assert_eq!(rate, 48000);
        for &sample in pcm {
            peak = peak.max(sample.abs());
        }
        Ok(())
    })?;
    assert!(peak > 0.05);
    decode(&fixtures.join("silent.mp4"), |_, _| {
        panic!("unexpected audio")
    })?;
    let err = decode(&fixtures.join("opus.webm"), |_, _| Ok(())).unwrap_err();
    assert!(err.to_string().contains("不支持"), "{err:#}");
    let mut samples = Vec::new();
    decode(&fixtures.join("ramp.mov"), |pcm, hz| {
        assert_eq!(hz, 8000);
        samples.extend_from_slice(pcm);
        Ok(())
    })?;
    assert!((samples[6400] - 0.4).abs() < 0.001);
    Ok(())
}
