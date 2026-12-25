use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Rate {
    pub src: (u32, u32),
    pub dst: (u32, u32),
}

fn fraction(text: &str) -> Result<(u32, u32)> {
    let text = text.trim();
    let (n, d) = if let Some((whole, tail)) = text.split_once('.') {
        ensure!(
            !tail.is_empty() && tail.len() <= 5 && tail.bytes().all(|x| x.is_ascii_digit()),
            "小数最多五位"
        );
        (
            format!("{whole}{tail}").parse::<u32>()?,
            10u32.pow(tail.len() as u32),
        )
    } else {
        let (n, d) = text.split_once('/').unwrap_or((text, "1"));
        (n.parse::<u32>()?, d.parse::<u32>()?)
    };
    ensure!(
        (1..=100_000).contains(&d) && n >= d && n <= 240 * d,
        "帧率应为 1–240 fps"
    );
    Ok((n, d))
}
impl Rate {
    pub fn parse(text: &str, factor: u32) -> Result<Self> {
        let src = fraction(text)?;
        ensure!(
            (2..=4).contains(&factor) && src.0 * factor <= 240 * src.1,
            "目标帧率超限"
        );
        Ok(Self {
            src,
            dst: (src.0 * factor, src.1),
        })
    }
    pub fn target(text: &str, target: &str) -> Result<Self> {
        let rate = Self {
            src: fraction(text)?,
            dst: fraction(target)?,
        };
        let (step, span) = rate.ticks();
        ensure!(step < span, "目标帧率必须高于源帧率");
        Ok(rate)
    }
    pub fn ticks(self) -> (u64, u64) {
        let step = u64::from(self.src.0) * u64::from(self.dst.1);
        let span = u64::from(self.dst.0) * u64::from(self.src.1);
        let (mut a, mut b) = (step, span);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        (step / a, span / a)
    }
    pub fn fps(self) -> f64 {
        self.dst.0 as f64 / self.dst.1 as f64
    }
}

// The packaged FFmpeg has no ffprobe. Use the first non-cover video summary,
// not tbr (which can be the codec time base instead of the presentation rate).
pub(super) fn summary(log: &str) -> Option<String> {
    let line = log.lines().find(|s| {
        s.trim_start().starts_with("Stream #0:")
            && s.contains(": Video: ")
            && !s.contains("(attached pic)")
    })?;
    let fps = line
        .split(',')
        .find_map(|x| x.trim().strip_suffix(" fps"))?;
    fraction(fps).ok()?;
    Some(
        match fps {
            "23.98" | "23.976" => "24000/1001",
            "29.97" => "30000/1001",
            "59.94" => "60000/1001",
            "119.88" => "120000/1001",
            x => x,
        }
        .to_owned(),
    )
}

pub(super) fn detect(path: &Path) -> Result<String> {
    let log = tempfile::tempfile()?;
    let mut cmd = command(&crate::media::video_audio_executable()?, &log)?;
    cmd.args(["-v", "info"]).stderr(Stdio::piped());
    source(&mut cmd, path);
    // No output requested: FFmpeg intentionally exits non-zero after probing.
    let data = cmd.output()?;
    summary(&String::from_utf8_lossy(&data.stderr)).context("无法识别源帧率，请手动填写")
}
