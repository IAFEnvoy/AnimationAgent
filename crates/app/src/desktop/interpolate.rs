//! AI10: deterministic, model-free interpolation of progressive video.
use anyhow::{Context, Result, ensure};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
};

mod panel;
mod project;
pub(super) mod rife;
pub(super) use panel::review_ai;
mod timing;
use timing::Rate;
pub(super) fn show(
    ui: &mut egui::Ui,
    doc: &mut crate::document::Document,
    models: &mut super::models::Center,
) {
    panel::show(ui, doc, models);
}
#[derive(Default)]
struct Job {
    cancel: AtomicBool,
    frames: AtomicU64,
}
trait Pipeline {
    fn cancelled(&self) -> bool;
    fn advance(&self);
    fn synthesize(&self, a: &[u8], b: &[u8], out: &mut [u8], phase: u64, span: u64) -> Result<()>;
}
impl Pipeline for Job {
    fn cancelled(&self) -> bool {
        self.cancel.load(Relaxed)
    }
    fn advance(&self) {
        self.frames.fetch_add(1, Relaxed);
    }
    fn synthesize(&self, a: &[u8], b: &[u8], out: &mut [u8], phase: u64, span: u64) -> Result<()> {
        blend(a, b, out, phase, span);
        Ok(())
    }
}
fn is_cut(a: &[u8], b: &[u8], threshold: u8) -> bool {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| u64::from(x.abs_diff(y)))
        .sum::<u64>()
        * 100
        >= a.len() as u64 * 255 * u64::from(threshold)
}
fn blend(a: &[u8], b: &[u8], mixed: &mut [u8], phase: u64, span: u64) {
    for ((v, &x), &y) in mixed.iter_mut().zip(a).zip(b) {
        *v = ((u64::from(x) * (span - phase) + u64::from(y) * phase + span / 2) / span) as u8;
    }
}
fn read_frame(input: &mut impl Read, buf: &mut [u8]) -> Result<bool> {
    if input.read(&mut buf[..1])? == 0 {
        return Ok(false);
    }
    input.read_exact(&mut buf[1..]).context("视频帧不完整")?;
    Ok(true)
}

fn interpolate(
    mut input: impl Read,
    mut output: impl Write,
    bytes: usize,
    rate: Rate,
    threshold: u8,
    job: &impl Pipeline,
) -> Result<u64> {
    let mut a = vec![0; bytes];
    let mut b = vec![0; bytes];
    let mut mixed = vec![0; bytes];
    let mut cuts = 0;
    let (step, span) = rate.ticks();
    // Residual time to next output sample, carried between source frames.
    let mut phase = 0;
    ensure!(
        read_frame(&mut input, &mut a)?,
        "没有可解码的画面，请检查源帧率"
    );
    loop {
        let next = read_frame(&mut input, &mut b)?;
        let cut = next && is_cut(&a, &b, threshold);
        if cut {
            cuts += 1;
        }
        // Round the final duration to the nearest target frame (half up).
        while phase < span && (next || 2 * (span - phase) >= step) {
            ensure!(!job.cancelled(), "已取消");
            if phase == 0 || cut || !next {
                output.write_all(&a)?;
            } else {
                job.synthesize(&a, &b, &mut mixed, phase, span)?;
                output.write_all(&mixed)?;
            }
            phase += step;
            job.advance();
        }
        if !next {
            return Ok(cuts);
        }
        phase -= span;
        std::mem::swap(&mut a, &mut b);
    }
}

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn command(exe: &Path, log: &std::fs::File) -> Result<Command> {
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.args(["-nostdin", "-hide_banner", "-v", "error", "-xerror"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log.try_clone()?);
    Ok(cmd)
}
fn source(cmd: &mut Command, path: &Path) {
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    cmd.args([
        "-protocol_whitelist",
        "file",
        "-max_pixels",
        "33554432",
        "-f",
    ]);
    if matches!(ext.as_str(), "mkv" | "webm") {
        cmd.arg("matroska");
    } else {
        cmd.args(["mov", "-enable_drefs", "0"]);
    }
    cmd.arg("-i").arg(path);
}
fn export(src: &Path, dst: &Path, rate: Rate, threshold: u8, job: &impl Pipeline) -> Result<u64> {
    let info = crate::media::video::probe(src)?;
    let [w, h] = info.size;
    ensure!(w % 2 == 0 && h % 2 == 0, "H.264 需偶数宽高，当前 {w}×{h}");
    let exe = crate::media::video_audio_executable()?;
    let tmp = tempfile::NamedTempFile::new_in(dst.parent().context("无输出目录")?)?;
    let mut log = tempfile::tempfile()?;
    let mut decode = command(&exe, &log)?;
    source(&mut decode, src);
    decode
        .args([
            "-map",
            "0:V:0",
            "-vf",
            &format!(
                "fps={}/{}:start_time=0,scale={w}:{h}",
                rate.src.0, rate.src.1
            ),
            "-pix_fmt",
            "rgb24",
            "-c:v",
            "rawvideo",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdout(Stdio::piped());
    let mut encode = command(&exe, &log)?;
    encode.args([
        "-f",
        "rawvideo",
        "-pixel_format",
        "rgb24",
        "-video_size",
        &format!("{w}x{h}"),
        "-framerate",
        &format!("{}/{}", rate.dst.0, rate.dst.1),
        "-i",
        "pipe:0",
    ]);
    source(&mut encode, src);
    encode
        .args([
            "-map", "0:v:0", "-map", "1:a?", "-c:a", "aac", "-c:v", "libx264", "-pix_fmt",
            "yuv420p", "-crf", "17", "-f", "mp4", "-y",
        ])
        .arg(tmp.path())
        .stdin(Stdio::piped());
    let mut reader = Process(decode.spawn()?);
    let mut writer = Process(encode.spawn()?);
    let result = interpolate(
        reader.0.stdout.take().unwrap(),
        writer.0.stdin.take().unwrap(),
        w as usize * h as usize * 3,
        rate,
        threshold,
        job,
    );
    if job.cancelled() {
        anyhow::bail!("已取消");
    }
    if let Err(err) = result.as_ref() {
        if !err.is::<std::io::Error>() {
            return result;
        }
        let _ = reader.0.kill();
    }
    let decoded = reader.0.wait()?;
    let encoded = writer.0.wait()?;
    if !decoded.success() || !encoded.success() {
        use std::io::Seek;
        log.rewind()?;
        let mut buf = Vec::new();
        log.take(2048).read_to_end(&mut buf)?;
        anyhow::bail!(
            "FFmpeg 解码 {decoded} / 编码 {encoded}：{}",
            String::from_utf8_lossy(&buf)
        );
    }
    let cuts = result?;
    ensure!(!job.cancelled(), "已取消");
    tmp.persist_noclobber(dst)
        .context("无法保存，请确认文件名未被占用")?;
    Ok(cuts)
}

#[cfg(test)]
mod tests;
