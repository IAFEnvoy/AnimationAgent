use super::*;
use crate::ai::{Model, resident};
use serde_json::json;

pub(super) struct Rife<'a> {
    model: &'a Model,
    dir: &'a Path,
    cancel: &'a AtomicBool,
    progress: &'a dyn Fn(&str),
    size: [u32; 2],
    total: u64,
    frames: AtomicU64,
}
impl Pipeline for Rife<'_> {
    fn cancelled(&self) -> bool {
        self.cancel.load(Relaxed)
    }
    fn advance(&self) {
        let frame = self.frames.fetch_add(1, Relaxed) + 1;
        (self.progress)(&format!("RIFE · 输出帧 {frame} / 约 {}", self.total));
    }
    fn synthesize(&self, a: &[u8], b: &[u8], out: &mut [u8], phase: u64, span: u64) -> Result<()> {
        let mut input = tempfile::NamedTempFile::new()?;
        let output = tempfile::NamedTempFile::new()?;
        for n in self.size {
            input.write_all(&n.to_le_bytes())?;
        }
        input.write_all(&(phase as f32 / span as f32).to_le_bytes())?;
        input.write_all(a)?;
        input.write_all(b)?;
        input.flush()?;
        resident::run(
            self.model,
            json!({"op":"run","adapter":"rife","path":self.dir,"input":input.path(),"output":output.path()}),
            self.cancel,
            &|_| {},
        )?;
        ensure!(
            output.as_file().metadata()?.len() == out.len() as u64,
            "RIFE 帧长度异常"
        );
        output.reopen()?.read_exact(out)?;
        Ok(())
    }
}
pub(in crate::desktop) fn run(
    m: &Model,
    dir: &Path,
    source: &Path,
    output_dir: Option<&Path>,
    settings: &str,
    cancel: &AtomicBool,
    progress: &dyn Fn(&str),
) -> Result<PathBuf> {
    let (src, dst, threshold): (String, String, u8) = serde_json::from_str(settings)?;
    let rate = Rate::target(&src, &dst)?;
    ensure!((1..=100).contains(&threshold), "无效切镜阈值");
    let info = crate::media::video::probe(source)?;
    let [w, h] = info.size;
    ensure!(
        u64::from(w) * u64::from(h) <= 1920 * 1080,
        "CPU 补帧限 1080p 总像素以内"
    );
    let folder = output_dir
        .or_else(|| source.parent())
        .context("缺少输出目录")?;
    let stem = source.file_stem().context("文件名无效")?.to_string_lossy();
    let path = (1..=1000)
        .map(|n| folder.join(format!("{stem}-RIFE-{n}.mp4")))
        .find(|p| !p.exists())
        .context("同名文件过多")?;
    let job = Rife {
        model: m,
        dir,
        cancel,
        progress,
        size: info.size,
        total: (info.duration_ms * rate.fps() / 1000.).round() as u64,
        frames: AtomicU64::new(0),
    };
    export(source, &path, rate, threshold, &job)?;
    Ok(path)
}
#[test]
#[ignore = "AA_RIFE_DIR and FFmpeg"]
fn rife_real() -> Result<()> {
    let m = crate::ai::catalog()?
        .into_iter()
        .find(|m| m.adapter == "rife")
        .unwrap();
    let dir = PathBuf::from(std::env::var("AA_RIFE_DIR")?);
    m.verify(&dir)?;
    let tmp = tempfile::tempdir()?;
    let flag = AtomicBool::new(false);
    let job = Rife {
        model: &m,
        dir: &dir,
        cancel: &flag,
        progress: &|_| {},
        size: [96, 64],
        total: 1,
        frames: AtomicU64::new(0),
    };
    let a = vec![120; 96 * 64 * 3];
    let mut out = vec![0; a.len()];
    job.synthesize(&a, &a, &mut out, 1, 2)?;
    assert!(out.iter().map(|x| x.abs_diff(120) as u64).sum::<u64>() < out.len() as u64 * 15);
    let src =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/engine/media/video-fixtures/opaque.mp4");
    let path = run(
        &m,
        &dir,
        &src,
        Some(tmp.path()),
        r#"["10","20",100]"#,
        &flag,
        &|_| {},
    )?;
    assert_eq!(timing::detect(&path)?, "20");
    assert!((crate::media::video::probe(&path)?.duration_ms - 2100.).abs() < 51.);
    Ok(())
}
