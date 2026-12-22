//! Local video sprites and source audio. FFmpeg is a CLI dependency, not a linked library.
#[path = "postflight.rs"]
pub(crate) mod postflight;
use anyhow::{Context, Result, bail, ensure};
use image::RgbaImage;
use std::{
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::Duration,
};

const FPS: f64 = 30.;
const MAX_SECONDS: f64 = 24. * 3600.;
const MAX_INPUT_PIXELS: u64 = 32 * 1024 * 1024;
const MAX_EDGE: u32 = 4096;
const MAX_OUTPUT_PIXELS: f64 = 4096. * 2160.;
const LOG_LIMIT: usize = 64 * 1024;
const TIMEOUT: Duration = Duration::from_secs(8);

/// The poster is a thumbnail; `size` is the displayed source size (after rotation).
/// `has_alpha` is observed transparency in the decoded poster source frame. An
/// opaque first frame does not imply the rest of the clip is opaque.
#[derive(Debug)]
pub struct VideoInfo {
    pub size: [u32; 2],
    pub duration_ms: f64,
    pub poster: RgbaImage,
    pub has_alpha: bool,
}

#[derive(Clone, Copy)]
enum Format {
    Mov,
    Matroska,
}

fn format(path: &Path) -> Option<Format> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "mov" | "mp4" | "m4v" => Some(Format::Mov),
        "webm" | "mkv" => Some(Format::Matroska),
        _ => None,
    }
}

pub fn is_supported_path(path: &Path) -> bool {
    format(path).is_some()
}

pub fn probe(path: &Path) -> Result<VideoInfo> {
    let (clip, frame) = Clip::open(path)?;
    Ok(clip.poster(frame))
}

impl Clip {
    fn poster(&self, frame: RgbaImage) -> VideoInfo {
        let has_alpha = frame.pixels().any(|p| p[3] != 255);
        let poster = if frame.width().max(frame.height()) > 192 {
            image::DynamicImage::ImageRgba8(frame)
                .thumbnail(192, 192)
                .into_rgba8()
        } else {
            frame
        };
        VideoInfo {
            size: self.info.size,
            duration_ms: self.info.duration * 1000.,
            poster,
            has_alpha,
        }
    }
}

#[derive(Debug, PartialEq)]
struct Metadata {
    size: [u32; 2],
    duration: f64,
    stream: u32,
    decoder: Option<&'static str>,
}

fn seconds(s: &str) -> Option<f64> {
    let mut parts = s.trim().split(':');
    let h = parts.next()?.parse::<u32>().ok()?;
    let m = parts.next()?.parse::<u32>().ok()?;
    let s = parts.next()?.parse::<f64>().ok()?;
    let total = f64::from(h) * 3600. + f64::from(m) * 60. + s;
    (parts.next().is_none() && m < 60 && (0. ..60.).contains(&s) && total <= MAX_SECONDS)
        .then_some(total)
}

fn dimensions(s: &str) -> Option<[u32; 2]> {
    let (w, h) = s.split_once('x')?;
    Some([w.parse().ok()?, h.parse().ok()?])
}

