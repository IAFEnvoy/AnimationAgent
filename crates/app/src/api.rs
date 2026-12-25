use crate::{ai::Provider, automation::agent::config::protect};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value as V, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
    time::Duration,
};
#[path = "ai/video.rs"]
pub(crate) mod video;

#[cfg(test)]
pub const TTS: &str = include_str!("../data/speech.json");
#[cfg(test)]
pub const STT: &str = include_str!("../data/transcribe.json");
#[derive(Deserialize)]
pub struct Platform {
    pub name: String,
    pub base: String,
    pub models: Vec<String>,
    pub voices: Vec<String>,
    workflow: V,
}
pub static PLATFORMS: std::sync::LazyLock<Vec<Platform>> = std::sync::LazyLock::new(|| {
    serde_json::from_str(include_str!("../data/api-platforms.json")).expect("内置平台目录")
});
impl Platform {
    pub fn instance(&self) -> Profile {
        Profile {
            name: self.name.clone(),
            base: self.base.clone(),
            model: self.models.first().cloned().unwrap_or_default(),
            voice: self.voices.first().cloned().unwrap_or_default(),
            adapter: serde_json::to_string_pretty(&self.workflow).unwrap(),
            ..Default::default()
        }
    }
}
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub http_enabled: bool,
    #[serde(default)]
    pub cutout: String,
    #[serde(default)]
    pub enhancements: std::collections::BTreeMap<String, String>,
    pub provider: Provider,
    pub speaker: u32,
    pub recognition: String,
    pub profiles: Vec<Profile>,
}
impl Settings {
    fn path() -> Result<PathBuf> {
        Ok(
            PathBuf::from(std::env::var_os("LOCALAPPDATA").context("缺少用户目录")?)
                .join("AnimationAgent/AI/services.dat"),
        )
    }
    pub fn load() -> Result<Self> {
        match fs::read(Self::path()?) {
            Ok(mut b) => Ok(serde_json::from_slice(&protect(&mut b, false)?)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }
    pub fn save(&self) -> Result<()> {
        let path = Self::path()?;
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir)?;
        let tmp = tempfile::NamedTempFile::new_in(dir)?;
        fs::write(tmp.path(), protect(&mut serde_json::to_vec(self)?, true)?)?;
        tmp.persist(path)?;
        Ok(())
    }
}
#[derive(Default, Clone, Serialize, Deserialize, PartialEq)]
pub struct Profile {
    pub name: String,
    pub base: String,
    pub key: String,
    pub model: String,
    pub voice: String,
    pub adapter: String,
}
#[derive(Deserialize)]
struct Workflow {
    steps: Vec<Step>,
    output: V,
    video_task: Option<video::TaskSpec>,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    id: String,
    #[serde(default)]
    needs: Vec<String>,
    method: String,
    url: String,
    #[serde(default)]
    headers: HashMap<String, String>,
    #[serde(default)]
    query: HashMap<String, String>,
    #[serde(default)]
    body: V,
    #[serde(default)]
    response: String,
    #[serde(default)]
    multipart_wav: bool,
    #[serde(default)]
    allow_data_url: bool,
    repeat_until: Option<Poll>,
}
#[derive(Clone, Deserialize)]
struct Poll {
    expression: String,
    max_attempts: u32,
    interval_seconds: u64,
}
fn lookup<'a>(ctx: &'a V, path: &str) -> Result<&'a V> {
    let mut v = ctx;
    for k in path.split('.') {
        v = if v.is_array() {
            v.get(k.parse::<usize>()?)
        } else {
            v.get(k)
        }
        .context("适配器引用的字段不存在")?;
    }
    Ok(v)
}
fn expand(s: &str, ctx: &V) -> Result<String> {
    let mut result = String::new();
    let mut tail = s;
    while let Some((prefix, rest)) = tail.split_once("${") {
        let (path, next) = rest.split_once('}').context("模板缺少右括号")?;
        result.push_str(prefix);
        let v = lookup(ctx, path)?;
        if let Some(t) = v.as_str() {
            result.push_str(t)
        } else {
            result.push_str(&v.to_string())
        }
        tail = next;
    }
    result.push_str(tail);
    Ok(result)
}
fn render(v: &V, ctx: &V) -> Result<V> {
    match v {
        V::String(s) => {
            if let Some(k) = s
                .strip_prefix("${")
                .and_then(|s| s.strip_suffix('}'))
                .filter(|s| !s.contains('}'))
            {
                Ok(lookup(ctx, k)?.clone())
            } else {
                Ok(V::String(expand(s, ctx)?))
            }
        }
        V::Object(o) => {
            let mut out = json!({});
            for (k, v) in o {
                out[k] = render(v, ctx)?;
            }
            Ok(out)
        }
        V::Array(a) => Ok(V::Array(
            a.iter().map(|x| render(x, ctx)).collect::<Result<_>>()?,
        )),
        _ => Ok(v.clone()),
    }
}
impl Profile {
    pub fn platform(&self) -> Option<&'static Platform> {
        let w = serde_json::from_str::<V>(&self.adapter).ok()?;
        PLATFORMS
            .iter()
            .find(|p| p.workflow == w && p.base == self.base)
    }
    pub fn audio_inputs(&self) -> (bool, bool) {
        let Ok(w) = serde_json::from_str::<Workflow>(&self.adapter) else {
            return (false, false);
        };
        let file = w.steps.iter().any(|s| s.multipart_wav);
        (!file, file || w.steps.iter().any(|s| s.allow_data_url))
    }
    pub fn recognition(&self) -> bool {
        serde_json::from_str::<V>(&self.adapter).is_ok_and(|v| v["output"]["text"].is_string())
    }
    pub fn synthesis(&self) -> bool {
        serde_json::from_str::<V>(&self.adapter).is_ok_and(|v| v["output"]["audio"].is_string())
    }
    pub fn video(&self) -> bool {
        serde_json::from_str::<V>(&self.adapter).is_ok_and(|v| v["output"]["video"].is_string())
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(!self.name.trim().is_empty(), "请填写服务名");
        let url = Url::parse(&self.base).context("请填写完整 API 基址")?;
        ensure!(
            (url.scheme() == "https"
                || (url.scheme() == "http"
                    && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))))
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "仅支持 HTTPS 或本机 HTTP，基址不能含凭据、查询或片段"
        );
        let w: Workflow = serde_json::from_str(&self.adapter)?;
        if self.adapter.contains("${input.model}") {
            ensure!(!self.model.trim().is_empty(), "请填写模型 ID");
        }
        if self.adapter.contains("${input.voice}") {
            ensure!(!self.voice.trim().is_empty(), "请填写音色");
        }
        ensure!(
            (1..=12).contains(&w.steps.len())
                && ["audio", "text", "video"]
                    .into_iter()
                    .filter(|key| w.output[*key].is_string())
                    .count()
                    == 1,
            "需 1–12 步，并声明一种输出 audio、text 或 video"
        );
        let mut seen = HashSet::new();
        for s in &w.steps {
            ensure!(
                !s.id.is_empty()
                    && s.id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                    && seen.insert(s.id.clone()),
                "步骤 ID 重复或无效"
            );
            ensure!(
                matches!(s.method.as_str(), "GET" | "POST" | "PUT" | "PATCH")
                    && matches!(s.response.as_str(), "" | "json" | "audio" | "dashscope_wav"),
                "请求方法或响应类型不支持"
            );
            ensure!(
                s.url.starts_with("${input.base}/")
                    || Url::parse(&s.url).is_ok_and(|u| u.origin() == url.origin()),
                "步骤地址必须与 API 基址同源"
            );
            ensure!(
                !s.multipart_wav
                    || (s.method == "POST" && s.body.is_null() && w.output["text"].is_string()),
                "文件上传只支持无 JSON 请求体的 POST 转写"
            );
            for (name, value) in &s.headers {
                ensure!(
                    !matches!(
                        name.to_lowercase().as_str(),
                        "host" | "content-length" | "transfer-encoding" | "proxy-authorization"
                    ),
                    "不允许覆盖传输头"
                );
                if value.contains("${env.API_KEY}") {
                    ensure!(!self.key.trim().is_empty(), "请填写 API Key");
                }
            }
            if let Some(p) = &s.repeat_until {
                ensure!(
                    (1..=120).contains(&p.max_attempts)
                        && (1..=60).contains(&p.interval_seconds)
                        && p.expression.split_once("==").is_some_and(|(a, b)| a
                            .trim()
                            .starts_with(&format!("${{steps.{}.body.", s.id))
                            && a.trim().ends_with('}')
                            && !b.trim().is_empty())
                        && s.method == "GET",
                    "轮询仅限 GET、1–120 次、间隔 1–60 秒，使用 == 判断"
                );
            }
        }
        let mut done = HashSet::new();
        while done.len() < w.steps.len() {
            let next = w
                .steps
                .iter()
                .find(|s| !done.contains(&s.id) && s.needs.iter().all(|x| done.contains(x)))
                .context("步骤依赖不存在或成环")?;
            done.insert(next.id.clone());
        }
        match (&w.video_task, w.output["video"].is_string()) {
            (Some(spec), true) => spec.validate(&w)?,
            (None, false) => {}
            _ => bail!("视频输出必须配有 video_task"),
        }
        Ok(())
    }
    async fn run(&self, input: V) -> Result<V> {
        self.validate()?;
        let w: Workflow = serde_json::from_str(&self.adapter)?;
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(90))
            .build()?;
        let mut ctx = json!({"input":input,"steps":{}});
        ctx["input"]["base"] = json!(self.base.trim_end_matches('/'));
        ctx["input"]["model"] = json!(self.model);
        ctx["input"]["voice"] = json!(self.voice);
        let mut pending = w.steps;
        while !pending.is_empty() {
            let mut tasks = tokio::task::JoinSet::new();
            let shared = std::sync::Arc::new(ctx.clone());
            pending.retain(|s| {
                if !s.needs.iter().all(|k| ctx["steps"].get(k).is_some()) {
                    return true;
                }
                let (client, s, vars, key) =
                    (client.clone(), s.clone(), shared.clone(), self.key.clone());
                tasks.spawn(async move {
                    let body = request(&client, &s, &vars, &key)
                        .await
                        .with_context(|| format!("步骤 {} 失败", s.id))?;
                    Ok::<_, anyhow::Error>((s.id, body))
                });
                false
            });
            ensure!(!tasks.is_empty(), "无法解析步骤依赖");
            while let Some(result) = tasks.join_next().await {
                let (id, body) = result??;
                ctx["steps"][id] = json!({"body":body});
            }
        }
        let mut out = render(&w.output, &ctx)?;
        // Preserve optional timing siblings of a mapped ASR text without
        // requiring text-only services to return the extra keys.
        if let Some(parent) = w.output["text"]
            .as_str()
            .and_then(|s| s.strip_prefix("${"))
            .and_then(|s| s.strip_suffix(".text}"))
            && parent.starts_with("steps.")
            && let Ok(body) = lookup(&ctx, parent)
        {
            for key in ["characters", "durationMs"] {
                if out[key].is_null() && !body[key].is_null() {
                    out[key] = body[key].clone();
                }
            }
        }
        Ok(out)
    }
    pub fn transcribe(&self, url: String, file: Option<PathBuf>) -> Result<V> {
        ensure!(self.recognition(), "未选择转写服务");
        let (remote, local) = self.audio_inputs();
        let mut input = json!({"language":"zh"});
        if let Some(path) = file {
            use std::io::Read;
            ensure!(local, "此服务不支持本地文件");
            let mut data = Vec::new();
            fs::File::open(path)?
                .take(7_000_001)
                .read_to_end(&mut data)?;
            ensure!(
                data.len() <= 7_000_000
                    && data.starts_with(b"RIFF")
                    && data.get(8..12) == Some(b"WAVE"),
                "请选择 7 MB 以内的 WAV 文件"
            );
            let encoded = STANDARD.encode(data);
            if remote {
                input["audio_url"] = json!(format!("data:audio/wav;base64,{encoded}"));
            } else {
                input["wav"] = V::String(encoded);
            }
        } else {
            ensure!(
                remote && matches!(Url::parse(&url)?.scheme(), "https" | "http"),
                "请输入音频 URL"
            );
            input["audio_url"] = V::String(url);
        }
        let out = runtime()?.block_on(self.run(input))?;
        out["text"].as_str().context("转写结果缺少 text")?;
        Ok(out)
    }
}
fn audio_link(link: &str) -> Result<Url> {
    let mut url = Url::parse(link)?;
    ensure!(
        matches!(url.scheme(), "https" | "http")
            && url.host_str() == Some("dashscope-result-bj.oss-cn-beijing.aliyuncs.com")
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none(),
        "非百炼音频地址"
    );
    url.set_scheme("https")
        .map_err(|_| anyhow::anyhow!("音频地址无效"))?;
    Ok(url)
}
async fn bounded(mut resp: reqwest::Response) -> Result<Vec<u8>> {
    let mut bytes = vec![];
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.without_url())? {
        ensure!(bytes.len() + chunk.len() <= 32_000_000, "响应过大");
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
async fn request(client: &Client, s: &Step, ctx: &V, key: &str) -> Result<V> {
    let base = Url::parse(ctx["input"]["base"].as_str().unwrap())?;
    let mut url = Url::parse(&expand(&s.url, ctx)?)?;
    ensure!(
        base.origin() == url.origin() && url.username().is_empty() && url.password().is_none(),
        "拒绝跨域请求"
    );
    for (k, v) in &s.query {
        url.query_pairs_mut().append_pair(k, &expand(v, ctx)?);
    }
    let mut req = client.request(s.method.parse()?, url);
    for (k, v) in &s.headers {
        let value = if v.contains("${env.API_KEY}") {
            v.replace("${env.API_KEY}", key)
        } else {
            expand(v, ctx)?
        };
        req = req.header(k, value);
    }
    if s.multipart_wav {
        let wav = STANDARD.decode(ctx["input"]["wav"].as_str().context("需要 WAV 文件")?)?;
        const B: &str = "AnimationAgentWaveBoundary3A7F1";
        ensure!(
            !wav.windows(B.len()).any(|w| w == B.as_bytes()),
            "文件包含表单分隔符"
        );
        let mut body=format!("--{B}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n").into_bytes();
        body.extend(wav);
        body.extend(format!("\r\n--{B}--\r\n").bytes());
        req = req
            .header("Content-Type", format!("multipart/form-data; boundary={B}"))
            .body(body);
    } else if !s.body.is_null() {
        req = req.json(&render(&s.body, ctx)?);
    }
    for attempt in 1..=s.repeat_until.as_ref().map_or(1, |p| p.max_attempts) {
        let resp = req
            .try_clone()
            .context("请求无法复制")?
            .send()
            .await
            .map_err(|e| e.without_url())?;
        ensure!(resp.status().is_success(), "服务响应 {}", resp.status());
        let bytes = bounded(resp).await?;
        if s.response == "dashscope_wav" {
            ensure!(
                base.host_str() == Some("dashscope.aliyuncs.com"),
                "仅支持百炼北京站"
            );
            let result: V = serde_json::from_slice(&bytes)?;
            let url = audio_link(
                result["output"]["audio"]["url"]
                    .as_str()
                    .context("未返回百炼音频地址")?,
            )?;
            let download = client.get(url).send().await.map_err(|e| e.without_url())?;
            ensure!(
                download.status().is_success(),
                "音频下载失败 {}",
                download.status()
            );
            return Ok(V::String(STANDARD.encode(bounded(download).await?)));
        }
        let body = if s.response == "audio" {
            V::String(STANDARD.encode(bytes))
        } else {
            serde_json::from_slice(&bytes).context("响应不是 JSON")?
        };
        let Some(p) = &s.repeat_until else {
            return Ok(body);
        };
        let (left, right) = p.expression.split_once("==").unwrap();
        let prefix = format!("${{steps.{}.body.", s.id);
        let path = left
            .trim()
            .strip_prefix(&prefix)
            .and_then(|s| s.strip_suffix('}'))
            .context("轮询表达式应引用当前步骤的 body")?;
        let state = lookup(&body, path)?;
        let value = state
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| state.to_string());
        if value == right.trim().trim_matches(['\'', '"']) {
            return Ok(body);
        }
        ensure!(
            !["failed", "error", "cancelled", "canceled"]
                .iter()
                .any(|state| value.eq_ignore_ascii_case(state)),
            "服务任务失败"
        );
        if attempt < p.max_attempts {
            tokio::time::sleep(Duration::from_secs(p.interval_seconds)).await;
        }
    }
    bail!("达到轮询次数上限")
}
fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?)
}
pub fn speech(
    p: &Profile,
    lines: Vec<V>,
    mut sink: impl FnMut(u32, &[u8]) -> Result<()>,
) -> Result<()> {
    ensure!(p.synthesis(), "未选择配音服务");
    runtime()?.block_on(async {
        for line in lines {
            let out = p.run(line).await?;
            let audio = STANDARD.decode(out["audio"].as_str().context("未返回音频")?)?;
            ensure!(
                audio.starts_with(b"RIFF")
                    || audio.starts_with(b"ID3")
                    || audio.first() == Some(&255),
                "请返回 WAV 或 MP3"
            );
            sink(1, &audio)?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
    };
    fn profile(adapter: &str) -> Profile {
        Profile {
            name: "test".into(),
            base: "http://127.0.0.1:9876".into(),
            model: "model".into(),
            voice: "voice".into(),
            key: "dummy".into(),
            adapter: adapter.into(),
        }
    }
    #[test]
    fn reject_cycles_and_foreign_hosts() {
        let mut p = profile(STT);
        p.adapter = p.adapter.replace("[\"create\"]", "[\"poll\"]");
        assert!(p.validate().is_err());
        let p = profile(&TTS.replace("${input.base}", "https://invalid.example"));
        assert!(p.validate().is_err());
        assert!(expand("${env.PATH}", &json!({})).is_err());
    }
    #[test]
    fn platform_forms_and_links() -> Result<()> {
        for platform in &PLATFORMS[..4] {
            let mut p = platform.instance();
            assert!(p.validate().is_err());
            p.key = "dummy".into();
            p.validate()?;
            assert_eq!(p.platform().unwrap().name, platform.name);
        }
        assert_eq!(PLATFORMS[1].instance().audio_inputs(), (true, true));
        assert_eq!(PLATFORMS[3].instance().audio_inputs(), (false, true));
        assert!(audio_link("https://example.com/a").is_err());
        assert_eq!(
            audio_link("http://dashscope-result-bj.oss-cn-beijing.aliyuncs.com/a?sig=123")?
                .scheme(),
            "https"
        );
        Ok(())
    }
    #[tokio::test]
    async fn workflow_http_round_trip() -> Result<()> {
        let socket = TcpListener::bind("127.0.0.1:0")?;
        let base = format!("http://{}", socket.local_addr()?);
        let server = std::thread::spawn(move || {
            for (i, body) in [
                r#"{"task_id":"abc"}"#,
                r#"{"status":"pending"}"#,
                r#"{"status":"completed","text":"你好","durationMs":500,"characters":[{"text":"你","startMs":10,"endMs":100},{"text":"好","startMs":120,"endMs":490}]}"#,
                "RIFF-test",
                "RIFF-test",
                r#"{"text":"转写"}"#,
                r#"{"choices":[{"message":{"content":"百炼"}}]}"#,
            ]
            .into_iter()
            .enumerate()
            {
                let (mut stream, _) = socket.accept().unwrap();
                let mut reader = BufReader::new(&mut stream);
                let mut header = String::new();
                loop {
                    let mut l = String::new();
                    if reader.read_line(&mut l).unwrap() == 0 || l == "\r\n" {
                        break;
                    }
                    header.push_str(&l);
                }
                assert!(
                    header
                        .to_lowercase()
                        .contains("authorization: bearer dummy")
                );
                let mut data = vec![
                    0;
                    header
                        .to_lowercase()
                        .lines()
                        .find_map(|x| x.strip_prefix("content-length: ")?.parse().ok())
                        .unwrap_or(0)
                ];
                reader.read_exact(&mut data).unwrap();
                match i {
                    0 => assert_eq!(
                        serde_json::from_slice::<V>(&data).unwrap()["audio_url"],
                        "https://example.org/a.wav"
                    ),
                    1 | 2 => assert!(header.starts_with("GET /transcriptions/abc ")),
                    4 => {
                        assert!(header.starts_with("POST /tools/tts "));
                        let j = serde_json::from_slice::<V>(&data).unwrap();
                        assert_eq!(j["voice_id"], "stella");
                        assert_eq!(j["format"], "wav");
                    }
                    5 => {
                        assert!(header.starts_with("POST /tools/asr "));
                        assert!(header.contains("multipart/form-data"));
                        assert!(String::from_utf8_lossy(&data).contains("RIFF-test"));
                    }
                    6 => {
                        let j = serde_json::from_slice::<V>(&data).unwrap();
                        assert_eq!(
                            j["messages"][0]["content"][0]["input_audio"]["data"],
                            "https://example.org/a.wav"
                        );
                    }
                    _ => {
                        let j = serde_json::from_slice::<V>(&data).unwrap();
                        assert_eq!(j["speed"], 1.2);
                        assert_eq!(j["input"], "测试");
                    }
                }
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        let mut p = profile(&STT.replace("\"interval_seconds\":2", "\"interval_seconds\":1"));
        p.base = base;
        let recognized = p
            .run(json!({"audio_url":"https://example.org/a.wav"}))
            .await?;
        assert_eq!(recognized["text"], "你好");
        assert_eq!(recognized["characters"][1]["startMs"], 120);
        assert_eq!(recognized["durationMs"], 500);
        p.adapter = TTS.into();
        assert_eq!(
            p.run(json!({"text":"测试","speed":1.2})).await?["audio"],
            STANDARD.encode("RIFF-test")
        );
        for (idx, input, k, expected) in [
            (
                2,
                json!({"text":"测试"}),
                "audio",
                STANDARD.encode("RIFF-test"),
            ),
            (
                3,
                json!({"wav":STANDARD.encode("RIFF-test")}),
                "text",
                "转写".into(),
            ),
            (
                1,
                json!({"audio_url":"https://example.org/a.wav"}),
                "text",
                "百炼".into(),
            ),
        ] {
            let mut service = PLATFORMS[idx].instance();
            service.base = p.base.clone();
            service.key = p.key.clone();
            assert_eq!(service.run(input).await?[k], expected);
        }
        server.join().unwrap();
        Ok(())
    }
    #[cfg(windows)]
    #[test]
    fn encrypted_roundtrip() -> Result<()> {
        let mut cfg = Settings::default();
        cfg.profiles.push(profile(TTS));
        cfg.provider = Provider::ThirdPartyApi {
            service: "test".into(),
        };
        let mut encrypted = protect(&mut serde_json::to_vec(&cfg)?, true)?;
        assert!(!encrypted.windows(5).any(|x| x == b"dummy"));
        let decoded: Settings = serde_json::from_slice(&protect(&mut encrypted, false)?)?;
        assert!(decoded.provider == cfg.provider);
        assert_eq!(decoded.profiles[0].key, "dummy");
        Ok(())
    }
}
