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

enum Loaded {
    Config(Box<chat::Chat>),
    Pack(bool),
    Extracted(PathBuf),
    Document(Box<Document>),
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
                Ok(Loaded::Config(chat))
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
                    Ok(Loaded::Document(Box::new(
                        Document::open_desktop(&path)
                            .with_context(|| format!("无法打开工程：{}", path.display()))?,
                    )))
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
        let result = self
            .worker
            .take()
            .unwrap()
            .join()
            .map_err(|_| anyhow::anyhow!("启动线程异常结束"))??;
        match result {
            Loaded::Config(chat) => {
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
}
