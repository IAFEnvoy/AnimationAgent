use super::*;
use crate::project::share;
use std::{io::Write, thread::JoinHandle};

#[derive(Default)]
pub(super) struct Timings {
    log: Option<(std::fs::File, Instant)>,
    first: bool,
    ready: bool,
    previewed: bool,
}
impl Timings {
    pub(super) fn new() -> Self {
        let start = Instant::now();
        let log = std::env::var_os("ANIMATION_AGENT_STARTUP_LOG")
            .and_then(|path| {
                std::fs::OpenOptions::new()
                    .append(true)
                    .create(true)
                    .open(path)
                    .ok()
            })
            .map(|f| (f, start));
        let mut t = Self {
            log,
            ..Default::default()
        };
        t.mark("desktop_start");
        t
    }
    pub(super) fn mark(&mut self, name: &str) {
        if let Some((file, start)) = &mut self.log {
            let _ = writeln!(
                file,
                "pid={} unix_us={} desktop_us={} {name}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_micros(),
                start.elapsed().as_micros()
            );
        }
    }
    pub(super) fn first_ui(&mut self) {
        if !self.first {
            self.first = true;
            self.mark("first_ui");
        }
    }
    pub(super) fn interactive(&mut self) {
        if !self.ready {
            self.ready = true;
            self.mark("interactive");
        }
    }
    pub(super) fn preview(&mut self) {
        if !self.previewed {
            self.previewed = true;
            self.mark("preview_ready");
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Phase {
    Configuration,
    InspectPack,
    Unpack,
    Open,
    Failed,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Action {
    None,
    Retry,
    Welcome,
    Recovery,
    Copy,
}
pub(super) struct State<'a> {
    pub closing: bool,
    pub phase: Phase,
    pub elapsed: Duration,
    pub error: Option<&'a str>,
}

// Inventory only: never run an external executable or load a model during startup.
struct Inventory {
    summary: String,
    warning: Option<String>,
}
impl Inventory {
    fn check(dir: &Path, ffmpeg: Option<&Path>) -> Self {
        let mut warnings = Vec::new();
        let encoder = match ffmpeg {
            Some(path) if path.parent() == Some(dir.join("tools").as_path()) => "随附",
            Some(_) => "系统 PATH",
            None => {
                warnings.push("未找到 FFmpeg，视频功能受限。请修复安装或配置 PATH 后重启。");
                "缺失"
            }
        };
        let fonts = ["LXGWWenKai", "MaShanZheng", "ZCOOLQingKeHuangYou"]
            .iter()
            .filter(|name| dir.join(format!("fonts/{name}-Regular.ttf")).is_file())
            .count();
        if fonts != 3 && dir.join("fonts").is_dir() {
            warnings.push("随附字体不完整，缺失字体将回退。可重新安装完整版。");
        }
        // ai::catalog falls back to the embedded catalog without models.json.
        let inference = match (
            dir.join("infer.exe").is_file(),
            dir.join("onnxruntime.dll").is_file(),
        ) {
            (true, true) => "组件齐全（未加载模型）",
            (false, false) => "未安装",
            (true, false) => {
                warnings.push("本地推理缺少 onnxruntime.dll，请修复安装。在线服务不受影响。");
                "缺少 onnxruntime.dll"
            }
            (false, true) => {
                warnings.push("本地推理缺少 infer.exe，请修复安装。在线服务不受影响。");
                "缺少 infer.exe"
            }
        };
        Self {
            summary: format!(
                "FFmpeg：{encoder}（仅检查文件）\n随附字体：{fonts}/3（精简版使用系统字体）\n本地推理：{inference}"
            ),
            warning: (!warnings.is_empty()).then(|| warnings.join("\n")),
        }
    }
}

#[test]
fn inference_inventory_accepts_embedded_catalog_and_reports_missing_binaries() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let check = || Inventory::check(root, Some(Path::new("ffmpeg.exe")));
    std::fs::write(root.join("infer.exe"), [])?;
    assert!(check().warning.unwrap().contains("onnxruntime.dll"));
    std::fs::write(root.join("onnxruntime.dll"), [])?;
    assert!(check().warning.is_none() && check().summary.contains("组件齐全"));
    std::fs::write(root.join("models.json"), "[]")?;
    assert!(check().warning.is_none());
    std::fs::remove_file(root.join("infer.exe"))?;
    assert!(check().warning.unwrap().contains("infer.exe"));
    Ok(())
}

#[test]
fn optional_fonts_and_path_encoder_are_valid_on_lite() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let system = root.join("bin/ffmpeg.exe");
    let lite = Inventory::check(root, Some(&system));
    assert!(lite.warning.is_none() && lite.summary.contains("系统 PATH"));
    std::fs::create_dir(root.join("fonts"))?;
    let broken = Inventory::check(root, None).warning.unwrap();
    assert!(broken.contains("FFmpeg") && broken.contains("字体"));
    Ok(())
}

enum Loaded {
    Config(Box<chat::Chat>, Option<Inventory>),
    Pack(bool),
    Extracted(PathBuf),
    Document(Box<Document>),
}

pub(super) fn open_checked(path: &Path) -> Result<Document> {
    (|| -> Result<Document> {
        let doc = Document::open_desktop(path)?;
        recovery::validate_project_structure(&doc.p).context("工程结构完整性检查失败")?;
        Ok(doc)
    })()
    .with_context(|| format!("无法打开工程：{}", path.display()))
}

// Only one owned job at a time; a retry cannot receive an earlier attempt's result.
pub(super) struct Startup {
    path: Option<PathBuf>,
    phase: Phase,
    since: Instant,
    worker: Option<JoinHandle<Result<Loaded>>>,
    error: Option<String>,
    configured: bool,
    closing: bool,
}
impl Startup {
    pub(super) fn failed(&self) -> bool {
        self.error.is_some()
    }
    pub(super) fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            phase: Phase::Configuration,
            since: Instant::now(),
            worker: None,
            error: None,
            configured: false,
            closing: false,
        }
    }
    fn launch(
        &mut self,
        phase: Phase,
        work: impl FnOnce() -> Result<Loaded> + Send + 'static,
    ) -> Result<()> {
        ensure!(self.worker.is_none(), "启动任务尚未结束");
        self.phase = phase;
        self.since = Instant::now();
        self.worker = Some(
            std::thread::Builder::new()
                .name("aa-startup".into())
                .spawn(work)?,
        );
        Ok(())
    }
    fn start(&mut self, timings: &mut Timings) -> Result<bool> {
        if !self.configured {
            self.launch(Phase::Configuration, || {
                let mut chat = Box::<chat::Chat>::default();
                chat.init();
                let inventory = std::env::current_exe().ok().and_then(|path| {
                    let dir = path.parent()?;
                    Some(Inventory::check(
                        dir,
                        crate::engine::media::video_audio_executable()
                            .ok()
                            .as_deref(),
                    ))
                });
                Ok(Loaded::Config(chat, inventory))
            })?;
        } else if let Some(path) = self.path.clone() {
            if path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("aapack"))
            {
                self.launch(Phase::InspectPack, move || {
                    share::needs_base(&path).map(Loaded::Pack)
                })?;
            } else {
                timings.mark("document_start");
                self.launch(Phase::Open, move || {
                    open_checked(&path).map(|doc| Loaded::Document(Box::new(doc)))
                })?;
            }
        } else {
            return Ok(true);
        }
        Ok(false)
    }
    fn advance(&mut self, app: &mut Studio) -> Result<bool> {
        let Some(job) = self.worker.as_ref() else {
            return self.start(&mut app.timings);
        };
        if !job.is_finished() {
            return Ok(false);
        }
        let result = self.worker.take().unwrap().join().map_err(|panic| {
            let detail = panic
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| panic.downcast_ref::<&str>().copied())
                .unwrap_or("没有可显示的错误详情");
            anyhow::anyhow!("启动线程异常结束：{detail}")
        })??;
        match result {
            Loaded::Config(chat, inventory) => {
                if let Some(check) = inventory {
                    app.tools
                        .diagnostics
                        .push_str(&format!("\n{}", check.summary));
                    if let Some(warning) = check.warning {
                        app.notices.error(&warning);
                    }
                }
                app.chat = *chat;
                self.configured = true;
                app.timings.mark("config_ready");
            }
            Loaded::Pack(needs_base) => {
                let path = self.path.clone().context("缺少工程包路径")?;
                let Some((dest, base)) = sharing::extract_options(&path, needs_base)? else {
                    return Ok(true);
                };
                self.launch(Phase::Unpack, move || {
                    share::unpack(&path, &dest, base.as_deref()).map(Loaded::Extracted)
                })?;
                return Ok(false);
            }
            Loaded::Extracted(path) => self.path = Some(path),
            Loaded::Document(doc) => {
                app.timings.mark("document_loaded");
                app.install_document(*doc);
                return Ok(true);
            }
        }
        self.start(&mut app.timings)
    }
}
impl Studio {
    pub(super) fn poll_startup(&mut self, ui: &mut Ui) -> bool {
        let Some(mut boot) = self.startup.take() else {
            return false;
        };
        // Keep the editor DLL alive until any file operation has finished, even on close.
        if ui.input(|i| i.viewport().close_requested()) {
            if boot.worker.as_ref().is_some_and(|w| !w.is_finished()) {
                ui.ctx().send_viewport_cmd(e::ViewportCommand::CancelClose);

                boot.closing = true;
            } else {
                self.startup = Some(boot);
                return true;
            }
        }
        if boot.closing && boot.worker.as_ref().is_none_or(|w| w.is_finished()) {
            ui.ctx().send_viewport_cmd(e::ViewportCommand::Close);
            self.startup = Some(boot);
            return true;
        }
        if !boot.closing && boot.error.is_none() {
            match boot.advance(self) {
                Ok(true) => return false,
                Ok(false) => {}
                Err(err) => {
                    boot.phase = Phase::Failed;
                    boot.error = Some(format!("{err:#}"));
                    self.timings.mark("startup_failed");
                }
            }
        }
        let state = State {
            closing: boot.closing,
            phase: boot.phase,
            elapsed: boot.since.elapsed(),
            error: boot.error.as_deref(),
        };
        match startup_view::show(ui, state) {
            Action::Retry => {
                boot.error = None;
                ui.ctx().request_repaint();
            }
            Action::Welcome => {
                if !boot.configured {
                    self.chat.init();
                }
                ui.ctx().request_repaint();
                return true;
            }
            Action::Recovery => self.recovery.present(),
            Action::Copy => ui.ctx().copy_text(boot.error.clone().unwrap_or_default()),
            Action::None => {}
        }
        if boot.worker.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
        self.startup = Some(boot);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drive(boot: &mut Startup, app: &mut Studio) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !boot.advance(app)? {
            assert!(Instant::now() < deadline, "startup timed out");
            std::thread::yield_now();
        }
        Ok(())
    }

