use super::*;
use std::time::{Duration, Instant};
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Encoder {
    #[default]
    Auto,
    Nvenc,
    Qsv,
    Amf,
    Cpu,
    ProRes,
    Hevc,
}
impl Encoder {
    pub const ALL: [Self; 5] = [Self::Auto, Self::Nvenc, Self::Qsv, Self::Amf, Self::Cpu];
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "自动选择",
            Self::Cpu => "CPU · x264",
            Self::ProRes => "ProRes 422 HQ",
            Self::Hevc => "H.265 Main 10",
            Self::Nvenc => "NVIDIA NVENC",
            Self::Qsv => "Intel Quick Sync",
            Self::Amf => "AMD AMF",
        }
    }
    pub fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "auto" => Self::Auto,
            "cpu" | "libx264" => Self::Cpu,
            "nvenc" | "h264_nvenc" => Self::Nvenc,
            "qsv" | "h264_qsv" => Self::Qsv,
            "amf" | "h264_amf" => Self::Amf,
            _ => bail!("编码器请选择 auto、cpu、nvenc、qsv 或 amf"),
        })
    }
    pub(super) fn configure(self, cmd: &mut Command, rate: u32, speed: Speed, quality: Quality) {
        if self == Self::ProRes {
            cmd.args([
                "-c:v",
                "prores_ks",
                "-profile:v",
                "3",
                "-pix_fmt",
                "yuv422p10le",
            ]);
            return;
        }
        if self == Self::Hevc {
            cmd.args([
                "-c:v",
                "libx265",
                "-preset",
                ["veryfast", "medium", "slow"][speed as usize],
                "-pix_fmt",
                "yuv420p10le",
                "-tag:v",
                "hvc1",
                "-b:v",
                &format!("{rate}k"),
            ]);
            return;
        }
        let (codec, flag, values, pix) = match self {
            Self::Cpu => (
                "libx264",
                "-preset",
                ["veryfast", "medium", "slow"],
                "yuv420p",
            ),
            Self::Qsv => (
                "h264_qsv",
                "-preset",
                ["veryfast", "medium", "slow"],
                "nv12",
            ),
            Self::Nvenc => ("h264_nvenc", "-preset", ["p2", "p4", "p6"], "nv12"),
            Self::Amf => (
                "h264_amf",
                "-quality",
                ["speed", "balanced", "quality"],
                "nv12",
            ),
            Self::Auto | Self::Hevc | Self::ProRes => unreachable!(),
        };
        cmd.args(["-c:v", codec, flag, values[speed as usize], "-pix_fmt", pix]);
        if let Quality::Cq(q) = quality {
            let q = q.to_string();
            match self {
                Self::Cpu => cmd.args(["-crf", &q]),
                Self::Qsv => cmd.args(["-global_quality", &q]),
                Self::Nvenc => cmd.args(["-rc", "vbr", "-cq", &q, "-b:v", "0"]),
                Self::Amf => cmd.args(["-rc", "cqp", "-qp_i", &q, "-qp_p", &q, "-qp_b", &q]),
                Self::Auto | Self::Hevc | Self::ProRes => unreachable!(),
            };
        } else {
            cmd.args(["-b:v", &format!("{rate}k")]);
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Speed {
    Fast,
    Balanced,
    Slow,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Quality {
    Compact,
    Standard,
    High,
    Ultra,
    Custom(u32),
    Cq(u8),
}
impl Quality {
    pub fn rate(self, (w, h, fps): (u32, u32, f32)) -> u32 {
        let factor = match self {
            Self::Compact => 0.5,
            Self::Standard | Self::Cq(_) => 1.,
            Self::High => 1.5,
            Self::Ultra => 2.,
            Self::Custom(k) => return k,
        };
        let base = (w as f64 * h as f64 * fps as f64 * 0.00014).clamp(2000., 80000.);
        (base * factor / 100.).round() as u32 * 100
    }
}
#[derive(Clone, Copy)]
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub format: (u32, u32, f32),
    pub quality: Quality,
    pub audio: u32,
}
impl Preset {
    const fn new(
        id: &'static str,
        name: &'static str,
        w: u32,
        h: u32,
        fps: f32,
        quality: Quality,
        audio: u32,
    ) -> Self {
        Self {
            id,
            name,
            format: (w, h, fps),
            quality,
            audio,
        }
    }
    pub const ALL: &'static [Self] = &[
        Self::new(
            "prores422hq",
            "ProRes 422 HQ · MOV",
            1920,
            1080,
            30.,
            Quality::Standard,
            192,
        ),
        Self::new(
            "h265_10bit",
            "H.265 10bit · MP4",
            1920,
            1080,
            30.,
            Quality::Custom(12000),
            192,
        ),
        Self::new(
            "1080p",
            "标准 1080p · CQ26",
            1920,
            1080,
            30.,
            Quality::Cq(26),
            128,
        ),
        Self::new(
            "720p",
            "标准 720p",
            1280,
            720,
            30.,
            Quality::Custom(3000),
            192,
        ),
        Self::new(
            "480p",
            "标准 480p",
            854,
            480,
            24.,
            Quality::Custom(1500),
            128,
        ),
        Self::new(
            "master_cq18",
            "高质量母版 · CQ18",
            1920,
            1080,
            30.,
            Quality::Cq(18),
            192,
        ),
        Self::new(
            "web_cq26",
            "网页 / 社媒 · CQ26",
            1920,
            1080,
            30.,
            Quality::Cq(26),
            128,
        ),
        Self::new(
            "web_cq30",
            "审片预览 · CQ30",
            1920,
            1080,
            30.,
            Quality::Cq(30),
            96,
        ),
        Self::new(
            "bilibili",
            "B 站 1080p30",
            1920,
            1080,
            30.,
            Quality::Custom(6000),
            320,
        ),
        Self::new(
            "bilibili_60",
            "B 站 1080p60",
            1920,
            1080,
            60.,
            Quality::Custom(6000),
            320,
        ),
        Self::new(
            "bilibili_4k",
            "B 站 4K60",
            3840,
            2160,
            60.,
            Quality::Custom(20000),
            320,
        ),
        Self::new(
            "youtube",
            "YouTube 1080p30",
            1920,
            1080,
            30.,
            Quality::Custom(8000),
            192,
        ),
        Self::new(
            "youtube_4k",
            "YouTube 4K30",
            3840,
            2160,
            30.,
            Quality::Custom(12000),
            192,
        ),
        Self::new(
            "tiktok",
            "抖音 / 快手 · 竖屏",
            1080,
            1920,
            30.,
            Quality::Custom(4000),
            192,
        ),
        Self::new(
            "douyin",
            "抖音 / TikTok · 竖屏",
            1080,
            1920,
            30.,
            Quality::Custom(5000),
            192,
        ),
        Self::new(
            "weibo",
            "微博 · 竖屏",
            720,
            1280,
            24.,
            Quality::Custom(3000),
            192,
        ),
        Self::new(
            "wechat_channels",
            "微信视频号 · 竖屏",
            1080,
            1920,
            30.,
            Quality::Custom(4000),
            192,
        ),
        Self::new(
            "xiaohongshu",
            "小红书 · 3:4",
            1080,
            1440,
            30.,
            Quality::Custom(5000),
            192,
        ),
    ];
}
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Fit {
    #[default]
    Pad,
    Crop,
    Blur,
}
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Settings {
    pub fit: Fit,
    #[serde(skip)]
    pub preset: Option<&'static Preset>,
    pub choice: Encoder,
    #[serde(skip)]
    pub detected: Option<Encoder>,
    pub quality: Quality,
    pub speed: Speed,
    pub audio: u32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            fit: Fit::Pad,
            preset: None,
            choice: Encoder::Auto,
            detected: None,
            quality: Quality::Standard,
            speed: Speed::Balanced,
            audio: 192,
        }
    }
}
impl Settings {
    pub fn encoder(self) -> Encoder {
        match self.preset.map(|p| p.id) {
            Some("prores422hq") => Encoder::ProRes,
            Some("h265_10bit") => Encoder::Hevc,
            _ => self.choice,
        }
    }
    pub fn extension(self) -> &'static str {
        if self.encoder() == Encoder::ProRes {
            "mov"
        } else {
            "mp4"
        }
    }
    pub fn apply(&mut self, p: Option<&'static Preset>) {
        self.preset = p;
        self.quality = p.map_or(Quality::Standard, |v| v.quality);
        self.audio = p.map_or(192, |v| v.audio);
    }
    pub const AUDIO: [u32; 5] = [96, 128, 192, 256, 320];
    pub fn parse(args: &[String]) -> Result<Self> {
        ensure!(args.len() <= 4, "导出参数过多");
        let mut cfg = Self::default();
        if let Some(v) = args.first() {
            cfg.choice = Encoder::parse(v)?;
        }
        if let Some(v) = args.get(1) {
            if let Some(p) = Preset::ALL.iter().find(|p| p.id == v) {
                cfg.apply(Some(p));
            } else {
                cfg.quality = match v.as_str() {
                    "compact" => Quality::Compact,
                    "standard" => Quality::Standard,
                    "high" => Quality::High,
                    "ultra" => Quality::Ultra,
                    _ => {
                        let k = v.parse::<u32>().context("请输入画质等级或视频码率 kbps")?;
                        ensure!((100..=160000).contains(&k), "视频码率范围 100–160000 kbps");
                        Quality::Custom(k)
                    }
                };
            }
        }
        if let Some(v) = args.get(2) {
            cfg.speed = match v.as_str() {
                "fast" => Speed::Fast,
                "balanced" => Speed::Balanced,
                "slow" => Speed::Slow,
                _ => bail!("请选择 fast、balanced 或 slow"),
            };
        }
        if let Some(v) = args.get(3) {
            cfg.audio = v.parse()?;
            ensure!(
                Self::AUDIO.contains(&cfg.audio),
                "音频码率请选择 96、128、192、256 或 320 kbps"
            );
        }
        Ok(cfg)
    }
    pub fn mib(self, fmt: (u32, u32, f32), ms: f32) -> f64 {
        (self.quality.rate(fmt) + self.audio) as f64 * ms as f64 / 8. / 1048576.
    }
}
// Import can try the next executable when the first lacks video decoding.
pub(super) fn candidates() -> impl Iterator<Item = std::path::PathBuf> {
    let name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    let bundled = std::env::current_exe()
        .ok()
        .map(|p| p.with_file_name("tools").join(name));
    let path = std::env::var_os("PATH");
    bundled
        .into_iter()
        .chain(
            path.into_iter()
                .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
                .filter(|dir| dir.is_absolute())
                .map(move |dir| dir.join(name)),
        )
        .filter(|path| path.is_file())
}

