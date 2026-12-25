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
    fn prepare_pair(&self, _a: &[u8], _b: &[u8]) -> Result<()> {
        Ok(())
    }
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
const CUT_GRID: usize = 32;

fn scene_sample(frame: &[u8], [w, h]: [usize; 2], sample: &mut Vec<[u8; 3]>) {
    let (cols, rows) = (w.min(CUT_GRID), h.min(CUT_GRID));
    sample.clear();
    for y in 0..rows {
        let row = ((2 * y + 1) * h / (2 * rows)) * w * 3;
        for x in 0..cols {
            let i = row + ((2 * x + 1) * w / (2 * cols)) * 3;
            sample.push([frame[i], frame[i + 1], frame[i + 2]]);
        }
    }
}

fn rgb_delta(a: [u8; 3], b: [u8; 3]) -> u32 {
    a.into_iter()
        .zip(b)
        .map(|(x, y)| u32::from(x.abs_diff(y)))
        .sum()
}

fn is_cut(a: &[[u8; 3]], b: &[[u8; 3]], cols: usize, threshold: u8) -> bool {
    let limit = 3 * 255 * u32::from(threshold);
    let broad_limit = limit - limit * (100 - u32::from(threshold)) * 3 / 400;
    let mut sum = 0;
    let mut changed = 0;
    for (&x, &y) in a.iter().zip(b) {
        let d = rgb_delta(x, y) * 100;
        sum += d;
        changed += u32::from(d >= broad_limit);
    }
    let count = a.len() as u32;
    // A low-amplitude change over nearly the whole image can be a cut;
    // a large difference confined to a moving foreground usually is not.
    if changed * 2 < count || (sum < count * limit && changed * 5 < count * 4) {
        return false;
    }
    let rows = a.len() / cols;
    // A good match after a small global displacement is evidence of camera motion.
    for (dx, dy) in [(1, 0), (0, 1), (1, 1), (1, -1), (2, 0), (0, 2)] {
        if cols <= 4 || rows <= 4 {
            break;
        }
        for (x, y) in [(dx, dy), (-dx, -dy)] {
            let mut shifted = 0;
            let mut overlap = 0;
            for row in 0..rows {
                let Some(other_row) = row.checked_add_signed(y).filter(|&i| i < rows) else {
                    continue;
                };
                for col in 0..cols {
                    let Some(other_col) = col.checked_add_signed(x).filter(|&i| i < cols) else {
                        continue;
                    };
                    shifted += rgb_delta(a[row * cols + col], b[other_row * cols + other_col]);
                    overlap += 1;
                }
            }
            if shifted * 500 < overlap * limit
                && u64::from(shifted) * 200 * u64::from(count) < u64::from(sum) * u64::from(overlap)
            {
                return false;
            }
        }
    }
    true
}
fn blend(a: &[u8], b: &[u8], mixed: &mut [u8], phase: u64, span: u64) {
    fn common<const SPAN: u16>(a: &[u8], b: &[u8], out: &mut [u8], phase: u16) {
        for ((v, &x), &y) in out.iter_mut().zip(a).zip(b) {
            *v = ((u16::from(x) * (SPAN - phase) + u16::from(y) * phase + SPAN / 2) / SPAN) as u8;
        }
    }
    match span {
        2 => return common::<2>(a, b, mixed, phase as u16),
        3 => return common::<3>(a, b, mixed, phase as u16),
        4 => return common::<4>(a, b, mixed, phase as u16),
        _ => {}
    }
    for ((v, &x), &y) in mixed.iter_mut().zip(a).zip(b) {
        *v = ((u64::from(x) * (span - phase) + u64::from(y) * phase + span / 2) / span) as u8;
    }
}
fn read_frame(input: &mut impl Read, buf: &mut [u8]) -> Result<bool> {
    loop {
        match input.read(buf) {
            Ok(0) => return Ok(false),
            Ok(n) => {
                input.read_exact(&mut buf[n..]).context("视频帧不完整")?;
                break;
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err.into()),
        }
    }
    Ok(true)
}

fn interpolate(
    mut input: impl Read,
    mut output: impl Write,
    size @ [w, h]: [usize; 2],
    rate: Rate,
    threshold: u8,
    job: &impl Pipeline,
) -> Result<u64> {
    let bytes = w * h * 3;
    let mut a = vec![0; bytes];
    let mut b = vec![0; bytes];
    let mut mixed = vec![0; bytes];
    let mut cuts = 0;
    let mut sample_a = Vec::new();
    let mut sample_b = Vec::new();
    let (step, span) = rate.ticks();
    // Residual time to next output sample, carried between source frames.
    let mut phase = 0;
    ensure!(!job.cancelled(), "已取消");
    ensure!(
        read_frame(&mut input, &mut a)?,
        "没有可解码的画面，请检查源帧率"
    );
    scene_sample(&a, size, &mut sample_a);
    loop {
        ensure!(!job.cancelled(), "已取消");
        let next = read_frame(&mut input, &mut b)?;
        if next {
            scene_sample(&b, size, &mut sample_b);
        }
        let cut = next && is_cut(&sample_a, &sample_b, w.min(CUT_GRID), threshold);
        if cut {
            cuts += 1;
        }
        // Round the final duration to the nearest target frame (half up).
        let hold = !next || cut || (sample_a == sample_b && a == b);
        let mut prepared = false;
        while phase < span && (next || 2 * (span - phase) >= step) {
            ensure!(!job.cancelled(), "已取消");
            if phase == 0 || hold {
                output.write_all(&a)?;
            } else {
                if !prepared {
                    job.prepare_pair(&a, &b)?;
                    prepared = true;
                }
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
        std::mem::swap(&mut sample_a, &mut sample_b);
    }
}

struct Process(Child);
impl Process {
    fn wait_for_export(&mut self, job: &impl Pipeline) -> Result<std::process::ExitStatus> {
        loop {
            ensure!(!job.cancelled(), "已取消");
            if let Some(status) = self.0.try_wait()? {
                return Ok(status);
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}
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
    let size = crate::media::video::probe(src)?.size;
    export_with_size(src, dst, size, rate, threshold, job)
}

fn export_with_size(
    src: &Path,
    dst: &Path,
    [w, h]: [u32; 2],
    rate: Rate,
    threshold: u8,
    job: &impl Pipeline,
) -> Result<u64> {
    ensure!(!job.cancelled(), "已取消");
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
        [w as usize, h as usize],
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
    let decoded = reader.wait_for_export(job)?;
    let encoded = writer.wait_for_export(job)?;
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
