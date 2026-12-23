pub(crate) mod resident;
pub mod runtime;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

#[derive(Clone, Deserialize)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}
#[derive(Clone, Deserialize)]
pub struct Variant {
    pub format: String,
    pub precision: String,
    pub shape: String,
    pub preprocessing: String,
    pub providers: Vec<String>,
}
#[derive(Clone, Deserialize)]
pub struct Model {
    #[serde(default)]
    pub variants: Vec<Variant>,
    pub repo: String,
    pub revision: String,
    pub name: String,
    pub category: String,
    pub stars: u8,
    pub license: String,
    pub adapter: String,
    pub files: Vec<Asset>,
}
pub fn catalog() -> Result<Vec<Model>> {
    let file = std::env::current_exe()?.with_file_name("models.json");
    let bytes = if file.exists() {
        fs::read(file)?
    } else {
        include_bytes!("../data/models.json").to_vec()
    };
    let list: Vec<Model> = serde_json::from_slice(&bytes)?;
    for m in &list {
        let valid = |s: &str| {
            !s.is_empty()
                && s != "."
                && s != ".."
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        };
        ensure!(
            m.repo.split('/').count() == 2
                && m.repo.split('/').all(valid)
                && m.revision.len() == 40
                && m.revision.bytes().all(|b| b.is_ascii_hexdigit())
                && (1..=5).contains(&m.stars),
            "模型目录无效：{}",
            m.repo
        );
        if let Some(names) = m.required_files() {
            ensure!(
                m.files.len() == names.len()
                    && names
                        .iter()
                        .all(|name| m.files.iter().any(|f| f.name == *name
                            && f.size > 0
                            && f.sha256.len() == 64
                            && f.sha256.bytes().all(|b| b.is_ascii_hexdigit()))),
                "模型文件清单错误：{}",
                m.repo
            );
        }
    }
    Ok(list)
}
fn digest(path: &Path) -> Result<String> {
    let mut h = Sha256::new();
    std::io::copy(&mut fs::File::open(path)?, &mut h)?;
    Ok(format!("{:x}", h.finalize()))
}
impl Model {
    fn required_files(&self) -> Option<&'static [&'static str]> {
        Some(match self.adapter.as_str() {
            "modnet" | "pose" | "rife" => &["model.onnx"],
            "vits-zh" => &["lexicon.txt", "tokens.txt", "vits-aishell3.int8.onnx"],
            "melo" => &["lexicon.txt", "tokens.txt", "model.int8.onnx"],
            "wav2vec" => &["vocab.json", "model_int8.onnx"],
            "kim" => &["Kim_Vocal_2.onnx"],
            "gtcrn" => &["gtcrn_simple.onnx"],
            "anime4x" => &["realesrgan_anime6b.onnx"],
            _ => return None,
        })
    }
    pub fn adapted(&self) -> bool {
        self.required_files().is_some()
    }
    pub fn is_tts(&self) -> bool {
        matches!(self.adapter.as_str(), "melo" | "vits-zh")
    }

    pub fn supports_dml(&self) -> bool {
        self.adapter == "modnet"
            && self.variants.iter().any(|v| {
                v.format == "onnx"
                    && v.precision == "fp32"
                    && v.shape == "dynamic-32"
                    && v.preprocessing == "modnet-rgb"
                    && v.providers.iter().any(|p| p == "directml")
            })
    }
    pub fn dir(&self) -> Result<PathBuf> {
        Ok(
            PathBuf::from(std::env::var_os("LOCALAPPDATA").context("缺少用户目录")?)
                .join("AnimationAgent/AI/models")
                .join(&self.repo)
                .join(&self.revision),
        )
    }
    fn download_lock(dir: &Path) -> Result<fs::File> {
        let lock = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(dir.join("download.lock"))?;
        lock.try_lock().context("另一个窗口正在管理此模型")?;
        Ok(lock)
    }
    fn paths(&self, dir: &Path) -> Vec<PathBuf> {
        self.files
            .iter()
            .flat_map(|f| [dir.join(&f.name), dir.join(format!("{}.part", f.name))])
            .collect()
    }
    pub fn disk_usage(&self, dir: &Path) -> u64 {
        self.paths(dir)
            .iter()
            .filter_map(|p| p.metadata().ok())
            .map(|a| a.len())
            .sum()
    }
    pub fn remove_files(&self, dir: &Path) -> Result<()> {
        ensure!(self.adapted() && self.dir()? == dir, "模型路径不匹配");
        let _lock = Self::download_lock(dir)?;
        for path in self.paths(dir) {
            if path.is_file() {
                fs::remove_file(path)?;
            }
        }
        Ok(())
    }
    pub fn url(&self) -> String {
        format!(
            "https://huggingface.co/{}/tree/{}",
            self.repo, self.revision
        )
    }
    pub fn verify(&self, dir: &Path) -> Result<()> {
        ensure!(self.adapted(), "模型尚未适配");
        for f in &self.files {
            f.check(&dir.join(&f.name))?;
        }
        Ok(())
    }
    #[cfg(test)]
    pub async fn install(
        &self,
        dir: &Path,
        source: Option<&Path>,
        progress: Arc<AtomicU64>,
    ) -> Result<()> {
        self.install_controlled(dir, source, progress, &Default::default())
            .await
    }
    pub async fn install_controlled(
        &self,
        dir: &Path,
        source: Option<&Path>,
        progress: Arc<AtomicU64>,
        pause: &std::sync::atomic::AtomicBool,
    ) -> Result<()> {
        ensure!(self.adapted(), "模型尚未适配");
        fs::create_dir_all(dir)?;
        let _lock = Self::download_lock(dir)?;
        let mut missing = vec![];
        for f in &self.files {
            ensure!(!pause.load(Ordering::Relaxed), "下载已暂停");
            let dest = dir.join(&f.name);
            if f.check(&dest).is_ok() {
                progress.fetch_add(f.size, Ordering::Relaxed);
                continue;
            }
            let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
            if let Some(folder) = source {
                let mut src = folder.join(&f.name);
                if self.adapter == "rife" && !src.exists() {
                    src = folder.join("rife49.onnx");
                }
                if !src.is_file() {
                    missing.push(f.name.clone());
                    continue;
                }
                f.check(&src)?;
                std::io::copy(&mut fs::File::open(src)?, &mut tmp)?;
                progress.fetch_add(f.size, Ordering::Relaxed);
            } else {
                let url = format!(
                    "https://huggingface.co/{}/resolve/{}/{}",
                    self.repo,
                    self.revision,
                    if matches!(self.adapter.as_str(), "modnet" | "pose") {
                        "onnx/model.onnx"
                    } else if self.adapter == "rife" {
                        "rife49.onnx"
                    } else if self.adapter == "wav2vec" && f.name == "model_int8.onnx" {
                        "onnx/model_int8.onnx"
                    } else {
                        &f.name
                    }
                );
                let partial = dir.join(format!("{}.part", f.name));
                let mut file = fs::OpenOptions::new()
                    .read(true)
                    .append(true)
                    .create(true)
                    .open(&partial)?;
                let mut offset = file.metadata()?.len();
                if offset > f.size {
                    file.set_len(0)?;
                    offset = 0;
                }
                if offset < f.size {
                    let client = reqwest::Client::builder()
                        .connect_timeout(std::time::Duration::from_secs(20))
                        .read_timeout(std::time::Duration::from_secs(60))
                        .build()?;
                    let mut req = client.get(url);
                    if offset > 0 {
                        req = req.header("Range", format!("bytes={offset}-"));
                    }
                    let mut resp = req.send().await?.error_for_status()?;
                    if resp.status().as_u16() == 206 {
                        ensure!(
                            resp.headers()
                                .get("content-range")
                                .and_then(|v| v.to_str().ok())
                                == Some(
                                    format!("bytes {offset}-{}/{}", f.size - 1, f.size).as_str()
                                ),
                            "续传区间不匹配"
                        );
                    } else {
                        ensure!(resp.status().as_u16() == 200, "下载响应异常");
                        file.set_len(0)?;
                        offset = 0;
                    }
                    progress.fetch_add(offset, Ordering::Relaxed);
                    while let Some(chunk) = resp.chunk().await? {
                        ensure!(
                            !pause.load(Ordering::Relaxed),
                            "下载已暂停，点击下载 / 修复继续"
                        );
                        offset += chunk.len() as u64;
                        ensure!(offset <= f.size, "下载大小异常");
                        file.write_all(&chunk)?;
                        progress.fetch_add(chunk.len() as u64, Ordering::Relaxed);
                    }
                    ensure!(offset == f.size, "下载不完整，可继续下载");
                } else {
                    progress.fetch_add(offset, Ordering::Relaxed);
                }
                file.flush()?;
                if let Err(err) = f.check(&partial) {
                    file.set_len(0)?;
                    return Err(err);
                }
                std::io::copy(&mut fs::File::open(&partial)?, &mut tmp)?;
                drop(file);
            }
            tmp.flush()?;
            f.check(tmp.path())?;
            tmp.persist(dest)?;
            let _ = fs::remove_file(dir.join(format!("{}.part", f.name)));
        }
        ensure!(
            missing.is_empty(),
            "已保留校验通过的文件，仍缺少：{}",
            missing.join("、")
        );
        self.verify(dir)
    }
}
impl Asset {
    fn check(&self, path: &Path) -> Result<()> {
        ensure!(
            path.is_file() && path.metadata()?.len() == self.size && digest(path)? == self.sha256,
            "缺失或 SHA256 校验失败：{}",
            self.name
        );
        Ok(())
    }
}
#[derive(Clone, Default, PartialEq, serde::Serialize, Deserialize)]
pub enum Provider {
    #[default]
    Http,
    LocalCpu(String),
    #[serde(skip)]
    Approved(Box<crate::api::Profile>),
    ThirdPartyApi {
        service: String,
    },
}
pub fn synth(
    provider: Provider,
    endpoint: String,
    lines: Vec<Value>,
    mut sink: impl FnMut(u32, &[u8]) -> Result<()>,
) -> Result<()> {
    match provider {
        Provider::Http => crate::bridge::invoke("agent", 1, &(endpoint, lines), sink),
        Provider::ThirdPartyApi { .. } => anyhow::bail!("请先确认云端配音"),
        Provider::Approved(profile) => crate::api::speech(&profile, lines, sink),
        Provider::LocalCpu(repo) => {
            let m = catalog()?
                .into_iter()
                .find(|m| m.repo == repo && m.is_tts())
                .context("未找到本地模型")?;
            let dir = m.dir()?;
            m.verify(&dir)?;
            execute(&m, &dir, &lines, &mut sink)
        }
    }
}
fn execute(
    m: &Model,
    dir: &Path,
    lines: &[Value],
    sink: &mut impl FnMut(u32, &[u8]) -> Result<()>,
) -> Result<()> {
    use std::io::Read;
    // Bound temporary audio and timeout exposure; the ONNX session survives chunk boundaries.
    for chunk in lines.chunks(8) {
        let tmp = tempfile::NamedTempFile::new()?;
        resident::run(
            m,
            json!({"op":"run","path":dir,"adapter":m.adapter,"lines":chunk,"output":tmp.path()}),
            &std::sync::atomic::AtomicBool::new(false),
            &|_| {},
        )?;
        let mut input = tmp.reopen()?;
        for _ in chunk {
            let mut header = [0; 4];
            input.read_exact(&mut header)?;
            let size = u32::from_le_bytes(header);
            ensure!((44..=32_000_000).contains(&size), "异常音频长度");
            let mut bytes = vec![0; size as usize];
            input.read_exact(&mut bytes)?;
            ensure!(bytes.starts_with(b"RIFF"), "音频格式错误");
            sink(1, &bytes)?;
        }
        ensure!(input.read(&mut [0])? == 0, "多余的语音响应");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn complete_part_and_pause() -> Result<()> {
        let mut m = catalog()?
            .into_iter()
            .find(|m| m.adapter == "pose")
            .unwrap();
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let data = b"valid";
        m.files[0].size = data.len() as u64;
        m.files[0].sha256 = format!("{:x}", Sha256::digest(data));
        let part = dir.join("model.onnx.part");
        fs::write(&part, data)?;
        let done = Arc::new(AtomicU64::new(0));
        let pause = std::sync::atomic::AtomicBool::new(true);
        assert!(
            m.install_controlled(dir, None, done.clone(), &pause)
                .await
                .is_err()
        );
        assert_eq!(m.disk_usage(dir), 5);
        let lock = Model::download_lock(dir)?;
        assert!(Model::download_lock(dir).is_err());
        drop(lock);
        m.install(dir, None, done).await?;
        assert!(!part.exists());
        m.verify(dir)?;
        Ok(())
    }
    #[tokio::test]
    async fn offline_partial_and_bad_hash() -> Result<()> {
        let mut m = catalog()?
            .into_iter()
            .find(|m| m.adapter == "vits-zh")
            .unwrap();
        let src = tempfile::tempdir()?;
        let dest = tempfile::tempdir()?;
        let progress = Arc::new(AtomicU64::new(0));
        for f in &mut m.files {
            f.size = 3;
            f.sha256 = format!("{:x}", Sha256::digest(b"abc"));
        }
        let first = &m.files[0].name;
        fs::write(src.path().join(first), b"abc")?;
        assert!(
            m.install(dest.path(), Some(src.path()), progress.clone())
                .await
                .is_err()
        );
        assert_eq!(fs::read(dest.path().join(first))?, b"abc");
        for f in &m.files {
            fs::write(src.path().join(&f.name), b"bad")?;
        }
        assert!(
            m.install(dest.path(), Some(src.path()), progress.clone())
                .await
                .is_err()
        );
        assert_eq!(fs::read(dest.path().join(first))?, b"abc");
        for f in &m.files[1..] {
            fs::write(src.path().join(&f.name), b"abc")?;
        }
        m.install(dest.path(), Some(src.path()), progress).await?;
        fs::write(dest.path().join(first), b"bad")?;
        assert!(m.verify(dest.path()).is_err());
        Ok(())
    }
    #[tokio::test]
    #[ignore = "requires built infer and external VITS directory"]
    async fn real_cpu_batch() -> Result<()> {
        let m = catalog()?.remove(0);
        let dir = tempfile::tempdir()?;
        let path = PathBuf::from(std::env::var("AA_TEST_VITS")?);
        m.install(dir.path(), Some(&path), Arc::new(AtomicU64::new(0)))
            .await?;
        let mut n = 0;
        execute(
            &m,
            dir.path(),
            &[
                json!({"voiceType":0,"text":"大家好，我是小橘。"}),
                json!({"voiceType":1,"text":"现在开始测试字幕。"}),
            ],
            &mut |_, bytes| {
                n += 1;
                let name = format!("line{n}.wav");
                fs::write(dir.path().join(&name), bytes)?;
                let (ms, _) = crate::media::record_timing(dir.path(), &name)?;
                ensure!(ms > 100);
                Ok(())
            },
        )?;
        assert_eq!(n, 2);
        Ok(())
    }
}

#[tokio::test]
#[ignore = "live Hugging Face network test"]
async fn download_missing_dictionary() -> Result<()> {
    let mut m = catalog()?
        .into_iter()
        .find(|m| m.adapter == "vits-zh")
        .unwrap();
    m.files.retain(|f| f.name == "tokens.txt");
    assert_eq!(m.files.len(), 1);
    let dir = tempfile::tempdir()?;
    m.install(dir.path(), None, Arc::new(AtomicU64::new(0)))
        .await?;
    m.verify(dir.path())
}