pub(super) fn executable() -> Result<std::path::PathBuf> {
    candidates().next()
        .context("未找到 FFmpeg。请安装完整版，或将支持所选编码器及 AAC 的 ffmpeg.exe 放入程序旁的 tools 目录，或加入 PATH 后重新打开软件。")
}

pub(super) fn command(w: u32, h: u32, fps: f32) -> Result<Command> {
    Ok(command_at(&executable()?, w, h, fps))
}

pub(super) fn command_at(exe: &std::path::Path, w: u32, h: u32, fps: f32) -> Command {
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.args([
        "-nostdin",
        "-v",
        "error",
        "-n",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "-s",
        &format!("{w}x{h}"),
        "-r",
        &fps.to_string(),
        "-i",
        "pipe:0",
    ]);
    cmd
}
fn probe(codec: Encoder, w: u32, h: u32, fps: f32) -> Result<()> {
    let frame = Scratch(std::env::temp_dir().join(format!("{}.rgba", uid())));
    File::create_new(&frame.0)?.set_len(w as u64 * h as u64 * 4)?;
    let out = Scratch(frame.0.with_extension("mp4"));
    let mut cmd = command(w, h, fps)?;
    codec.configure(
        &mut cmd,
        Quality::Standard.rate((w, h, fps)),
        Speed::Balanced,
        Quality::Standard,
    );
    let mut child = cmd
        .arg(&out.0)
        .stdin(File::open(&frame.0)?)
        .stderr(Stdio::null())
        .spawn()?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(
                status.success() && fs::metadata(&out.0)?.len() > 0,
                "试编码失败"
            );
            return Ok(());
        }
        if start.elapsed() > Duration::from_secs(8) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("试编码超时");
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}
#[derive(Default)]
pub struct Detection {
    pub names: Vec<String>,
    pub available: Vec<Encoder>,
}
impl Detection {
    pub fn best(&self) -> Encoder {
        self.available.first().copied().unwrap_or(Encoder::Cpu)
    }
    pub fn detect(w: u32, h: u32, fps: f32) -> Self {
        let mut result = Self::default();
        let (guard, instance) = crate::render::offscreen_instance();
        let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()));
        drop(guard);
        for gpu in adapters {
            let info = gpu.get_info();
            if info.device_type != wgpu::DeviceType::Cpu && !result.names.contains(&info.name) {
                result.names.push(info.name);
            }
        }
        if (2..=7680).contains(&w) && (2..=4320).contains(&h) && (1.0..=120.0).contains(&fps) {
            for codec in [Encoder::Nvenc, Encoder::Qsv, Encoder::Amf] {
                if probe(codec, w, h, fps).is_ok() {
                    result.available.push(codec);
                }
            }
        }
        result
    }
}
#[test]
fn selection() {
    let mut d = Detection::default();
    assert_eq!(d.best(), Encoder::Cpu);
    d.available = vec![Encoder::Qsv, Encoder::Amf];
    assert_eq!(d.best(), Encoder::Qsv);
    assert!(Encoder::parse("bogus").is_err());
}

