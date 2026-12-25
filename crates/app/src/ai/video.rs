use super::*;
use std::{
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const MAX_VIDEO: u64 = 128 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TaskSpec {
    // Dot path in the first (submission) response. GET steps use ${input.task_id}.
    id_path: String,
    download_origin: Option<String>,
}

impl TaskSpec {
    pub(super) fn validate(&self, workflow: &Workflow) -> Result<()> {
        let (submit, reads) = workflow.steps.split_first().context("缺少提交步骤")?;
        ensure!(
            submit.method == "POST"
                && submit.needs.is_empty()
                && matches!(submit.response.as_str(), "" | "json")
                && !reads.is_empty()
                && reads.iter().all(|s| {
                    s.method == "GET"
                        && matches!(s.response.as_str(), "" | "json")
                        && !s.needs.contains(&submit.id)
                })
                && self.id_path.split('.').all(|key| !key.is_empty()),
            "视频工作流以一个 POST 提交，后续 GET 使用 ${{input.task_id}} 查询"
        );
        if let Some(origin) = &self.download_origin {
            let url = Url::parse(origin).context("视频下载来源无效")?;
            ensure!(
                url.scheme() == "https"
                    && url.path() == "/"
                    && url.query().is_none()
                    && url.fragment().is_none()
                    && url.username().is_empty()
                    && url.password().is_none(),
                "视频下载来源必须为 HTTPS origin"
            );
        }
        Ok(())
    }

    fn download_url(&self, link: &str, base: &str) -> Result<Url> {
        let base = Url::parse(base)?;
        let url = base
            .join(link)
            .map_err(|_| anyhow::anyhow!("视频地址无效"))?;
        let extra = self
            .download_origin
            .as_deref()
            .map(Url::parse)
            .transpose()?;
        ensure!(
            (url.origin() == base.origin() || extra.is_some_and(|v| v.origin() == url.origin()))
                && url.username().is_empty()
                && url.password().is_none()
                && url.fragment().is_none(),
            "视频下载地址不属于配置的来源"
        );
        Ok(url)
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
enum Checkpoint {
    Submitting,
    Submitted(String),
}

fn read_checkpoint(path: &Path) -> Result<Option<Checkpoint>> {
    let mut bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    ensure!(bytes.len() <= 64 * 1024, "视频任务进度文件过大");
    Ok(Some(serde_json::from_slice(&protect(&mut bytes, false)?)?))
}

fn save_checkpoint(path: &Path, state: &Checkpoint) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().context("缺少视频任务目录")?)?;
    tmp.write_all(&protect(&mut serde_json::to_vec(state)?, true)?)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}

fn task_id(body: &V, path: &str) -> Result<String> {
    let value = lookup(body, path)?;
    let id = match value {
        V::String(s) => s.clone(),
        V::Number(n) if n.is_u64() => n.to_string(),
        _ => bail!("视频任务 ID 必须为字符串或整数"),
    };
    ensure!(
        (1..=256).contains(&id.len())
            && id != "."
            && id != ".."
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b)),
        "视频任务 ID 不能安全地用于地址"
    );
    Ok(id)
}

const CANCELLED: &str = "已停止等待视频，服务商任务可能继续运行";

