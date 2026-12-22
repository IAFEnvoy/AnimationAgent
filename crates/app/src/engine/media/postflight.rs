//! Offline diagnostic, not a pass/fail gate: fades and pauses can be intentional.
use super::*;
#[derive(Default)]
struct Span {
    at: usize,
    run: usize,
    longest: usize,
    start: usize,
}
impl Span {
    fn tick(&mut self, matches: bool) {
        self.at += 1;
        self.run = if matches { self.run + 1 } else { 0 };
        if self.run > self.longest {
            self.longest = self.run;
            self.start = self.at - self.run;
        }
    }
    fn summary(&self, rate: f64) -> String {
        format!(
            "{:.2} 秒（起点 {:.2} 秒）",
            self.longest as f64 / rate,
            self.start as f64 / rate
        )
    }
}

pub(crate) fn scan(path: &Path, cancelled: impl Fn() -> bool) -> Result<String> {
    let exe = crate::media::video_audio_executable()?;
    let kind = format(path).context("不支持的文件类型")?;
    let path = path.canonicalize()?;
    ensure!(path.is_file(), "请选择视频文件");
    let mut cmd = command(&exe, &path, kind, false);
    cmd.arg("-i").arg(&path).args([
        "-an",
        "-vf",
        "fps=5:round=up,scale=32:18",
        "-pix_fmt",
        "rgba",
        "-c:v",
        "rawvideo",
        "-f",
        "rawvideo",
        "pipe:1",
    ]);
    let mut child = Process(cmd.stdout(Stdio::piped()).spawn()?);
    let log = log_pipe(child.0.stderr.take().unwrap());
    let mut pipe = child.0.stdout.take().unwrap();
    let (tx, rx) = mpsc::sync_channel(8);
    let reader = thread::spawn(move || -> io::Result<()> {
        let mut buf = [0u8; 32 * 18 * 4];
        while pipe.read(&mut buf[..1])? == 1 {
            pipe.read_exact(&mut buf[1..])?;
            let dark = buf
                .chunks_exact(4)
                .filter(|p| p[..3].iter().all(|&v| v <= 14))
                .count();
            if tx.send(dark * 100 >= 32 * 18 * 98).is_err() {
                break;
            }
        }
        Ok(())
    });
    let mut black = Span::default();
    loop {
        ensure!(!cancelled(), "已取消");
        match rx.recv_timeout(TIMEOUT) {
            Ok(dark) => black.tick(dark),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(_) => bail!("画面检查超时"),
        }
    }
    reader
        .join()
        .map_err(|_| anyhow::anyhow!("画面采样中断"))??;
    let log = log.recv_timeout(TIMEOUT)?;
    ensure!(
        child.0.wait()?.success() && black.at > 0,
        "无法读取画面：{}",
        String::from_utf8_lossy(&log)
    );
    let mut quiet = Span::default();
    let mut peak = 0f32;
    let mut rate = 48000;
    audio_window(&exe, &path, 0., None, |samples, hz| {
        ensure!(!cancelled(), "已取消");
        rate = hz;
        for frame in samples.chunks_exact(2) {
            let amp = frame[0].abs().max(frame[1].abs());
            peak = peak.max(amp);
            quiet.tick(amp < 0.001);
        }
        Ok(())
    })?;
    let audio = if quiet.at == 0 {
        "无音轨或音轨为空".into()
    } else {
        format!(
            "最长近静音：{}\n采样峰值：{:.1}% · {}",
            quiet.summary(rate.into()),
            peak * 100.,
            if peak >= 1. {
                "可能削波，请试听"
            } else {
                "未达满幅"
            }
        )
    };
    Ok(format!(
        "{}\n最长近黑画面：{}\n{audio}\n画面每秒采样 5 次；淡出、停顿也可能被计入。",
        path.file_name().unwrap_or_default().to_string_lossy(),
        black.summary(5.)
    ))
}
#[test]
fn longest_includes_tail() {
    let mut s = Span::default();
    for b in [true, false, true, true] {
        s.tick(b)
    }
    assert_eq!((s.start, s.longest), (2, 2));
}
#[test]
#[ignore = "requires bundled FFmpeg"]
fn scan_muxed_tone() -> Result<()> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/audio/fixtures/tone.mp4");
    let report = scan(&path, || false)?;
    assert!(report.contains("采样峰值"), "{report}");
    Ok(())
}