#[test]
fn rates() {
    let fmt = (640, 360, 25.);
    assert_eq!(
        [
            Quality::Compact,
            Quality::Standard,
            Quality::High,
            Quality::Ultra
        ]
        .map(|q| q.rate(fmt)),
        [1000, 2000, 3000, 4000]
    );
    let parse =
        |s: &str| Settings::parse(&s.split_whitespace().map(String::from).collect::<Vec<_>>());
    let cfg = parse("cpu 8000 slow 192").unwrap();
    assert_eq!(cfg.mib(fmt, 1024.), 1.);
    assert_eq!(cfg.speed, Speed::Slow);
    for bad in [
        "auto 99",
        "cpu 160001",
        "auto high turbo",
        "cpu ultra fast 0",
    ] {
        assert!(parse(bad).is_err());
    }
}
#[test]
fn presets() {
    for (codec, values) in [
        (Encoder::Cpu, ["veryfast", "medium", "slow"]),
        (Encoder::Qsv, ["veryfast", "medium", "slow"]),
        (Encoder::Nvenc, ["p2", "p4", "p6"]),
        (Encoder::Amf, ["speed", "balanced", "quality"]),
    ] {
        for (speed, value) in [Speed::Fast, Speed::Balanced, Speed::Slow]
            .into_iter()
            .zip(values)
        {
            let mut cmd = Command::new("ffmpeg");
            codec.configure(&mut cmd, 4500, speed, Quality::Standard);
            let args = cmd.get_args().collect::<Vec<_>>();
            assert_eq!(args[3], value);
            assert_eq!(args[7], "4500k");
        }
    }
}
#[test]
fn platform_profiles() {
    for p in Preset::ALL {
        let cfg = Settings::parse(&["auto".into(), p.id.into()]).unwrap();
        assert_eq!(cfg.preset.unwrap().format, p.format);
        assert_eq!(cfg.quality, p.quality);
        assert_eq!(cfg.audio, p.audio);
        assert!(Settings::AUDIO.contains(&cfg.audio));
    }
    for (codec, flag) in [
        (Encoder::Cpu, "-crf"),
        (Encoder::Qsv, "-global_quality"),
        (Encoder::Amf, "-qp_i"),
        (Encoder::Nvenc, "-cq"),
    ] {
        let mut cmd = Command::new("ffmpeg");
        codec.configure(&mut cmd, 0, Speed::Balanced, Quality::Cq(26));
        assert!(
            cmd.get_args()
                .collect::<Vec<_>>()
                .windows(2)
                .any(|a| a[0] == flag && a[1] == "26")
        );
    }
}
