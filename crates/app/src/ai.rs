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
use tokio::io::{AsyncReadExt, AsyncWriteExt};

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
        if m.adapter == "modnet" {
            ensure!(
                m.files.len() == 1
                    && m.files[0].name == "model.onnx"
                    && m.files[0].size > 0
                    && m.files[0].sha256.len() == 64,
                "抠图模型清单错误"
            );
        }
        if m.adapter == "vits-zh" {
            ensure!(
                m.files.len() == 3
                    && ["lexicon.txt", "tokens.txt", "vits-aishell3.int8.onnx"]
                        .iter()
                        .all(|name| m
                            .files
                            .iter()
                            .any(|f| &f.name == name && f.size > 0 && f.sha256.len() == 64)),
                "模型文件清单错误"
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
    pub fn url(&self) -> String {
        format!(
            "https://huggingface.co/{}/tree/{}",
            self.repo, self.revision
        )
    }
    pub fn verify(&self, dir: &Path) -> Result<()> {
        ensure!(
            matches!(self.adapter.as_str(), "vits-zh" | "modnet"),
            "模型尚未适配"
        );
        for f in &self.files {
            f.check(&dir.join(&f.name))?;
        }
        Ok(())
    }
    pub async fn install(
        &self,
        dir: &Path,
        source: Option<&Path>,
        progress: Arc<AtomicU64>,
    ) -> Result<()> {
        ensure!(
            matches!(self.adapter.as_str(), "vits-zh" | "modnet"),
            "模型尚未适配"
        );
        fs::create_dir_all(dir)?;
        let mut missing = vec![];
        for f in &self.files {
            let dest = dir.join(&f.name);
            if f.check(&dest).is_ok() {
                progress.fetch_add(f.size, Ordering::Relaxed);
                continue;
            }
            let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
            if let Some(folder) = source {
                let src = folder.join(&f.name);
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
                    if self.adapter == "modnet" {
                        "onnx/model.onnx"
                    } else {
                        &f.name
                    }
                );
                let mut resp = reqwest::Client::builder()
                    .connect_timeout(std::time::Duration::from_secs(20))
                    .read_timeout(std::time::Duration::from_secs(60))
                    .build()?
                    .get(url)
                    .send()
                    .await?
                    .error_for_status()?;
                let mut count = 0;
                while let Some(chunk) = resp.chunk().await? {
                    count += chunk.len() as u64;
                    ensure!(count <= f.size, "下载大小异常：{}", f.name);
                    tmp.write_all(&chunk)?;
                    progress.fetch_add(chunk.len() as u64, Ordering::Relaxed);
                }
            }
            tmp.flush()?;
            f.check(tmp.path())?;
            tmp.persist(dest)?;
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
                .find(|m| m.repo == repo && m.adapter == "vits-zh")
                .context("未找到本地模型")?;
            let dir = m.dir()?;
            m.verify(&dir)?;
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(execute(&m, &dir, &lines, &mut sink))
        }
    }
}
async fn execute(
    m: &Model,
    dir: &Path,
    lines: &[Value],
    sink: &mut impl FnMut(u32, &[u8]) -> Result<()>,
) -> Result<()> {
    use std::process::Stdio;
    let exe = std::env::current_exe()?;
    let folder = exe.parent().context("程序目录无效")?;
    #[cfg(test)]
    let folder = if folder.ends_with("deps") {
        folder.parent().unwrap()
    } else {
        folder
    };
    let mut cmd =
        tokio::process::Command::new(folder.join(format!("infer{}", std::env::consts::EXE_SUFFIX)));
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let mut child = cmd
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("无法启动 infer")?;
    let mut err = child.stderr.take().unwrap();
    let errors = tokio::spawn(async move {
        let mut s = String::new();
        let _ = err.read_to_string(&mut s).await;
        s
    });
    let mut stdin = child.stdin.take().unwrap();
    stdin
        .write_all(&serde_json::to_vec(
            &json!({"path":dir,"adapter":m.adapter,"lines":lines}),
        )?)
        .await?;
    drop(stdin);
    let mut out = child.stdout.take().unwrap();
    let limit = std::time::Duration::from_secs(240);
    for _ in lines {
        let size = match tokio::time::timeout(limit, out.read_u32_le())
            .await
            .context("配音超时")?
        {
            Ok(n) => n,
            Err(_) => break,
        };
        ensure!((44..=32_000_000).contains(&size), "异常音频长度");
        let mut data = vec![0; size as usize];
        tokio::time::timeout(limit, out.read_exact(&mut data)).await??;
        sink(1, &data)?;
    }
    let status = tokio::time::timeout(limit, child.wait()).await??;
    ensure!(
        status.success(),
        "本地配音失败：{} {}",
        status,
        errors.await?
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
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
        )
        .await?;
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