async fn stopped(cancel: &AtomicBool) {
    while !cancel.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

pub(crate) fn generate(
    profile: &Profile,
    prompt: &str,
    purpose: &str,
    dir: &Path,
    cancel: &AtomicBool,
) -> Result<PathBuf> {
    profile.validate()?;
    ensure!(profile.video(), "未选择视频生成服务");
    ensure!(!cancel.load(Ordering::Relaxed), CANCELLED);
    fs::create_dir_all(dir)?;
    let output = dir.join("生成视频.mp4");
    if output.is_file() {
        return Ok(output);
    }
    runtime()?.block_on(async {
        tokio::select! {
            biased;
            _ = stopped(cancel) => bail!(CANCELLED),
            result = execute(profile, prompt, purpose, dir, &output) => result?,
        }
        Ok(output)
    })
}

async fn execute(
    profile: &Profile,
    prompt: &str,
    purpose: &str,
    dir: &Path,
    output: &Path,
) -> Result<()> {
    let workflow: Workflow = serde_json::from_str(&profile.adapter)?;
    let spec = workflow.video_task.as_ref().context("缺少 video_task")?;
    let (submit, reads) = workflow.steps.split_first().context("缺少视频提交步骤")?;
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(120))
        .build()?;
    let request_id = dir
        .file_name()
        .and_then(|s| s.to_str())
        .context("缺少视频任务标识")?;
    let mut ctx = json!({
        "input": {"base":profile.base.trim_end_matches('/'), "model":profile.model,
                  "prompt":prompt, "purpose":purpose, "request_id":request_id},
        "steps": {}
    });
    let checkpoint = dir.join("task.dat");
    let id = match read_checkpoint(&checkpoint)? {
        Some(Checkpoint::Submitted(id)) => id,
        Some(Checkpoint::Submitting) => {
            bail!("提交结果未知。请先核对服务商记录，再决定是否重新生成")
        }
        None => {
            save_checkpoint(&checkpoint, &Checkpoint::Submitting)?;
            let body = request(&client, submit, &ctx, &profile.key)
                .await
                .context("无法确认视频提交结果")?;
            let id = task_id(&body, &spec.id_path)?;
            save_checkpoint(&checkpoint, &Checkpoint::Submitted(id.clone()))?;
            id
        }
    };
    ctx["input"]["task_id"] = json!(id);
    let mut pending: Vec<_> = reads.iter().collect();
    while !pending.is_empty() {
        let index = pending
            .iter()
            .position(|s| s.needs.iter().all(|id| ctx["steps"].get(id).is_some()))
            .context("无法解析视频查询依赖")?;
        let step = pending.remove(index);
        let body = request(&client, step, &ctx, &profile.key)
            .await
            .with_context(|| format!("视频查询步骤 {} 失败", step.id))?;
        ctx["steps"][&step.id] = json!({"body": body});
    }
    let link = render(&workflow.output["video"], &ctx)?;
    let url = spec.download_url(link.as_str().context("未返回视频地址")?, &profile.base)?;
    download_mp4(&client, url, dir, output).await
}

