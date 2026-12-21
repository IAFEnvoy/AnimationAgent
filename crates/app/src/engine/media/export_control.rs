use super::*;
use std::{
    io,
    process::{Child, ChildStdin, ExitStatus},
    sync::{Mutex, atomic::AtomicBool},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExportStage {
    Prepare,
    Audio,
    Encoder,
    Frames,
    Finalize,
    Publish,
}

#[derive(Clone, Debug)]
pub(crate) struct ExportProgress {
    pub stage: ExportStage,
    pub scene: Option<usize>,
    pub scenes: usize,
    pub done: u64,
    pub frames: u64,
    pub codec: Option<Encoder>,
    pub fallback: bool,
    pub elapsed: Duration,
    pub eta: Option<Duration>,
}

struct State {
    progress: ExportProgress,
    started: Instant,
    stage_started: Instant,
}

pub(crate) struct ExportControl {
    cancelled: AtomicBool,
    percent: Arc<AtomicU32>,
    state: Mutex<State>,
}
impl ExportControl {
    pub fn new(percent: Arc<AtomicU32>) -> Self {
        let now = Instant::now();
        Self {
            cancelled: AtomicBool::new(false),
            percent,
            state: Mutex::new(State {
                started: now,
                stage_started: now,
                progress: ExportProgress {
                    stage: ExportStage::Prepare,
                    scene: None,
                    scenes: 0,
                    done: 0,
                    frames: 0,
                    codec: None,
                    fallback: false,
                    elapsed: Duration::ZERO,
                    eta: None,
                },
            }),
        }
    }
    pub fn cancel(&self) {
        // Serialize with publication. Once the file is published, cancellation
        // is for the rest of the queue, not for the completed file.
        let _state = self.state.lock().unwrap();
        self.cancelled.store(true, Ordering::Release);
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
    pub(super) fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            return Err(ExportCancelled.into());
        }
        Ok(())
    }
    pub fn snapshot(&self) -> ExportProgress {
        let state = self.state.lock().unwrap();
        let mut p = state.progress.clone();
        p.elapsed = state.started.elapsed();
        if p.stage == ExportStage::Frames && p.done > 0 && p.done < p.frames {
            let remaining = state.stage_started.elapsed().as_secs_f64()
                * (p.frames - p.done) as f64
                / p.done as f64;
            p.eta = Duration::try_from_secs_f64(remaining).ok();
        }
        p
    }
    pub(super) fn begin(&self) {
        let mut state = self.state.lock().unwrap();
        state.started = Instant::now();
        state.stage_started = state.started;
        let p = &mut state.progress;
        p.stage = ExportStage::Prepare;
        p.scenes = 0;
        p.scene = None;
        p.frames = 0;
        p.done = 0;
        p.codec = None;
        p.fallback = false;
        self.percent.store(0, Ordering::Relaxed);
    }
    pub(super) fn totals(&self, scenes: usize, frames: u64) {
        let mut state = self.state.lock().unwrap();
        state.progress.scenes = scenes;
        state.progress.frames = frames;
    }
    pub(super) fn stage(&self, stage: ExportStage) {
        let mut state = self.state.lock().unwrap();
        state.progress.stage = stage;
        state.stage_started = Instant::now();
    }
    pub(super) fn encode(&self, codec: Encoder, fallback: bool) {
        let mut state = self.state.lock().unwrap();
        state.progress.stage = ExportStage::Encoder;
        state.progress.codec = Some(codec);
        state.progress.fallback = fallback;
        state.progress.done = 0;
        state.progress.scene = None;
        self.percent.store(0, Ordering::Relaxed);
    }
    pub(super) fn scene(&self, scene: Option<usize>) {
        self.state.lock().unwrap().progress.scene = scene;
    }
    pub(super) fn frame(&self, scene: usize, done: u64) {
        let mut state = self.state.lock().unwrap();
        let p = &mut state.progress;
        p.scene = Some(scene);
        p.done = done;
        self.percent.store(p.percent() as u32, Ordering::Relaxed);
    }
    pub(super) fn publish(&self, staged: &Path, dest: &Path) -> Result<u64> {
        let bytes = fs::metadata(staged)?.len();
        ensure!(bytes > 0, "编码器未生成视频文件");
        let temp = tempfile::TempPath::try_from_path(staged)?;
        let _state = self.state.lock().unwrap();
        self.check()?;
        temp.persist_noclobber(dest)
            .with_context(|| format!("无法保存到 {}（不会覆盖已有文件）", dest.display()))?;
        self.percent.store(100, Ordering::Relaxed);
        Ok(bytes)
    }
}
impl ExportProgress {
    pub fn percent(&self) -> u64 {
        if self.frames == 0 {
            return 0;
        }
        // A complete stream of frames is not a published file yet.
        (self.done.saturating_mul(100) / self.frames).min(99)
    }
}

#[derive(Debug)]
pub(crate) struct ExportCancelled;
impl std::fmt::Display for ExportCancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("已取消导出")
    }
}
impl std::error::Error for ExportCancelled {}

#[derive(Clone, Debug)]
pub(crate) struct ExportReport {
    pub codec: Encoder,
    pub bytes: u64,
    pub frames: u64,
    pub elapsed: Duration,
    pub video_seconds: f64,
}

// FFmpeg can stop consuming the pipe while encoding or finalizing. The watcher
// owns the child, so cancellation can still kill and reap it during a blocked
// frame write, and before the worker drops its scratch directory.
pub(super) struct EncoderProcess {
    pub input: Option<ChildStdin>,
    abort: Arc<AtomicBool>,
    watcher: Option<JoinHandle<io::Result<ExitStatus>>>,
}
impl EncoderProcess {
    pub fn spawn(cmd: &mut Command, control: Arc<ExportControl>) -> Result<Self> {
        control.check()?;
        let mut child = Reap(cmd.stdin(Stdio::piped()).spawn()?);
        let input = child.0.stdin.take();
        let abort = Arc::new(AtomicBool::new(false));
        let flag = abort.clone();
        let watcher = thread::Builder::new()
            .name("export-encoder".into())
            .spawn(move || {
                loop {
                    if flag.load(Ordering::Acquire) || control.is_cancelled() {
                        let _ = child.0.kill();
                        return child.0.wait();
                    }
                    if let Some(status) = child.0.try_wait()? {
                        return Ok(status);
                    }
                    thread::park_timeout(Duration::from_millis(25));
                }
            })?;
        Ok(Self {
            input,
            abort,
            watcher: Some(watcher),
        })
    }
    fn join(&mut self) -> Result<ExitStatus> {
        self.input.take();
        let watcher = self.watcher.take().context("编码进程已经结束")?;
        watcher.thread().unpark();
        watcher
            .join()
            .map_err(|_| anyhow::anyhow!("编码进程监控异常结束"))?
            .context("等待编码进程")
    }
    pub fn finish(mut self) -> Result<ExitStatus> {
        self.join()
    }
}
impl Drop for EncoderProcess {
    fn drop(&mut self) {
        if self.watcher.is_some() {
            self.abort.store(true, Ordering::Release);
            let _ = self.join();
        }
    }
}
struct Reap(Child);
impl Drop for Reap {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}