// FFprobe is not shipped. Parse FFmpeg's input summary, not output/encoder
// stats. Ignore cover art, and associate alpha/rotation only with this stream.
fn metadata(log: &str) -> Result<Metadata> {
    let mut lines = log.lines();
    let duration = lines
        .find_map(|line| {
            let s = line.strip_prefix("  Duration: ")?.split(',').next()?;
            Some(seconds(s))
        })
        .flatten();
    let (stream, video) = lines
        .find_map(|line| {
            let (id, video) = line
                .trim_start()
                .strip_prefix("Stream #0:")?
                .split_once(": Video: ")?;
            if video.contains("(attached pic)") {
                return None;
            }
            let id = id.split(['[', '(']).next()?.parse().ok()?;
            Some((id, video))
        })
        .context("未发现可用的画面流")?;
    let mut size = video
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .find_map(dimensions)
        .context("无法读取视频尺寸")?;
    ensure!(
        size.iter().all(|&n| n > 0 && n <= 8192)
            && u64::from(size[0]) * u64::from(size[1]) <= MAX_INPUT_PIXELS,
        "视频尺寸超限 {}×{}",
        size[0],
        size[1]
    );
    let mut alpha = false;
    let mut stream_duration = None;
    for line in lines
        .map(str::trim_start)
        .take_while(|s| !s.starts_with("Stream #"))
    {
        if let Some((key, val)) = line.split_once(':') {
            match key.trim_end() {
                key if key.eq_ignore_ascii_case("alpha_mode") => alpha |= val.trim() == "1",
                "DURATION" => stream_duration = seconds(val),
                key if key.eq_ignore_ascii_case("displaymatrix")
                    || key.eq_ignore_ascii_case("display matrix") =>
                {
                    if let Some(rotation) = val
                        .trim()
                        .strip_prefix("rotation of ")
                        .and_then(|v| v.split_whitespace().next())
                        .and_then(|v| v.parse::<f64>().ok())
                        && (rotation.rem_euclid(180.) - 90.).abs() < 1.
                    {
                        size.swap(0, 1);
                    }
                }
                _ => {}
            }
        }
    }
    // The native VP8/VP9 decoders can produce opaque RGBA for marked WebM
    // alpha. Do not silently fall back to them for those streams.
    let decoder = if alpha {
        match video.split([' ', ',']).next() {
            Some("vp8") => Some("libvpx"),
            Some("vp9") => Some("libvpx-vp9"),
            _ => None,
        }
    } else {
        None
    };
    // The CLI rounds container duration to centiseconds (very short clips can
    // show 0.00). Treat those as a one-sample clip, provided decode succeeds.
    let duration = stream_duration
        .or(duration)
        .context("无法读取视频时长（最多 24 小时）")?;
    Ok(Metadata {
        size,
        duration: duration.max(1. / FPS),
        stream,
        decoder,
    })
}

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn command(exe: &Path, path: &Path, kind: Format, info: bool) -> Command {
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.stdin(Stdio::null()).stderr(Stdio::piped());
    cmd.args([
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        if info { "info" } else { "error" },
        "-protocol_whitelist",
        "file",
        "-probesize",
        "8388608",
        "-analyzeduration",
        "5000000",
        "-max_pixels",
        "33554432",
        "-threads",
        "2",
        "-f",
        match kind {
            Format::Mov => "mov",
            Format::Matroska => "matroska",
        },
    ]);
    if matches!(kind, Format::Mov) {
        cmd.args(["-enable_drefs", "0"]);
    }
    if info {
        cmd.arg("-i").arg(path).stdout(Stdio::null());
    }
    cmd
}

// Drain stderr even once the diagnostic cap is reached so FFmpeg never blocks
// on a full log pipe. Metadata is only the short input summary.
fn log_pipe(mut pipe: impl Read + Send + 'static) -> Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut log = Vec::new();
        let _ = pipe.by_ref().take(LOG_LIMIT as u64).read_to_end(&mut log);
        let _ = io::copy(&mut pipe, &mut io::sink());
        let _ = tx.send(log);
    });
    rx
}

/// Decode a bounded local source window without routing video through the audio DLL.
/// Keep stdout bounded even when the consumer cancels or stalls.
pub(crate) fn audio_window(
    exe: &Path,
    path: &Path,
    start_ms: f32,
    duration_ms: Option<f32>,
    consume: impl FnMut(&[f32], u32) -> Result<()>,
) -> Result<()> {
    audio_window_tempo(exe, path, start_ms, duration_ms, 1., consume)
}

fn tempo_filter(speed: f32) -> String {
    match speed {
        1. => String::new(),
        s if s < 0.5 => format!(",atempo=0.5,atempo={}", s * 2.),
        s if s > 2. => format!(",atempo=2,atempo={}", s / 2.),
        s => format!(",atempo={s}"),
    }
}

#[test]
fn tempo_stages_stay_in_quality_range() {
    assert_eq!(tempo_filter(1.), "");
    assert_eq!(tempo_filter(0.25), ",atempo=0.5,atempo=0.5");
    assert_eq!(tempo_filter(1.5), ",atempo=1.5");
    assert_eq!(tempo_filter(4.), ",atempo=2,atempo=2");
}

