//! A single latest-request mailbox. Only the worker owns the temporal renderer.
// The UI only uploads completed RGBA frames. Never submit background commands
//! on the window queue: surface reconfiguration requires that queue to be idle.
use super::disk::Disk;
use super::*;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Scene {
    pub root: PathBuf,
    pub project: V,
    pub scene: V,
    pub key: String,
    pub draft: bool,
    pub feedback: bool,
}
struct Job {
    epoch: u64,
    data: Arc<Scene>,
    time: Option<f32>,
    playing: bool,
}
pub struct NodeImage {
    pub size: [usize; 2],
    pub pixels: Vec<u8>,
}
struct Output {
    node: Option<NodeImage>,
    epoch: u64,
    key: String,
    image: (g::Buffer, u32),
    hits: Vec<Hit>,
    warning: String,
    quick: bool,
}
#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct Status {
    pub message: String,
    pub error: String,
    pub stats: (u64, usize, u64),
    pub restored: Option<u64>,
    pub busy: bool,
}
#[derive(Default)]
struct State {
    job: Option<Job>,
    output: Option<Output>,
    status: Status,
    stop: bool,
    clear: Option<bool>,
}
#[derive(Default)]
struct Mail {
    epoch: AtomicU64,
    inner: Mutex<State>,
}
impl Mail {
    fn current(&self, epoch: u64) -> bool {
        self.epoch.load(Ordering::Acquire) == epoch
    }
    fn update(&self, epoch: u64, f: impl FnOnce(&mut State)) {
        let mut state = self.inner.lock().unwrap();
        if self.current(epoch) {
            f(&mut state);
        }
    }
}
pub struct Worker {
    mail: Arc<Mail>,
    handle: thread::JoinHandle<()>,
    scene: Option<Arc<Scene>>,
    pub pending: bool,
    pub quick: bool,
    pub node: Option<NodeImage>,
    pub published: bool,
}
impl Drop for Worker {
    fn drop(&mut self) {
        let mut state = self.mail.inner.lock().unwrap();
        state.stop = true;
        self.mail.epoch.fetch_add(1, Ordering::Release);
        self.handle.thread().unpark();
    }
}
impl Worker {
    pub fn new(r: &Renderer, adapter: String) -> Result<Self> {
        Self::spawn(r, adapter, disk::directory())
    }
    fn spawn(r: &Renderer, adapter: String, dir: Option<PathBuf>) -> Result<Self> {
        let (w, h) = (r.target.width(), r.target.height());
        let mail = Arc::new(Mail::default());
        let inbox = mail.clone();
        let handle = thread::Builder::new()
            .name("feedback-preview".into())
            .spawn(move || {
                let (gpu, adapter) = match offscreen(w, h, &adapter) {
                    Ok(v) => v,
                    Err(e) => {
                        let mut state = inbox.inner.lock().unwrap();
                        state.status.error = format!("预览设备初始化失败 · {e}");
                        state.status.busy = false;
                        return;
                    }
                };
                let mut backend = Backend {
                    gpu,
                    key: String::new(),
                    disk: None,
                    dir,
                    adapter,
                };
                loop {
                    let (job, clear) = {
                        let mut s = inbox.inner.lock().unwrap();
                        if s.stop {
                            return;
                        }
                        (s.job.take(), s.clear.take())
                    };
                    if let Some(files) = clear {
                        backend.gpu.drop_checkpoints();
                        if files {
                            if let Some(dir) = backend.dir.as_ref() {
                                disk::clear(dir);
                            }
                            backend.disk = None;
                            backend.key.clear();
                        }
                    }
                    if let Some(job) = job {
                        backend.run(&inbox, job);
                    } else {
                        thread::park();
                    }
                }
            })?;
        Ok(Self {
            mail,
            handle,
            scene: None,
            pending: false,
            quick: false,
            node: None,
            published: false,
        })
    }
    pub fn request(
        &mut self,
        key: &str,
        make: impl FnOnce() -> Scene,
        time: Option<f32>,
        playing: bool,
    ) {
        let changed = self.scene.as_ref().is_none_or(|s| s.key != key);
        if changed {
            self.scene = Some(Arc::new(make()));
        }
        let mut state = self.mail.inner.lock().unwrap();
        let epoch = self.mail.epoch.fetch_add(1, Ordering::AcqRel) + 1;
        state.output = None;
        if changed || !playing {
            self.node = None;
            self.published = false;
        }
        if changed {
            state.status = Status::default();
        }
        state.status.busy = true;
        state.status.message.clear();
        self.pending = time.is_some();
        self.quick = false;

        state.job = Some(Job {
            epoch,
            data: self.scene.as_ref().unwrap().clone(),
            time,
            playing,
        });
        self.handle.thread().unpark();
    }
    pub fn clear(&mut self, files: bool) {
        let mut state = self.mail.inner.lock().unwrap();
        state.clear = Some(files || state.clear == Some(true));
        self.mail.epoch.fetch_add(1, Ordering::AcqRel);
        self.node = None;
        self.published = false;
        state.job = None;
        state.output = None;
        self.quick = false;
        state.status = Status::default();
        self.pending = false;
        self.handle.thread().unpark();
    }
    pub fn status(&self) -> Status {
        self.mail.inner.lock().unwrap().status.clone()
    }
    pub fn poll(&mut self, r: &mut Renderer) -> Status {
        let (out, mut status) = {
            let mut state = self.mail.inner.lock().unwrap();
            (state.output.take(), state.status.clone())
        };
        if !status.busy && out.is_none() {
            self.pending = false;
        }
        if self.handle.is_finished() {
            self.pending = false;
            status.busy = false;
            if status.error.is_empty() {
                status.error = "预览线程已停止，请重新扫描插件".into();
            }
        }
        if let Some(out) = out
            && self.mail.current(out.epoch)
            && self.scene.as_ref().is_some_and(|s| s.key == out.key)
        {
            // Keep the worker mapping alive through write_texture. Preserve row padding
            // rather than packing the frame into a second CPU allocation.
            let (buffer, stride) = out.image;
            let image = match buffer.slice(..).get_mapped_range() {
                Ok(image) => image,
                Err(e) => {
                    status.error = format!("预览映射失败 · {e}");
                    self.pending = false;
                    return status;
                }
            };
            r.queue.write_texture(
                r.target.as_image_copy(),
                &image,
                g::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: None,
                },
                r.target.size(),
            );
            self.node = out.node;
            self.published = true;
            r.hits = out.hits;
            r.warning = out.warning;
            self.quick = out.quick;
            self.pending = out.quick;
        }
        status
    }
}
fn offscreen(w: u32, h: u32, preferred: &str) -> Result<(Renderer, String)> {
    let (guard, instance) = super::offscreen_instance();
    let available = pollster::block_on(instance.enumerate_adapters(g::Backends::all()));
    let adapter = match available
        .into_iter()
        .find(|a| format!("{:?}", a.get_info()) == preferred)
    {
        Some(a) => a,
        None => pollster::block_on(instance.request_adapter(&Default::default()))?,
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default()))?;
    drop(guard);
    Ok((
        Renderer::new(device, queue, w, h),
        format!("{:?}", adapter.get_info()),
    ))
}
struct Backend {
    gpu: Renderer,
    key: String,
    disk: Option<Disk>,
    dir: Option<PathBuf>,
    adapter: String,
}
impl Backend {
    fn run(&mut self, mail: &Mail, job: Job) {
        let data = &job.data;
        let epoch = job.epoch;
        self.gpu.inspect = data.draft;
        let fps = n(&data.project["meta"], "fps", 25.).clamp(1., 240.);
        let end = (length(&data.scene) * fps / 1000.).ceil().max(1.) as u64 - 1;
        if self.key != data.key {
            if data.draft {
                // A wire or slider edit does not invalidate the decoded media.
                self.gpu.playback = Default::default();
                self.gpu.filters.history.clear();
            } else {
                self.gpu.clear();
            }
            self.gpu.warning.clear();
            self.key = data.key.clone();
            self.disk = None;
            // An external decoder can change independently of the application.
            // Do not restore or persist feedback derived from video sprites.
            if data.feedback
                && !super::video::project_has_video(&data.project)
                && !data.draft
                && let Some(dir) = self.dir.clone()
            {
                mail.update(epoch, |s| s.status.message = "正在核对反馈缓存".into());
                match Disk::open(
                    dir,
                    &data.root,
                    &data.project,
                    &data.scene,
                    &self.gpu,
                    &self.adapter,
                ) {
                    Ok(d) => self.disk = Some(d),
                    Err(e) => {
                        mail.update(epoch, |s| s.status.error = format!("仅使用内存缓存 · {e}"))
                    }
                }
            }
        }
        if !mail.current(epoch) {
            return;
        }
        if let Some(time) = job.time {
            let f = evaluate_with(
                &data.root,
                &data.project,
                &data.scene,
                time,
                false,
                self.gpu.registry(),
            );
            if self.gpu.has_feedback(&f) {
                let target = temporal::tick(time, fps);
                if data.draft
                    && !job.playing
                    && target > fps as u64
                    && self.gpu.playback.cursor.is_none()
                {
                    // Immediate draft only. Never seed checkpoints with provisional output.
                    self.gpu.filters.history.clear();
                    self.gpu.draw(&data.root, &data.project, &f);
                    self.publish(mail, &job, true);
                    self.gpu.filters.history.clear();
                    if !mail.current(epoch) {
                        return;
                    }
                }
                if !self.range(mail, &job, target, fps, false) {
                    return;
                }
            } else {
                self.gpu.filters.history.clear();
                self.gpu.draw(&data.root, &data.project, &f);
            }
            if !mail.current(epoch) {
                return;
            }
            self.publish(mail, &job, false);
        }
        if data.feedback && !data.draft && !job.playing && self.gpu.warning.is_empty() {
            // Do not race a scrub or commit speculative frames over a requested image.
            thread::park_timeout(Duration::from_millis(150));
            if mail.current(epoch) && self.gpu.playback.cursor != Some(end) {
                self.range(mail, &job, end, fps, true);
            }
        }
        mail.update(epoch, |s| {
            s.status.busy = false;
            s.status.message.clear();
            let (_, count, bytes) = self.gpu.feedback_stats();
            s.status.stats.1 = count;
            s.status.stats.2 = bytes;
        });
    }
    fn publish(&mut self, mail: &Mail, job: &Job, quick: bool) {
        let data = &job.data;
        if let Some(time) = job.time {
            self.gpu
                .compose_transition(&data.root, &data.project, &data.scene, time);
        }
        let r = &self.gpu;
        if !mail.current(job.epoch) {
            return;
        }
        let image = match r.map_texture(&r.target) {
            Ok(image) => image,
            Err(e) => {
                mail.update(job.epoch, |s| {
                    s.status.error = format!("预览读回失败 · {e}")
                });
                return;
            }
        };
        if !mail.current(job.epoch) {
            return;
        }
        let node = if let Some(t) = &r.inspected {
            match r.read_texture(t) {
                Ok(pixels) => Some(NodeImage {
                    size: [t.width() as usize, t.height() as usize],
                    pixels,
                }),
                Err(err) => {
                    mail.update(job.epoch, |s| {
                        s.status.error = format!("节点读回失败 · {err}")
                    });
                    None
                }
            }
        } else {
            None
        };
        mail.update(job.epoch, |s| {
            s.output = Some(Output {
                node,
                epoch: job.epoch,
                key: job.data.key.clone(),
                image,
                hits: r.hits.clone(),
                warning: r.warning.clone(),
                quick,
            });
            if !quick {
                s.status.stats = r.feedback_stats();
                s.status.message.clear();
            }
        });
    }
    fn range(&mut self, mail: &Mail, job: &Job, target: u64, fps: f32, warm: bool) -> bool {
        let data = &job.data;
        let epoch = job.epoch;
        let r = &mut self.gpu;
        let Some(mut start) = r
            .playback
            .seek(data.key.clone(), target, &mut r.filters.history)
        else {
            return true;
        };
        if let Some(disk) = &mut self.disk
            && let Some((next, history)) = disk.restore(r, start, target)
        {
            r.filters.history = history;
            start = next;
            mail.update(epoch, |s| s.status.restored = Some(next));
        }
        let interval = fps.round() as u64;
        for i in start..=target {
            // Finish one step even if superseded during restore, so live history
            // and its cursor always describe the same point in time.
            let f = evaluate_with(
                &data.root,
                &data.project,
                &data.scene,
                i as f32 * 1000. / fps,
                false,
                r.registry(),
            );
            r.draw(&data.root, &data.project, &f);
            if !r.warning.is_empty() {
                r.playback = Default::default();
                r.filters.history.clear();
                if warm {
                    mail.update(epoch, |s| s.status.error = r.warning.clone());
                }
                return true;
            }
            r.playback.remember(i, target, interval, &r.filters.history);
            if !mail.current(epoch) {
                return false;
            }
            if i == start || i % 5 == 0 {
                mail.update(epoch, |s| {
                    s.status.message = format!(
                        "{} · {} / {} 帧",
                        if warm { "后台预热" } else { "定位中" },
                        i + 1,
                        target + 1
                    )
                });
            }
            if ((i + 1).is_multiple_of(interval * 5) || i + 1 == interval)
                && let Some(disk) = &mut self.disk
                && let Err(err) = disk.save(r, i + 1)
            {
                mail.update(epoch, |s| {
                    s.status.error = format!("磁盘缓存不可用 · {err}")
                });
                self.disk = None;
            }
            if i % 4 == 0 && i < target {
                let _ = r.device.poll(g::PollType::wait_indefinitely());
                if warm {
                    thread::sleep(Duration::from_millis(2));
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    fn wait(w: &mut Worker, r: &mut Renderer) -> Status {
        let start = Instant::now();
        loop {
            let status = w.poll(r);
            assert!(status.error.is_empty(), "{}", status.error);
            assert!(
                start.elapsed() < Duration::from_secs(90),
                "{}",
                status.message
            );
            if !status.busy && !w.pending {
                return status;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
    // Optional local comparison. Alternate order and drain the receiving queue so
    // deferred transfers are included. No timing thresholds in correctness tests.
    #[test]
    fn transfer_parity() -> Result<()> {
        let measure = std::env::var_os("ANIMATION_AGENT_TRANSFER_BENCH").is_some();
        let source = Renderer::headless(1280, 720)?;
        let dest = Renderer::headless(1280, 720)?;
        for (w, h) in [(320, 180), (1280, 720)] {
            let src = texture(&source.device, w, h);
            let dst = texture(&dest.device, w, h);
            let data: Vec<_> = (0..w * h * 4)
                .map(|i| (i.wrapping_mul(13) >> 3) as u8)
                .collect();
            let layout = g::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: None,
            };
            source
                .queue
                .write_texture(src.as_image_copy(), &data, layout, src.size());
            let mut samples = [Vec::new(), Vec::new()];
            for i in 0..if measure { 35 } else { 1 } {
                for kind in [i % 2, 1 - i % 2] {
                    let start = Instant::now();
                    if kind == 0 {
                        let packed = source.read_texture(&src)?;
                        dest.queue
                            .write_texture(dst.as_image_copy(), &packed, layout, dst.size());
                    } else {
                        let (buffer, stride) = source.map_texture(&src)?;
                        let image = buffer.slice(..).get_mapped_range()?;
                        dest.queue.write_texture(
                            dst.as_image_copy(),
                            &image,
                            g::TexelCopyBufferLayout {
                                bytes_per_row: Some(stride),
                                ..layout
                            },
                            dst.size(),
                        );
                    }
                    dest.queue.submit([]);
                    dest.device.poll(g::PollType::wait_indefinitely())?;
                    if i >= 5 {
                        samples[kind].push(start.elapsed().as_micros());
                    }
                    if i == 0 {
                        assert!(dest.read_texture(&dst)? == data);
                    }
                }
            }
            if measure {
                for (name, mut times) in ["packed", "mapped"].into_iter().zip(samples) {
                    times.sort_unstable();
                    eprintln!(
                        "{w}x{h} {name} n=30 p50={}us p95={}us",
                        times[14], times[28]
                    );
                }
            }
        }
        Ok(())
    }
    #[test]
    fn plugin_node_inspection_survives_slot_reuse() -> Result<()> {
        let catalog = crate::effects::snapshot();
        let fx = catalog
            .plugins
            .values()
            .find(|p| p.id.ends_with(".node_lab"))
            .unwrap();
        let mut q = fx.params();
        q["nodes"] = json!([
            {"id":"a","inputs":["source"],"op":4,"amount":1,"width":7,"height":5},
            {"id":"b","inputs":["a"],"op":4,"amount":1},
            {"id":"c","inputs":["b"],"op":0,"width":7,"height":5},
            {"id":"d","inputs":["c","@previous"],"op":1,"amount":0.5}
        ]);
        assert_eq!(fx.graph.plan(&q["nodes"])?.slots, [0, 1, 0]);
        q["_inspectPass"] = json!(0);
        let s = json!({"setup":{"camera":{"x":0,"y":0,"width":16,"height":16},"objects":[
            {"type":"prop","id":"red","width":16,"height":16,"color":"#ff0000",
             "animations":{"a":{"tracks":[{"trackType":"effect","effectParams":q}]}},"initialAnimations":[{"name":"a"}]}
        ]}});
        let mut gpu = Renderer::headless(16, 16)?;
        gpu.draw_scene(Path::new("."), &V::Null, &s, 80., false);
        let expected = gpu.pixels()?;
        assert!(gpu.inspected.is_none());
        gpu.clear();
        gpu.inspect = true;
        gpu.draw_scene(Path::new("."), &V::Null, &s, 80., false);
        let t = gpu.inspected.as_ref().context("缺少中间纹理")?;
        assert_eq!((t.width(), t.height()), (7, 5));
        assert!(
            gpu.read_texture(t)?
                .chunks_exact(4)
                .all(|p| p == [0, 255, 255, 255])
        );
        assert_eq!(gpu.pixels()?, expected);
        Ok(())
    }
    #[test]
    fn plugin_async_warm_restart_seek_and_fallback() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples")
            .canonicalize()?;
        let mut p = crate::package::read(&root.join("post-feedback.aaproj"))?;
        p["episodes"][0]["scenes"][0]["script"][0]["duration"] = json!(5400);
        let scene = &p["episodes"][0]["scenes"][0];
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().to_owned();
        let new_scene = || Scene {
            key: "original".into(),
            root: root.clone(),
            project: p.clone(),
            scene: scene.clone(),
            draft: false,
            feedback: true,
        };
        let mut screen = Renderer::headless(48, 27)?;
        let mut worker = Worker::spawn(&screen, "test".into(), Some(dir.clone()))?;
        worker.request("original", new_scene, None, false);
        wait(&mut worker, &mut screen);
        drop(worker);
        let checkpoints = || {
            std::fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "aafb"))
                .collect::<Vec<_>>()
        };
        assert_eq!(checkpoints().len(), 2);
        let t = 128. * 40.;
        screen.draw_scene(&root, &p, scene, t, false);
        let expected = screen.pixels()?;
        screen.clear();
        let mut worker = Worker::spawn(&screen, "test".into(), Some(dir.clone()))?;
        worker.request("original", new_scene, Some(t), true);
        let status = wait(&mut worker, &mut screen);
        assert_eq!(status.restored, Some(125));
        assert_eq!(status.stats.0, 4);
        assert_eq!(screen.pixels()?, expected);
        drop(worker);
        let latest = checkpoints().into_iter().max().unwrap();
        std::fs::write(&latest, b"truncated")?;
        let mut worker = Worker::spawn(&screen, "test".into(), Some(dir.clone()))?;
        worker.request("original", new_scene, Some(t), true);
        let status = wait(&mut worker, &mut screen);
        assert_eq!(status.restored, Some(25));
        assert_eq!(status.stats.0, 104);
        assert_eq!(screen.pixels()?, expected);
        let before = checkpoints().len();
        let draft = || {
            let mut d = Scene {
                key: "draft".into(),
                draft: true,
                ..new_scene()
            };
            d.scene["setup"]["objects"][1]["animations"]["a"]["tracks"][0]["effectParams"]["_inspectPass"] =
                json!(0);
            d
        };
        worker.request("draft", draft, Some(10000.), false);
        worker.request("draft", draft, Some(t), false);
        wait(&mut worker, &mut screen);
        assert_eq!(screen.pixels()?, expected);
        let node = worker.node.as_ref().context("未获取单节点纹理")?;
        assert_eq!(node.size, [320, 180]);
        assert!(node.pixels.chunks_exact(4).any(|p| p[3] > 0));
        assert!(node.pixels.chunks_exact(4).any(|p| p[3] == 0));
        assert_eq!(checkpoints().len(), before);
        worker.request("draft", draft, Some(15000.), false);
        worker.request("draft", draft, Some(0.), false);
        wait(&mut worker, &mut screen);
        let actual = screen.pixels()?;
        assert_ne!(actual, expected);
        screen.draw_scene(&root, &p, scene, 0., false);
        assert_eq!(actual, screen.pixels()?);
        let other = dir.join("ignore.aafb");
        std::fs::write(&other, b"unrelated")?;
        disk::clear(&dir);
        assert_eq!(checkpoints(), vec![other]);
        Ok(())
    }
}