    #[test]
    fn empty_launch_initializes_config_without_document() -> Result<()> {
        let mut app = Studio::default();
        let mut boot = Startup::new(None);
        drive(&mut boot, &mut app)?;
        assert!(boot.configured && boot.worker.is_none() && app.doc.p.is_null());
        Ok(())
    }

    #[test]
    fn missing_and_broken_document_allow_retry_without_partial_install() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("启动测试.aaproj");
        let mut app = Studio::default();
        let mut boot = Startup::new(Some(path.clone()));
        assert!(drive(&mut boot, &mut app).is_err());
        assert!(boot.configured && boot.worker.is_none());
        std::fs::write(&path, b"bad project")?;
        assert!(drive(&mut boot, &mut app).is_err());
        assert!(app.doc.p.is_null());
        assert_eq!(std::fs::read(&path)?, b"bad project");
        std::fs::rename(&path, dir.path().join("broken"))?;
        create(&path)?;
        drive(&mut boot, &mut app)?;
        assert_eq!(app.doc.path, path.canonicalize()?);
        assert!(app.setup && !app.doc.dirty());
        Ok(())
    }

    #[test]
    fn startup_rejects_replacement_until_result_consumed() -> Result<()> {
        let mut boot = Startup::new(None);
        boot.launch(Phase::Open, || anyhow::bail!("original"))?;
        assert!(boot.launch(Phase::Unpack, || unreachable!()).is_err());
        assert_eq!(boot.phase, Phase::Open);
        assert_eq!(
            drive(&mut boot, &mut Studio::default())
                .unwrap_err()
                .to_string(),
            "original"
        );
        Ok(())
    }

    #[test]
    fn startup_rejects_duplicate_episode_ids_in_readable_legacy_project() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("duplicate.anime");
        let project = json!({"meta":{"version":"2.0.0"},"episodes":[
            {"id":"same","scenes":[]}, {"id":"same","scenes":[]}
        ]});
        let bytes = serde_json::to_vec(&project)?;
        std::fs::write(&path, &bytes)?;
        let mut app = Studio::default();
        let mut boot = Startup::new(Some(path.clone()));
        let err = drive(&mut boot, &mut app).unwrap_err();
        assert!(format!("{err:#}").contains("分集 ID 重复"));
        assert!(app.doc.p.is_null());
        assert_eq!(std::fs::read(&path)?, bytes);
        Ok(())
    }

    #[test]
    fn worker_panic_reports_details_and_allows_retry() -> Result<()> {
        let mut app = Studio::default();
        let mut boot = Startup::new(None);
        boot.launch(Phase::Configuration, || panic!("startup worker test"))?;
        let error = drive(&mut boot, &mut app).unwrap_err();
        assert!(error.to_string().contains("startup worker test"));
        assert!(boot.worker.is_none() && !boot.configured && app.doc.p.is_null());
        drive(&mut boot, &mut app)?;
        assert!(boot.configured);
        Ok(())
    }
}