pub(super) fn audio_window_tempo(
    exe: &Path,
    path: &Path,
    start_ms: f32,
    duration_ms: Option<f32>,
    speed: f32,
    mut consume: impl FnMut(&[f32], u32) -> Result<()>,
) -> Result<()> {
    let kind = format(path).context("不支持的视频容器")?;
    let path = path.canonicalize()?;
    ensure!(path.is_file(), "视频素材不是普通文件");
    let mut cmd = command(exe, &path, kind, false);
    cmd.arg("-ss")
        .arg((f64::from(start_ms) / 1000.).to_string());
    // Bound the source before atempo so it cannot consume audio past the cut.
    if let Some(ms) = duration_ms.filter(|_| speed != 1.) {
        cmd.arg("-t").arg((f64::from(ms) / 1000.).to_string());
    }
    cmd.arg("-i").arg(&path);
    // Output -t is in timeline seconds, including the full slow-motion tail.
    if let Some(ms) = duration_ms {
        let seconds = f64::from(ms) / 1000. / f64::from(speed);
        cmd.arg("-t").arg(seconds.to_string());
    }
    cmd.args([
        "-map",
        "0:a:0",
        "-vn",
        "-af",
        // Match the audio DLL: duplicate mono at unity gain. Downmix surround before pan.
        &format!("aresample=48000:async=1:first_pts=0,aformat=channel_layouts=mono|stereo,pan=stereo|FL=FL+FC|FR=FR+FC{}", tempo_filter(speed)),
        "-ac",
        "2",
        "-c:a",
        "pcm_f32le",
        "-f",
        "f32le",
        "pipe:1",
    ]);
    let mut process = Process(cmd.stdout(Stdio::piped()).spawn()?);
    let log = log_pipe(process.0.stderr.take().unwrap());
    let mut pipe = process.0.stdout.take().unwrap();
    let (tx, rx) = mpsc::sync_channel(3);
    thread::spawn(move || {
        loop {
            let mut bytes = vec![0u8; 32768];
            let count = pipe.read(&mut bytes);
            if matches!(count, Ok(0)) {
                break;
            }
            let failed = count.is_err();
            if tx
                .send(count.map(|n| {
                    bytes.truncate(n);
                    bytes
                }))
                .is_err()
                || failed
            {
                break;
            }
        }
    });
    let mut pending = Vec::with_capacity(32776);
    let mut pcm = Vec::with_capacity(8192);
    loop {
        match rx.recv_timeout(TIMEOUT) {
            Ok(chunk) => pending.extend(chunk?),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(_) => bail!("读取视频原声超时"),
        }
        let end = pending.len() / 8 * 8;
        if end == 0 {
            continue;
        }
        pcm.clear();
        pcm.extend(
            pending[..end]
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes(b.try_into().unwrap())),
        );
        consume(&pcm, 48000)?;
        pending.drain(..end);
    }
    let bytes = log.recv_timeout(TIMEOUT).context("读取视频原声日志超时")?;
    let message = String::from_utf8_lossy(&bytes);
    let status = process.0.wait()?;
    if !status.success() && message.contains("matches no streams") {
        return Ok(());
    }
    ensure!(status.success(), "FFmpeg 原声解码失败：{message}");
    ensure!(pending.is_empty(), "视频原声采样不完整");
    Ok(())
}

pub(crate) struct Clip {
    exe: PathBuf,
    path: PathBuf,
    kind: Format,
    info: Metadata,
    decoded: [u32; 2],
}

impl Clip {
    pub(crate) fn open(path: &Path) -> Result<(Self, RgbaImage)> {
        Self::open_with(path, super::encoder::candidates())
    }