async fn download_mp4(client: &Client, url: Url, dir: &Path, output: &Path) -> Result<()> {
    // Media URLs are signed or public. Never forward the service API key.
    let mut response = client.get(url).send().await.map_err(|e| e.without_url())?;
    ensure!(
        response.status().is_success(),
        "视频下载失败 {}",
        response.status()
    );
    ensure!(
        response.content_length().is_none_or(|n| n <= MAX_VIDEO),
        "视频超过 128 MiB"
    );
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    let mut received = 0;
    while let Some(chunk) = response.chunk().await.map_err(|e| e.without_url())? {
        received += chunk.len() as u64;
        ensure!(received <= MAX_VIDEO, "视频超过 128 MiB");
        tmp.write_all(&chunk)?;
    }
    let mut header = [0; 12];
    tmp.rewind()?;
    ensure!(
        tmp.read_exact(&mut header).is_ok() && &header[4..8] == b"ftyp",
        "服务未返回 MP4 视频"
    );
    tmp.as_file().sync_all()?;
    tmp.persist(output)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_and_task_ids_are_restricted() -> Result<()> {
        let spec = TaskSpec {
            id_path: "job.id".into(),
            download_origin: Some("https://media.example".into()),
        };
        let base = "https://api.example";
        assert_eq!(
            spec.download_url("/video.mp4", base)?.host_str(),
            Some("api.example")
        );
        assert!(
            spec.download_url("https://media.example/video.mp4?sig=test", base)
                .is_ok()
        );
        for url in [
            "//other.example/v",
            "http://media.example/v",
            "https://u@media.example/v",
        ] {
            assert!(spec.download_url(url, base).is_err());
        }
        assert_eq!(task_id(&json!({"job":{"id":17}}), &spec.id_path)?, "17");
        assert!(task_id(&json!({"job":{"id":"../other"}}), &spec.id_path).is_err());
        Ok(())
    }

    #[test]
    fn loopback_submit_resume_download_does_not_resubmit() -> Result<()> {
        use std::io::{BufRead, BufReader};
        let socket = std::net::TcpListener::bind("127.0.0.1:0")?;
        let addr = socket.local_addr()?;
        let mut profile = PLATFORMS
            .iter()
            .find(|p| p.instance().video())
            .unwrap()
            .instance();
        profile.base = format!("http://{addr}");
        profile.model = "mock".into();
        profile.key = "local-test".into();
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("job");
        let server = std::thread::spawn(move || -> Result<()> {
            for (i, prefix) in [
                "POST /videos ",
                "GET /videos/job1 ",
                "GET /videos/job1 ",
                "GET /file.mp4 ",
            ]
            .iter()
            .enumerate()
            {
                let (mut con, _) = socket.accept()?;
                con.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
                let mut reader = BufReader::new(&con);
                let mut line = String::new();
                reader.read_line(&mut line)?;
                ensure!(line.starts_with(prefix), "unexpected request {line}");
                let mut len = 0;
                loop {
                    line.clear();
                    ensure!(reader.read_line(&mut line)? > 0, "EOF");
                    if line.trim().is_empty() {
                        break;
                    }
                    if let Some(rest) = line.to_lowercase().strip_prefix("content-length:") {
                        len = rest.trim().parse()?;
                    }
                    if i == 3 {
                        ensure!(
                            !line.to_lowercase().starts_with("authorization:"),
                            "media request forwarded credentials"
                        );
                    }
                }
                let mut data = vec![0; len];
                reader.read_exact(&mut data)?;
                let body = match i {
                    0 => json!({"task_id":"job1"}).to_string().into_bytes(),
                    1 => vec![],
                    2 => {
                        json!({"status":"completed","video_url":format!("http://{addr}/file.mp4")})
                            .to_string()
                            .into_bytes()
                    }
                    _ => include_bytes!("../engine/media/video-fixtures/opaque.mp4").to_vec(),
                };
                write!(
                    con,
                    "HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    if i == 1 { "503 Unavailable" } else { "200 OK" },
                    body.len()
                )?;
                con.write_all(&body)?;
            }
            Ok(())
        });
        let run = || generate(&profile, "test", "shot", &path, &AtomicBool::new(false));
        assert!(run().is_err());
        let file = run()?;
        assert_eq!(
            fs::read(file)?,
            include_bytes!("../engine/media/video-fixtures/opaque.mp4")
        );
        server.join().unwrap()?;
        Ok(())
    }
    #[test]
    fn custom_video_workflow_validates_as_its_own_capability() -> Result<()> {
        let platform = PLATFORMS.iter().find(|p| p.instance().video()).unwrap();
        let mut profile = platform.instance();
        profile.base = "https://api.example".into();
        profile.model = "example".into();
        profile.key = "test".into();
        profile.validate()?;
        assert!(!profile.synthesis() && !profile.recognition());
        profile.adapter = profile
            .adapter
            .replace("\"method\": \"GET\"", "\"method\": \"POST\"");
        assert!(profile.validate().is_err());
        Ok(())
    }

    #[test]
    fn cancellation_before_submission_and_cached_result_need_no_service() -> Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path().join("job");
        let mut profile = PLATFORMS
            .iter()
            .map(Platform::instance)
            .find(Profile::video)
            .unwrap();
        profile.base = "https://api.example".into();
        profile.model = "sample".into();
        profile.key = "test".into();
        let flag = AtomicBool::new(true);
        let error = generate(&profile, "prompt", "shot", &dir, &flag).unwrap_err();
        assert_eq!(error.to_string(), CANCELLED);
        assert!(!dir.exists());
        fs::create_dir(&dir)?;
        let path = dir.join("生成视频.mp4");
        fs::write(
            &path,
            include_bytes!("../engine/media/video-fixtures/opaque.mp4"),
        )?;
        flag.store(false, Ordering::Relaxed);
        assert_eq!(generate(&profile, "prompt", "shot", &dir, &flag)?, path);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn uncertain_submission_is_never_replayed() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("task.dat");
        assert_eq!(read_checkpoint(&path)?, None);
        save_checkpoint(&path, &Checkpoint::Submitting)?;
        let mut profile = PLATFORMS
            .iter()
            .map(Platform::instance)
            .find(Profile::video)
            .unwrap();
        profile.base = "https://api.example".into();
        profile.model = "sample".into();
        profile.key = "test".into();
        let error = generate(&profile, "prompt", "shot", dir.path(), &false.into()).unwrap_err();
        assert!(error.to_string().contains("提交结果未知"));
        save_checkpoint(&path, &Checkpoint::Submitted("example-id".into()))?;
        assert_eq!(
            read_checkpoint(&path)?,
            Some(Checkpoint::Submitted("example-id".into()))
        );
        assert!(
            !fs::read(path)?
                .windows(10)
                .any(|bytes| bytes == b"example-id")
        );
        // Fail during GET template expansion, before any request can be sent.
        profile.adapter = profile
            .adapter
            .replace("${input.task_id}", "${input.missing}");
        let error = generate(&profile, "prompt", "shot", dir.path(), &false.into()).unwrap_err();
        assert_eq!(error.to_string(), "视频查询步骤 poll 失败");
        Ok(())
    }
}