    fn open_with(
        path: &Path,
        exes: impl IntoIterator<Item = PathBuf>,
    ) -> Result<(Self, RgbaImage)> {
        let kind = format(path).context("视频素材仅支持 MP4、M4V、MOV、WebM 和 MKV")?;
        let path = path.canonicalize().context("无法打开视频素材")?;
        ensure!(path.is_file(), "视频素材不是普通文件");
        let mut failures = Vec::new();
        for exe in exes.into_iter().take(8) {
            match Self::open_at(&exe, &path, kind) {
                Ok(result) => return Ok(result),
                Err(e) => failures.push(format!("{}: {e:#}", exe.display())),
            }
        }
        bail!(
            "无法解码视频 {}。请将支持该格式的完整 FFmpeg 加入 PATH（透明 VP8/VP9 需要 libvpx）。{}",
            path.display(),
            failures.join("；")
        );
    }

    fn open_at(exe: &Path, path: &Path, kind: Format) -> Result<(Self, RgbaImage)> {
        let mut child = Process(command(exe, path, kind, true).spawn()?);
        let log = log_pipe(child.0.stderr.take().unwrap())
            .recv_timeout(TIMEOUT)
            .context("读取视频信息超时")?;
        drop(child); // running FFmpeg without an output is expected to exit nonzero
        let log = String::from_utf8_lossy(&log);
        let info = metadata(&log).with_context(|| {
            log.lines()
                .last()
                .unwrap_or("FFmpeg 未返回输入信息")
                .chars()
                .take(300)
                .collect::<String>()
        })?;
        let [w, h] = info.size.map(f64::from);
        let scale = 1.0f64
            .min(f64::from(MAX_EDGE) / w.max(h))
            .min((MAX_OUTPUT_PIXELS / (w * h)).sqrt());
        let decoded = [
            (w * scale).floor().max(1.) as u32,
            (h * scale).floor().max(1.) as u32,
        ];
        let clip = Self {
            exe: exe.into(),
            path: path.into(),
            kind,
            info,
            decoded,
        };
        let first = clip.start(0, Some(1))?.read(0)?;
        Ok((clip, first))
    }

    pub(crate) fn index(&self, time_ms: f64, repeat: bool) -> u64 {
        let time = if time_ms.is_finite() {
            time_ms.max(0.) / 1000.
        } else {
            0.
        };
        let time = if repeat {
            time % self.info.duration
        } else {
            time
        };
        // Timeline times travel through f32 before arriving here. Snap near a
        // 30 Hz boundary to avoid alternating samples at aligned project FPS.
        let ticks = time * FPS;
        let tick = if (ticks - ticks.round()).abs() < 0.0001 {
            ticks.round()
        } else {
            ticks.floor()
        };
        (tick as u64).min(self.last_index())
    }

    fn last_index(&self) -> u64 {
        (self.info.duration * FPS).ceil() as u64 - 1
    }

    pub(crate) fn frame_bytes(&self) -> usize {
        self.decoded[0] as usize * self.decoded[1] as usize * 4
    }

    pub(crate) fn stream(&self, index: u64) -> Result<Stream> {
        self.start(index, None)
    }

    fn start(&self, index: u64, frames: Option<u64>) -> Result<Stream> {
        let time = index as f64 / FPS;
        let mut cmd = command(&self.exe, &self.path, self.kind, false);
        // Seek to a preceding keyframe and keep original timestamps. Starting
        // the fps filter exactly on the requested grid gives sequential and
        // random access the same frame; do not discard preroll at the input.
        cmd.args(["-xerror", "-copyts", "-start_at_zero", "-noaccurate_seek"]);
        if index > 3 {
            cmd.args(["-ss", &format!("{:.9}", time - 3. / FPS)]);
        }
        if let Some(decoder) = self.info.decoder {
            cmd.args(["-c:v", decoder]);
        }
        let [w, h] = self.decoded;
        let filter = format!(
            "tpad=stop_mode=clone:stop_duration={:.6},fps={FPS}:start_time={time:.9}:round=up,scale={w}:{h}",
            self.info.duration + 1.
        );
        let frames = frames.unwrap_or_else(|| self.last_index() - index + 1);
        cmd.arg("-i")
            .arg(&self.path)
            .args([
                "-map",
                &format!("0:{}", self.info.stream),
                "-an",
                "-sn",
                "-dn",
                "-filter_threads",
                "1",
                "-vf",
                &filter,
                "-frames:v",
                &frames.to_string(),
                "-c:v",
                "rawvideo",
                "-threads",
                "1",
                "-pix_fmt",
                "rgba",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .stdout(Stdio::piped());
        let mut child = Process(cmd.spawn().context("无法启动视频解码")?);
        let log = log_pipe(child.0.stderr.take().unwrap());
        let mut stdout = child.0.stdout.take().unwrap();
        let (tx, rx) = mpsc::sync_channel(0);
        let len = self.frame_bytes();
        thread::spawn(move || {
            loop {
                // Zero queued frames; the reader can hold only one ahead of demand.
                let mut raw = vec![0; len];
                let result = stdout.read_exact(&mut raw).map(|()| raw);
                let done = result.is_err();
                if tx.send(result).is_err() || done {
                    break;
                }
            }
        });
        Ok(Stream {
            rx,
            child,
            log,
            next: index,
            w,
            h,
        })
    }
}

pub(crate) struct Stream {
    // Drop receiver before killing the child, releasing a blocked sender.
    rx: Receiver<io::Result<Vec<u8>>>,
    child: Process,
    log: Receiver<Vec<u8>>,
    next: u64,
    w: u32,
    h: u32,
}

impl Stream {
    pub(crate) fn can_read(&self, index: u64) -> bool {
        index >= self.next && index - self.next <= 8
    }

    pub(crate) fn read(&mut self, index: u64) -> Result<RgbaImage> {
        ensure!(self.can_read(index), "视频读取位置需要重新定位");
        let mut last = None;
        let deadline = std::time::Instant::now() + TIMEOUT;
        while self.next <= index {
            let raw = match self
                .rx
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
            {
                Ok(Ok(raw)) => raw,
                Ok(Err(e)) => {
                    let _ = self.child.0.kill();
                    let details: String = self
                        .log
                        .recv_timeout(Duration::from_millis(250))
                        .ok()
                        .iter()
                        .flat_map(|v| {
                            String::from_utf8_lossy(v)
                                .chars()
                                .take(500)
                                .collect::<Vec<_>>()
                        })
                        .collect();
                    bail!("视频画面解码失败：{e} {details}");
                }
                Err(e) => bail!("视频画面解码超时或解码器已退出：{e}"),
            };
            last = Some(raw);
            self.next += 1;
        }
        RgbaImage::from_raw(self.w, self.h, last.unwrap()).context("视频 RGBA 尺寸错误")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_summary_chooses_video_not_cover_and_reads_stream_metadata() -> Result<()> {
        let log = "
  Duration: 00:00:03.00, start: 0.000000, bitrate: 16 kb/s
  Stream #0:0: Video: mjpeg, yuv420p, 40x30 (attached pic)
  Stream #0:1[0x2](und): Video: vp9 (Profile 0), yuv420p(tv), 1920x1080 [SAR 1:1 DAR 16:9]
      alpha_mode      : 1
      DURATION        : 00:00:02.980000000
      displaymatrix: rotation of -90.00 degrees
  Stream #0:2: Audio: opus, 48000 Hz
      DURATION        : 00:00:03.000000000";
        assert_eq!(
            metadata(log)?,
            Metadata {
                size: [1080, 1920],
                duration: 2.98,
                stream: 1,
                decoder: Some("libvpx-vp9")
            }
        );
        assert_eq!(
            metadata(&log.replace("displaymatrix", "Display Matrix"))?,
            metadata(log)?
        );
        assert!(metadata(&log.replace("1920x1080", "16384x1080")).is_err());
        assert!(metadata(&log.replace("00:00:", "99:00:")).is_err());
        assert!(metadata("  Duration: N/A").is_err());
        assert!(is_supported_path(Path::new("A.MOV")));
        assert!(is_supported_path(Path::new("a.m4v")));
        assert!(is_supported_path(Path::new("a.mkv")));
        assert!(!is_supported_path(Path::new("a.gif")));
        Ok(())
    }

    #[test]
    #[ignore = "requires a complete FFmpeg (set AA_EXT05_FFMPEG to its executable)"]
    fn actual_alpha_and_seeking_with_ffmpeg() -> Result<()> {
        let exe = PathBuf::from(std::env::var_os("AA_EXT05_FFMPEG").context("AA_EXT05_FFMPEG")?);
        let dir = tempfile::tempdir()?;
        let cases: &[(&str, &[u8], bool)] = &[
            (
                "opaque.mp4",
                include_bytes!("video-fixtures/opaque.mp4"),
                false,
            ),
            (
                "alpha.mov",
                include_bytes!("video-fixtures/alpha.mov"),
                true,
            ),
            (
                "alpha.webm",
                include_bytes!("video-fixtures/alpha.webm"),
                true,
            ),
            (
                "alpha-vp8.webm",
                include_bytes!("video-fixtures/alpha-vp8.webm"),
                true,
            ),
            (
                "alpha.mkv",
                include_bytes!("video-fixtures/alpha.mkv"),
                true,
            ),
            (
                "opaque.m4v",
                include_bytes!("video-fixtures/opaque.mp4"),
                false,
            ),
            (
                "rotated.mp4",
                include_bytes!("video-fixtures/rotated.mp4"),
                false,
            ),
            ("vfr.mp4", include_bytes!("video-fixtures/vfr.mp4"), false),
            ("tail.mp4", include_bytes!("video-fixtures/tail.mp4"), false),
        ];
        for &(name, bytes, transparent) in cases {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes)?;
            // Optionally try the repository's export-only FFmpeg first, exactly
            // as an installed application with an external fallback would.
            let mut exes: Vec<PathBuf> = std::env::var_os("AA_EXT05_BUNDLED")
                .into_iter()
                .map(Into::into)
                .collect();
            exes.push(exe.clone());
            let (clip, first) = Clip::open_with(&path, exes)?;
            let size = if name == "rotated.mp4" {
                [16, 32]
            } else {
                [32, 16]
            };
            let poster = clip.poster(first.clone());
            assert_eq!(poster.size, size);
            assert_eq!(poster.poster.dimensions(), (size[0], size[1]));
            assert_eq!(first.dimensions(), poster.poster.dimensions());
            assert_eq!(poster.has_alpha, transparent, "{name}");
            assert!(poster.duration_ms > 1000.);
            let check = |frame: &RgbaImage| {
                if transparent {
                    assert!(
                        frame.get_pixel(4, 8)[3] < 5,
                        "{name} transparent alpha: {}",
                        frame.get_pixel(4, 8)[3]
                    );
                    assert!(
                        (120..=134).contains(&frame.get_pixel(14, 8)[3]),
                        "{name} partial alpha: {}",
                        frame.get_pixel(14, 8)[3]
                    );
                    assert!(frame.get_pixel(26, 8)[3] > 250, "{name}");
                } else {
                    assert!(frame.pixels().all(|p| p[3] == 255), "{name}");
                }
            };
            check(&first);
            assert_eq!(clip.index(clip.info.duration * 1000. + 1., true), 0);
            assert_eq!(clip.index(f64::MAX, false), clip.last_index());
            let mut stream = clip.stream(0)?;
            let mut reference = Vec::new();
            for i in 0..=clip.last_index() {
                reference.push(
                    stream
                        .read(i)
                        .with_context(|| format!("{name}, sequential index {i}"))?,
                );
            }
            assert_eq!(reference[0], first);
            assert_ne!(reference[0], reference[reference.len() / 3], "{name}");
            for i in [clip.last_index(), 18, 3, 31, 8] {
                let frame = clip
                    .stream(i)?
                    .read(i)
                    .with_context(|| format!("{name}, seek {i}"))?;
                assert!(
                    frame == reference[i as usize],
                    "{name}, seek {i}, alpha {} vs {}",
                    frame.get_pixel(4, 8)[3],
                    reference[i as usize].get_pixel(4, 8)[3]
                );
                check(&frame);
            }
        }
        let broken = dir.path().join("broken.mov");
        std::fs::write(&broken, b"not a video")?;
        assert!(Clip::open_with(&broken, [exe]).is_err());
        Ok(())
    }
}
