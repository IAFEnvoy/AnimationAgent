//! Timeline audio waveform lane.
//!
//! Decoding never happens on the UI thread. Peaks are built off-thread as one
//! min/max pair per 256 sample frames, aggregated in power-of-two levels, and
//! cached by source version, sample rate, channel policy and algorithm version.
//! Column sampling always merges min/max; averages would hide short spikes.

#[cfg(test)]
use anyhow::Context;
use anyhow::{Result, anyhow, ensure};
use egui::{Align2, Color32, FontId, Rect, Stroke, Ui, pos2, vec2};

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU32, Ordering},
    },
    thread,
    time::{Duration, Instant, UNIX_EPOCH},
};

const BLOCK_FRAMES: usize = 256;
const ALGORITHM_VERSION: u32 = 1;
const CHANNELS: Channels = Channels::Peak;
const MAX_JOBS: usize = 2;
const CACHE_BUDGET_BYTES: usize = 64 * 1024 * 1024;
const CACHE_MAX_ENTRIES: usize = 64;
const PCM_BLOCK_FRAMES: usize = 4096;
const PCM_CAPTURE_BLOCKS: u64 = 256;
const PCM_CACHE_BUDGET_BYTES: usize = 32 * 1024 * 1024;
const PCM_CACHE_MAX_BLOCKS: usize = 1024;
const RETRY_DELAY: Duration = Duration::from_secs(3);
const SILENCE_THRESHOLD: f32 = 0.01;
const WAVE_COLOR: Color32 = Color32::from_rgb(96, 168, 236);
const WAVE_SILENT: Color32 = Color32::from_rgb(42, 70, 99);
const PENDING_FILL: Color32 = Color32::from_rgb(48, 83, 121);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct SourceVersion {
    path: PathBuf,
    bytes: u64,
    modified_ns: u128,
}

impl SourceVersion {
    fn of(path: &Path) -> Option<Self> {
        let metadata = fs::metadata(path).ok()?;
        let modified_ns = match metadata.modified().ok()?.duration_since(UNIX_EPOCH) {
            Ok(delta) => delta.as_nanos(),
            Err(_) => 0,
        };
        Some(Self {
            path: path.to_path_buf(),
            bytes: metadata.len(),
            modified_ns,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Channels {
    /// Keep the per-frame minimum and maximum across channels, so opposite
    /// polarity in two channels cannot cancel a peak.
    Peak,
    /// Average channels to mono. This is the alternative channel policy; a
    /// different policy is a different cache key.
    #[cfg(test)]
    Mono,
}

impl Channels {
    fn frame_peak(self, left: f32, right: f32) -> Peak {
        let left = if left.is_finite() { left } else { 0.0 };
        let right = if right.is_finite() { right } else { 0.0 };
        match self {
            Self::Peak => Peak {
                min: left.min(right),
                max: left.max(right),
            },
            #[cfg(test)]
            Self::Mono => {
                let sample = (left + right) * 0.5;
                Peak {
                    min: sample,
                    max: sample,
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Peak {
    min: f32,
    max: f32,
}

impl Default for Peak {
    fn default() -> Self {
        Self::EMPTY
    }
}
impl Peak {
    const EMPTY: Self = Self {
        min: f32::INFINITY,
        max: f32::NEG_INFINITY,
    };

    fn is_empty(self) -> bool {
        !(self.min <= self.max)
    }

    fn merge(&mut self, other: Self) {
        if other.is_empty() {
            return;
        }
        self.min = self.min.min(other.min);
        self.max = self.max.max(other.max);
    }
}

#[derive(Default)]
struct PeakBuilder {
    base: Vec<Peak>,
    current: Peak,
    count: usize,
    frames: usize,
}

impl PeakBuilder {
    fn push(&mut self, peak: Peak) {
        self.frames += 1;
        self.current.merge(peak);
        self.count += 1;
        if self.count == BLOCK_FRAMES {
            self.flush();
        }
    }

    fn flush(&mut self) {
        if self.count > 0 {
            self.base.push(self.current);
            self.current = Peak::EMPTY;
            self.count = 0;
        }
    }

    fn finish(mut self) -> (Vec<Peak>, usize) {
        self.flush();
        (self.base, self.frames)
    }
}

#[derive(Debug)]
struct PeakSet {
    sample_rate: u32,
    frames: usize,
    /// Level 0 is one min/max pair per 256 sample frames. Every following
    /// level merges adjacent pairs from the previous level.
    levels: Vec<Vec<Peak>>,
}

impl PeakSet {
    fn from_base(base: Vec<Peak>, frames: usize, sample_rate: u32) -> Self {
        let mut levels = Vec::new();
        if !base.is_empty() {
            levels.push(base);
            while levels.last().is_some_and(|level| level.len() > 1) {
                let previous = levels.last().expect("level exists");
                let mut next = Vec::with_capacity(previous.len().div_ceil(2));
                for pair in previous.chunks(2) {
                    let mut peak = pair[0];
                    if let Some(&other) = pair.get(1) {
                        peak.merge(other);
                    }
                    next.push(peak);
                }
                levels.push(next);
            }
        }
        Self {
            sample_rate,
            frames,
            levels,
        }
    }

    fn bytes(&self) -> usize {
        self.levels
            .iter()
            .map(|level| level.len() * std::mem::size_of::<Peak>())
            .sum()
    }

    fn merge_frames(&self, from: u64, to: u64) -> Option<Peak> {
        if self.frames == 0 || self.sample_rate == 0 || from >= to {
            return None;
        }
        let total = self.frames as u64;
        let from = from.min(total) as usize;
        let to = to.min(total) as usize;
        if to <= from {
            return None;
        }
        let first = from / BLOCK_FRAMES;
        let last = (to - 1) / BLOCK_FRAMES;
        self.merge_blocks(first, last)
    }

    fn merge_blocks(&self, mut first: usize, mut last: usize) -> Option<Peak> {
        let base = self.levels.first()?;
        if base.is_empty() || first > last {
            return None;
        }
        last = last.min(base.len() - 1);
        if first > last {
            return None;
        }
        let mut peak = Peak::EMPTY;
        while first <= last {
            // A level must fit the remaining range and start on its block boundary.
            let level = first.trailing_zeros().min((last - first + 1).ilog2()) as usize;
            let entry = *self.levels.get(level)?.get(first >> level)?;
            peak.merge(entry);
            first += 1usize << level;
        }
        (!peak.is_empty()).then_some(peak)
    }
}

fn frame_span(
    sample_rate: u32,
    duration_secs: f32,
    offset_secs: f32,
    width: f32,
    from_px: f32,
    to_px: f32,
    total_frames: usize,
) -> (u64, u64) {
    if sample_rate == 0
        || !duration_secs.is_finite()
        || duration_secs <= 0.0
        || !offset_secs.is_finite()
        || width <= 0.0
        || !from_px.is_finite()
        || !to_px.is_finite()
    {
        return (0, 0);
    }
    let rate = f64::from(sample_rate);
    let duration = f64::from(duration_secs);
    let offset = f64::from(offset_secs);
    let width = f64::from(width);
    let start = offset + duration * (f64::from(from_px) / width);
    let end = offset + duration * (f64::from(to_px) / width);
    let total = total_frames as f64;
    // Round away f32 timestamp noise at exact sample boundaries.
    let snap = |v: f64| {
        if (v - v.round()).abs() < (v.abs() * f32::EPSILON as f64).min(0.01) {
            v.round()
        } else {
            v
        }
    };
    let first = snap(start * rate).floor().clamp(0.0, total) as u64;
    let last = snap(end * rate).ceil().clamp(0.0, total) as u64;
    (first, last)
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct WaveKey {
    source: SourceVersion,
    sample_rate: u32,
    channels: Channels,
    algorithm: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct RequestKey {
    source: SourceVersion,
    channels: Channels,
    algorithm: u32,
}

impl RequestKey {
    fn wave_key(&self, sample_rate: u32) -> WaveKey {
        WaveKey {
            source: self.source.clone(),
            sample_rate,
            channels: self.channels,
            algorithm: self.algorithm,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum JobId {
    Peaks(RequestKey),
    Details {
        request: RequestKey,
        first: u64,
        last: u64,
    },
}

impl JobId {
    fn request(&self) -> &RequestKey {
        match self {
            Self::Peaks(request) | Self::Details { request, .. } => request,
        }
    }
}

struct CacheEntry {
    data: Arc<PeakSet>,
    used: u64,
    bytes: usize,
}

struct WaveCache {
    entries: HashMap<WaveKey, CacheEntry>,
    bytes: usize,
    budget: usize,
    max_entries: usize,
    clock: u64,
}

impl WaveCache {
    fn new(budget: usize, max_entries: usize) -> Self {
        Self {
            entries: HashMap::new(),
            bytes: 0,
            budget,
            max_entries,
            clock: 0,
        }
    }

    fn get(&mut self, key: &WaveKey) -> Option<Arc<PeakSet>> {
        self.clock = self.clock.wrapping_add(1);
        let entry = self.entries.get_mut(key)?;
        entry.used = self.clock;
        Some(entry.data.clone())
    }

    fn insert(&mut self, key: WaveKey, data: Arc<PeakSet>) -> bool {
        let bytes = data.bytes();
        if bytes > self.budget {
            return false;
        }
        if let Some(old) = self.entries.remove(&key) {
            self.bytes = self.bytes.saturating_sub(old.bytes);
        }
        self.clock = self.clock.wrapping_add(1);
        self.entries.insert(
            key,
            CacheEntry {
                data,
                used: self.clock,
                bytes,
            },
        );
        self.bytes += bytes;
        self.evict();
        true
    }

    fn evict(&mut self) {
        while self.bytes > self.budget || self.entries.len() > self.max_entries {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some(entry) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(entry.bytes);
            }
        }
    }

    fn drop_stale(&mut self, path: &Path, current: &SourceVersion) {
        let mut removed = 0usize;
        self.entries.retain(|key, entry| {
            if key.source == *current || key.source.path.as_path() != path {
                true
            } else {
                removed = removed.saturating_add(entry.bytes);
                false
            }
        });
        self.bytes = self.bytes.saturating_sub(removed);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct PcmKey {
    wave: WaveKey,
    block: u64,
}

struct PcmEntry {
    frames: Arc<[Peak]>,
    used: u64,
    bytes: usize,
}

struct PcmCache {
    blocks: HashMap<PcmKey, PcmEntry>,
    bytes: usize,
    budget: usize,
    max_blocks: usize,
    clock: u64,
}

impl PcmCache {
    fn new(budget: usize, max_blocks: usize) -> Self {
        Self {
            blocks: HashMap::new(),
            bytes: 0,
            budget,
            max_blocks,
            clock: 0,
        }
    }

    #[cfg(test)]
    fn get(&mut self, key: &PcmKey) -> Option<Arc<[Peak]>> {
        self.clock = self.clock.wrapping_add(1);
        let entry = self.blocks.get_mut(key)?;
        entry.used = self.clock;
        Some(entry.frames.clone())
    }

    fn insert(&mut self, key: PcmKey, frames: Arc<[Peak]>) -> bool {
        let bytes = frames.len() * std::mem::size_of::<Peak>();
        if bytes > self.budget {
            return false;
        }
        if let Some(old) = self.blocks.remove(&key) {
            self.bytes = self.bytes.saturating_sub(old.bytes);
        }
        self.clock = self.clock.wrapping_add(1);
        self.blocks.insert(
            key,
            PcmEntry {
                frames,
                used: self.clock,
                bytes,
            },
        );
        self.bytes += bytes;
        self.evict();
        true
    }

    fn evict(&mut self) {
        while self.bytes > self.budget || self.blocks.len() > self.max_blocks {
            let Some(oldest) = self
                .blocks
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some(entry) = self.blocks.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(entry.bytes);
            }
        }
    }

    fn snapshot(&mut self, wave: &WaveKey, first: u64, last: u64) -> Option<Vec<Arc<[Peak]>>> {
        if last < first {
            return None;
        }
        let mut result = Vec::with_capacity((last - first + 1) as usize);
        self.clock = self.clock.wrapping_add(1);
        let tick = self.clock;
        for block in first..=last {
            let key = PcmKey {
                wave: wave.clone(),
                block,
            };
            let entry = self.blocks.get_mut(&key)?;
            entry.used = tick;
            result.push(entry.frames.clone());
        }
        Some(result)
    }

    fn first_missing(&self, wave: &WaveKey, first: u64, last: u64) -> Option<u64> {
        (first..=last).find(|block| {
            !self.blocks.contains_key(&PcmKey {
                wave: wave.clone(),
                block: *block,
            })
        })
    }

    fn drop_stale(&mut self, path: &Path, current: &SourceVersion) {
        let mut removed = 0usize;
        self.blocks.retain(|key, entry| {
            if key.wave.source == *current || key.wave.source.path.as_path() != path {
                true
            } else {
                removed = removed.saturating_add(entry.bytes);
                false
            }
        });
        self.bytes = self.bytes.saturating_sub(removed);
    }
}

struct Job {
    progress: Arc<AtomicU32>,
}

struct Failure {
    message: String,
    retry_at: Instant,
}

struct Store {
    cache: WaveCache,
    details: PcmCache,
    hints: HashMap<RequestKey, u32>,
    jobs: HashMap<JobId, Job>,
    failures: HashMap<JobId, Failure>,
}

impl Store {
    fn new() -> Self {
        Self {
            cache: WaveCache::new(CACHE_BUDGET_BYTES, CACHE_MAX_ENTRIES),
            details: PcmCache::new(PCM_CACHE_BUDGET_BYTES, PCM_CACHE_MAX_BLOCKS),
            hints: HashMap::new(),
            jobs: HashMap::new(),
            failures: HashMap::new(),
        }
    }

    fn lookup(&mut self, request: &RequestKey) -> Option<Arc<PeakSet>> {
        let sample_rate = *self.hints.get(request)?;
        self.cache.get(&request.wave_key(sample_rate))
    }

    fn prune_stale(&mut self, path: &Path, current: &SourceVersion) {
        self.hints.retain(|request, _| {
            request.source == *current || request.source.path.as_path() != path
        });
        self.failures.retain(|id, _| {
            let request = id.request();
            request.source == *current || request.source.path.as_path() != path
        });
    }
}

fn store() -> &'static Arc<Mutex<Store>> {
    static STORE: OnceLock<Arc<Mutex<Store>>> = OnceLock::new();
    STORE.get_or_init(|| Arc::new(Mutex::new(Store::new())))
}

#[derive(Default)]
struct JobView {
    progress: Option<u32>,
    failure: Option<String>,
    retry: Option<Duration>,
    queued: bool,
}

fn pending_job(state: &mut Store, id: &JobId, now: Instant) -> Option<JobView> {
    if let Some(failure) = state.failures.get(id) {
        if now < failure.retry_at {
            return Some(JobView {
                failure: Some(failure.message.clone()),
                retry: Some(failure.retry_at.saturating_duration_since(now)),
                ..Default::default()
            });
        }
        state.failures.remove(id);
    }
    if let Some(job) = state.jobs.get(id) {
        return Some(JobView {
            progress: Some(job.progress.load(Ordering::Relaxed)),
            ..Default::default()
        });
    }
    None
}

fn ensure_peak_job(
    store: &Arc<Mutex<Store>>,
    ctx: &egui::Context,
    request: &RequestKey,
    path: &Path,
    expected_secs: f32,
    now: Instant,
) -> JobView {
    let mut state = store.lock().unwrap_or_else(|err| err.into_inner());
    let id = JobId::Peaks(request.clone());
    if let Some(view) = pending_job(&mut state, &id, now) {
        return view;
    }
    if state.jobs.len() >= MAX_JOBS {
        return JobView {
            queued: true,
            ..Default::default()
        };
    }
    let progress = Arc::new(AtomicU32::new(0));
    state.jobs.insert(
        id.clone(),
        Job {
            progress: progress.clone(),
        },
    );
    let worker_store = store.clone();
    let worker_ctx = ctx.clone();
    let worker_request = request.clone();
    let worker_path = path.to_path_buf();
    let channels = request.channels;
    let worker_progress = progress.clone();
    let spawned = thread::Builder::new()
        .name("waveform-peaks".into())
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                decode_audio(
                    &worker_path,
                    DecodeMode::Peaks,
                    channels,
                    expected_secs,
                    worker_progress,
                )
            }));
            let result = match result {
                Ok(result) => result,
                Err(_) => Err(anyhow!("波形线程异常退出")),
            };
            finish_peak_job(&worker_store, &worker_request, result);
            worker_ctx.request_repaint();
        });
    if let Err(err) = spawned {
        state.jobs.remove(&id);
        let message = format!("无法启动波形任务：{err}");
        state.failures.insert(
            id,
            Failure {
                message: message.clone(),
                retry_at: now + RETRY_DELAY,
            },
        );
        return JobView {
            failure: Some(message),
            retry: Some(RETRY_DELAY),
            ..Default::default()
        };
    }
    JobView {
        progress: Some(0),
        ..Default::default()
    }
}

fn ensure_detail_job(
    store: &Arc<Mutex<Store>>,
    ctx: &egui::Context,
    request: &RequestKey,
    path: &Path,
    first: u64,
    last: u64,
    expected_secs: f32,
    now: Instant,
) -> JobView {
    let mut state = store.lock().unwrap_or_else(|err| err.into_inner());
    let id = JobId::Details {
        request: request.clone(),
        first,
        last,
    };
    if let Some(view) = pending_job(&mut state, &id, now) {
        return view;
    }
    if state.jobs.len() >= MAX_JOBS {
        return JobView {
            queued: true,
            ..Default::default()
        };
    }
    let progress = Arc::new(AtomicU32::new(0));
    state.jobs.insert(
        id.clone(),
        Job {
            progress: progress.clone(),
        },
    );
    let worker_store = store.clone();
    let worker_ctx = ctx.clone();
    let worker_id = id.clone();
    let worker_path = path.to_path_buf();
    let channels = request.channels;
    let worker_progress = progress.clone();
    let spawned = thread::Builder::new()
        .name("waveform-detail".into())
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                decode_audio(
                    &worker_path,
                    DecodeMode::Blocks { first, last },
                    channels,
                    expected_secs,
                    worker_progress,
                )
            }));
            let result = match result {
                Ok(result) => result,
                Err(_) => Err(anyhow!("波形线程异常退出")),
            };
            finish_detail_job(&worker_store, &worker_id, result);
            worker_ctx.request_repaint();
        });
    if let Err(err) = spawned {
        state.jobs.remove(&id);
        let message = format!("无法启动波形任务：{err}");
        state.failures.insert(
            id,
            Failure {
                message: message.clone(),
                retry_at: now + RETRY_DELAY,
            },
        );
        return JobView {
            failure: Some(message),
            retry: Some(RETRY_DELAY),
            ..Default::default()
        };
    }
    JobView {
        progress: Some(0),
        ..Default::default()
    }
}

fn finish_peak_job(store: &Arc<Mutex<Store>>, request: &RequestKey, result: Result<Decoded>) {
    let mut state = store.lock().unwrap_or_else(|err| err.into_inner());
    let id = JobId::Peaks(request.clone());
    state.jobs.remove(&id);
    let now = Instant::now();
    match result {
        Ok(Decoded::Peaks(data)) => {
            let sample_rate = data.sample_rate;
            let bytes = data.bytes();
            if state
                .cache
                .insert(request.wave_key(sample_rate), Arc::new(data))
            {
                state.hints.insert(request.clone(), sample_rate);
                state.failures.remove(&id);
            } else {
                state.failures.insert(
                    id,
                    Failure {
                        message: format!("波形超出缓存上限（{bytes} 字节）"),
                        retry_at: now + RETRY_DELAY,
                    },
                );
            }
        }
        Ok(Decoded::Blocks { .. }) => {
            state.failures.insert(
                id,
                Failure {
                    message: "波形解码结果类型异常".into(),
                    retry_at: now + RETRY_DELAY,
                },
            );
        }
        Err(err) => {
            state.failures.insert(
                id,
                Failure {
                    message: format!("{err:#}"),
                    retry_at: now + RETRY_DELAY,
                },
            );
        }
    }
}

fn finish_detail_job(store: &Arc<Mutex<Store>>, id: &JobId, result: Result<Decoded>) {
    let mut state = store.lock().unwrap_or_else(|err| err.into_inner());
    state.jobs.remove(id);
    let request = id.request().clone();
    let now = Instant::now();
    match result {
        Ok(Decoded::Blocks {
            sample_rate,
            blocks,
        }) if !blocks.is_empty() => {
            let wave = request.wave_key(sample_rate);
            for (block, frames) in blocks {
                if frames.is_empty() {
                    continue;
                }
                state.details.insert(
                    PcmKey {
                        wave: wave.clone(),
                        block,
                    },
                    Arc::from(frames),
                );
            }
            state.failures.remove(id);
        }
        Ok(Decoded::Blocks { .. }) => {
            state.failures.insert(
                id.clone(),
                Failure {
                    message: "未获取到局部音频".into(),
                    retry_at: now + RETRY_DELAY,
                },
            );
        }
        Ok(Decoded::Peaks(_)) => {
            state.failures.insert(
                id.clone(),
                Failure {
                    message: "波形解码结果类型异常".into(),
                    retry_at: now + RETRY_DELAY,
                },
            );
        }
        Err(err) => {
            state.failures.insert(
                id.clone(),
                Failure {
                    message: format!("{err:#}"),
                    retry_at: now + RETRY_DELAY,
                },
            );
        }
    }
}

#[derive(Clone, Copy)]
enum DecodeMode {
    Peaks,
    Blocks { first: u64, last: u64 },
}

enum Decoded {
    Peaks(PeakSet),
    Blocks {
        sample_rate: u32,
        blocks: Vec<(u64, Vec<Peak>)>,
    },
}

struct Capture {
    first: u64,
    last: u64,
    current: Option<(u64, Vec<Peak>)>,
    blocks: Vec<(u64, Vec<Peak>)>,
}

impl Capture {
    fn new(first: u64, last: u64) -> Self {
        Self {
            first,
            last,
            current: None,
            blocks: Vec::new(),
        }
    }

    fn push(&mut self, frame: usize, peak: Peak) {
        let block = (frame / PCM_BLOCK_FRAMES) as u64;
        if block < self.first || block > self.last {
            return;
        }
        if self
            .current
            .as_ref()
            .is_some_and(|(current, _)| *current != block)
        {
            self.flush();
        }
        if self.current.is_none() {
            self.current = Some((block, Vec::with_capacity(PCM_BLOCK_FRAMES)));
        }
        let full = if let Some((_, frames)) = &mut self.current {
            frames.push(peak);
            frames.len() == PCM_BLOCK_FRAMES
        } else {
            false
        };
        if full {
            self.flush();
        }
    }

    fn flush(&mut self) {
        if let Some((block, frames)) = self.current.take()
            && !frames.is_empty()
        {
            self.blocks.push((block, frames));
        }
    }
}

struct Accumulator {
    mode: DecodeMode,
    channels: Channels,
    builder: Option<PeakBuilder>,
    capture: Option<Capture>,
    rate: u32,
    frames: usize,
    expected_secs: f32,
    progress: Arc<AtomicU32>,
}

impl Accumulator {
    fn new(
        mode: DecodeMode,
        channels: Channels,
        expected_secs: f32,
        progress: Arc<AtomicU32>,
    ) -> Self {
        Self {
            mode,
            channels,
            builder: matches!(mode, DecodeMode::Peaks).then(PeakBuilder::default),
            capture: match mode {
                DecodeMode::Peaks => None,
                DecodeMode::Blocks { first, last } => Some(Capture::new(first, last)),
            },
            rate: 0,
            frames: 0,
            expected_secs,
            progress,
        }
    }

    fn push(&mut self, data: &[f32], rate: u32) -> Result<()> {
        ensure!(rate > 0 && data.len().is_multiple_of(2), "音频数据格式无效");
        if self.rate == 0 {
            self.rate = rate;
        } else {
            ensure!(self.rate == rate, "音频采样率发生变化");
        }
        for pair in data.chunks_exact(2) {
            let peak = self.channels.frame_peak(pair[0], pair[1]);
            if let Some(builder) = &mut self.builder {
                builder.push(peak);
            }
            if let Some(capture) = &mut self.capture {
                capture.push(self.frames, peak);
            }
            self.frames += 1;
        }
        if self.frames.is_multiple_of(1024) {
            self.report_progress(false);
        }
        Ok(())
    }

    fn report_progress(&self, done: bool) {
        if done {
            self.progress.store(100, Ordering::Relaxed);
            return;
        }
        if self.rate == 0 || !self.expected_secs.is_finite() || self.expected_secs <= 0.0 {
            return;
        }
        let expected = self.expected_secs * self.rate as f32;
        if expected > 0.0 {
            let percent = ((self.frames as f32 / expected) * 99.0).clamp(0.0, 99.0) as u32;
            self.progress.store(percent, Ordering::Relaxed);
        }
    }

    fn finish(self) -> Result<Decoded> {
        ensure!(self.rate > 0, "音频采样率无效");
        ensure!(self.frames > 0, "解码器未返回音频数据");
        self.report_progress(true);
        let rate = self.rate;
        let mode = self.mode;
        match mode {
            DecodeMode::Peaks => {
                let builder = self.builder.ok_or_else(|| anyhow!("解码模式异常"))?;
                let (base, frames) = builder.finish();
                ensure!(frames > 0, "解码器未返回音频数据");
                Ok(Decoded::Peaks(PeakSet::from_base(base, frames, rate)))
            }
            DecodeMode::Blocks { .. } => {
                let blocks = match self.capture {
                    Some(mut capture) => {
                        capture.flush();
                        capture.blocks
                    }
                    None => Vec::new(),
                };
                Ok(Decoded::Blocks {
                    sample_rate: rate,
                    blocks,
                })
            }
        }
    }
}

fn decode_audio(
    path: &Path,
    mode: DecodeMode,
    channels: Channels,
    expected_secs: f32,
    progress: Arc<AtomicU32>,
) -> Result<Decoded> {
    let mut accumulator = Accumulator::new(mode, channels, expected_secs, progress);
    if crate::media::video::is_supported_path(path)
        && let Ok(exe) = crate::media::video_audio_executable()
    {
        let result = crate::media::video::audio_window(&exe, path, 0., None, |data, rate| {
            accumulator.push(data, rate)
        });
        if result.is_ok() || accumulator.frames > 0 {
            result?;
            return accumulator.finish();
        }
    }
    crate::media::stream_decode(path, &mut |data, rate| accumulator.push(data, rate))?;
    accumulator.finish()
}

#[derive(Clone)]
struct DetailSnapshot {
    first_block: u64,
    blocks: Vec<Arc<[Peak]>>,
}

fn sample_detail(snapshot: &DetailSnapshot, from: u64, to: u64) -> Option<Peak> {
    if from >= to {
        return None;
    }
    let first_frame = from as usize;
    let last_frame = (to - 1) as usize;
    let first_block = (first_frame / PCM_BLOCK_FRAMES) as u64;
    let last_block = (last_frame / PCM_BLOCK_FRAMES) as u64;
    let mut peak = Peak::EMPTY;
    for block in first_block..=last_block {
        let index = block.checked_sub(snapshot.first_block)? as usize;
        let frames = snapshot.blocks.get(index)?;
        let start = if block == first_block {
            first_frame % PCM_BLOCK_FRAMES
        } else {
            0
        };
        let end = if block == last_block {
            (last_frame % PCM_BLOCK_FRAMES) + 1
        } else {
            PCM_BLOCK_FRAMES
        };
        let start = start.min(frames.len());
        let end = end.min(frames.len());
        if start < end {
            for sample in &frames[start..end] {
                peak.merge(*sample);
            }
        }
    }
    (!peak.is_empty()).then_some(peak)
}

fn detail_snapshot(
    store: &Arc<Mutex<Store>>,
    ctx: &egui::Context,
    data: &PeakSet,
    request: &RequestKey,
    path: &Path,
    rect: Rect,
    clip: Rect,
    duration_secs: f32,
    offset_secs: f32,
) -> Option<DetailSnapshot> {
    let width = rect.width();
    if width <= 1.0 || data.sample_rate == 0 {
        return None;
    }
    let samples_per_pixel = duration_secs * data.sample_rate as f32 / width;
    if !samples_per_pixel.is_finite() || samples_per_pixel >= BLOCK_FRAMES as f32 {
        return None;
    }
    let visible = rect.intersect(clip);
    let left = (visible.left() - rect.left()).max(0.0);
    let right = (visible.right() - rect.left()).min(width);
    if right <= left {
        return None;
    }
    let columns = width.ceil().max(1.0) as u32;
    let first_column = (left.floor() as u32).min(columns.saturating_sub(1));
    let last_column = (right.ceil() as u32).min(columns);
    if last_column <= first_column {
        return None;
    }
    let (from_frame, to_frame) = frame_span(
        data.sample_rate,
        duration_secs,
        offset_secs,
        width,
        first_column as f32,
        last_column as f32,
        data.frames,
    );
    if to_frame <= from_frame {
        return None;
    }
    let first_block = from_frame / PCM_BLOCK_FRAMES as u64;
    let last_block = (to_frame - 1) / PCM_BLOCK_FRAMES as u64;
    if last_block - first_block + 1 > PCM_CAPTURE_BLOCKS {
        return None;
    }
    let wave = request.wave_key(data.sample_rate);
    let mut state = store.lock().unwrap_or_else(|err| err.into_inner());
    if let Some(blocks) = state.details.snapshot(&wave, first_block, last_block) {
        return Some(DetailSnapshot {
            first_block,
            blocks,
        });
    }
    let missing = state.details.first_missing(&wave, first_block, last_block);
    drop(state);
    if let Some(first) = missing {
        let last = last_block.min(first.saturating_add(PCM_CAPTURE_BLOCKS - 1));
        let view = ensure_detail_job(
            store,
            ctx,
            request,
            path,
            first,
            last,
            duration_secs,
            Instant::now(),
        );
        if let Some(retry) = view.retry {
            ctx.request_repaint_after(retry);
        }
        if view.progress.is_some() || view.queued {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
    }
    None
}

fn paint_waveform(
    ui: &Ui,
    rect: Rect,
    data: &PeakSet,
    duration_secs: f32,
    offset_secs: f32,
    detail: Option<&DetailSnapshot>,
    reverse: bool,
) {
    let width = rect.width();
    if width <= 1.0 || data.sample_rate == 0 {
        return;
    }
    let visible = rect.intersect(ui.clip_rect());
    let left = (visible.left() - rect.left()).max(0.0);
    let right = (visible.right() - rect.left()).min(width);
    if right <= left {
        return;
    }
    let columns = width.ceil().max(1.0) as u32;
    let first_column = (left.floor() as u32).min(columns.saturating_sub(1));
    let last_column = (right.ceil() as u32).min(columns);
    let painter = ui.painter().with_clip_rect(visible);
    let center = rect.center().y;
    let half_height = (rect.height() * 0.5 - 2.0).max(1.0);
    for column in first_column..last_column {
        let (left, right) = if reverse {
            (width - (column + 1) as f32, width - column as f32)
        } else {
            (column as f32, (column + 1) as f32)
        };
        let (from, to) = frame_span(
            data.sample_rate,
            duration_secs,
            offset_secs,
            width,
            left.max(0.),
            right.min(width),
            data.frames,
        );
        if to <= from {
            continue;
        }
        let Some(peak) = detail
            .and_then(|snapshot| sample_detail(snapshot, from, to))
            .or_else(|| data.merge_frames(from, to))
        else {
            continue;
        };
        let top = center - peak.max.clamp(-1.0, 1.0) * half_height;
        let bottom = center - peak.min.clamp(-1.0, 1.0) * half_height;
        let (top, bottom) = if bottom - top < 1.0 {
            let middle = (top + bottom) * 0.5;
            (middle - 0.5, middle + 0.5)
        } else {
            (top, bottom)
        };
        let amplitude = peak.min.abs().max(peak.max.abs());
        let color = if amplitude < SILENCE_THRESHOLD {
            WAVE_SILENT
        } else {
            WAVE_COLOR
        };
        let x = rect.left() + column as f32 + 0.5;
        painter.line_segment([pos2(x, top), pos2(x, bottom)], Stroke::new(1.0, color));
    }
}

fn paint_pending(ui: &Ui, rect: Rect, view: &JobView) {
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
    painter.rect_filled(rect, 2.0, PENDING_FILL);
    if let Some(message) = &view.failure {
        let label = if message.chars().count() > 24 {
            "波形不可用"
        } else {
            message.as_str()
        };
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(10.0),
            Color32::from_rgb(216, 188, 188),
        );
        return;
    }
    if let Some(progress) = view.progress {
        let fraction = progress.min(100) as f32 / 100.0;
        let height = 3.0;
        let bar = Rect::from_min_size(
            pos2(rect.left() + 1.0, rect.bottom() - height - 1.0),
            vec2((rect.width() - 2.0).max(0.0) * fraction, height),
        );
        painter.rect_filled(bar, 1.0, WAVE_COLOR);
        if rect.width() >= 86.0 {
            painter.text(
                pos2(rect.left() + 4.0, rect.center().y),
                Align2::LEFT_CENTER,
                format!("波形 {progress}%"),
                FontId::proportional(10.0),
                Color32::from_rgb(214, 228, 242),
            );
        }
    } else if view.queued && rect.width() >= 86.0 {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "等待波形…",
            FontId::proportional(10.0),
            Color32::from_rgb(214, 228, 242),
        );
    }
}

fn paint_unavailable(ui: &Ui, rect: Rect) {
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
    painter.rect_filled(rect, 2.0, PENDING_FILL);
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        "音频不可用",
        FontId::proportional(10.0),
        Color32::from_rgb(216, 188, 188),
    );
}

/// Paint the waveform lane for one script block. `duration_secs` is the block
/// duration in seconds, matching the timeline's millisecond-to-pixel mapping.
/// The function returns immediately while decoding and repaints when the
/// worker finishes.
pub(super) fn paint(
    ui: &Ui,
    rect: Rect,
    root: &std::path::Path,
    block: &serde_json::Value,
    duration_secs: f32,
) {
    if rect.width() <= 1.0 || rect.height() <= 1.0 {
        return;
    }
    let visible = rect.intersect(ui.clip_rect());
    if visible.width() <= 0.0 || visible.height() <= 0.0 {
        return;
    }
    if !duration_secs.is_finite() || duration_secs <= 0.0 {
        return;
    }
    let url = block["ttsConfig"]["audioPath"].as_str().unwrap_or_default();
    let offset_ms = block["ttsConfig"]["_offsetMs"]
        .as_f64()
        .or_else(|| block["_offsetMs"].as_f64())
        .unwrap_or(0.0);
    let offset_secs = if offset_ms.is_finite() {
        (offset_ms / 1000.0) as f32
    } else {
        0.0
    };
    paint_source(ui, rect, root, url, duration_secs, offset_secs, false);
}

pub(super) fn paint_source(
    ui: &Ui,
    rect: Rect,
    root: &Path,
    url: &str,
    duration_secs: f32,
    offset_secs: f32,
    reverse: bool,
) {
    if url.is_empty() || !ui.is_rect_visible(rect) {
        return;
    }
    let path = match crate::render::resolve(root, url) {
        Ok(path) => path,
        Err(_) => {
            paint_unavailable(ui, rect);
            return;
        }
    };
    let Some(source) = SourceVersion::of(&path) else {
        paint_pending(
            ui,
            rect,
            &JobView {
                queued: true,
                ..Default::default()
            },
        );
        ui.ctx().request_repaint_after(Duration::from_millis(250));
        return;
    };
    let request = RequestKey {
        source: source.clone(),
        channels: CHANNELS,
        algorithm: ALGORITHM_VERSION,
    };
    let store = store();
    let ctx = ui.ctx().clone();
    let data = {
        let mut state = store.lock().unwrap_or_else(|err| err.into_inner());
        let data = state.lookup(&request);
        if data.is_none() {
            state.cache.drop_stale(&path, &source);
            state.details.drop_stale(&path, &source);
            state.prune_stale(&path, &source);
        }
        data
    };
    if let Some(data) = data {
        // Request detail for the same mirrored region that will be painted.
        let mut clip = ui.clip_rect();
        if reverse {
            let sum = rect.left() + rect.right();
            (clip.min.x, clip.max.x) = (sum - clip.max.x, sum - clip.min.x);
        }
        let detail = detail_snapshot(
            store,
            &ctx,
            &data,
            &request,
            &path,
            rect,
            clip,
            duration_secs,
            offset_secs,
        );
        paint_waveform(
            ui,
            rect,
            &data,
            duration_secs,
            offset_secs,
            detail.as_ref(),
            reverse,
        );
        return;
    }
    let view = ensure_peak_job(store, &ctx, &request, &path, duration_secs, Instant::now());
    if let Some(retry) = view.retry {
        ctx.request_repaint_after(retry);
    }
    if view.progress.is_some() || view.queued {
        ctx.request_repaint_after(Duration::from_millis(50));
    }
    paint_pending(ui, rect, &view);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(path: &str, bytes: u64, modified_ns: u128) -> SourceVersion {
        SourceVersion {
            path: PathBuf::from(path),
            bytes,
            modified_ns,
        }
    }

    fn request(path: &str) -> RequestKey {
        RequestKey {
            source: version(path, 1, 1),
            channels: CHANNELS,
            algorithm: ALGORITHM_VERSION,
        }
    }

    fn peaks_from_pcm(sample_rate: u32, pcm: &[f32], channels: Channels) -> PeakSet {
        let mut builder = PeakBuilder::default();
        for frame in pcm.chunks_exact(2) {
            builder.push(channels.frame_peak(frame[0], frame[1]));
        }
        let (base, frames) = builder.finish();
        PeakSet::from_base(base, frames, sample_rate)
    }

    fn flat_set(sample_rate: u32, frames: usize) -> PeakSet {
        peaks_from_pcm(sample_rate, &vec![0.0; frames * 2], Channels::Peak)
    }

    #[test]
    fn pyramid_range_matches_base_scan_for_misaligned_and_partial_ranges() {
        let base: Vec<_> = (0..37)
            .map(|i| Peak {
                min: -((i * 17 % 37) as f32),
                max: (i * 23 % 37) as f32,
            })
            .collect();
        let set = PeakSet::from_base(base.clone(), 36 * BLOCK_FRAMES + 1, 48_000);
        for first in 0..base.len() + 2 {
            let mut expected = Peak::EMPTY;
            for last in first..base.len() + 2 {
                if let Some(&entry) = base.get(last) {
                    expected.merge(entry);
                }
                assert_eq!(
                    set.merge_blocks(first, last),
                    (!expected.is_empty()).then_some(expected),
                    "blocks {first}..={last}",
                );
            }
        }
    }

    fn build_wav(sample_rate: u32, frames: &[(f32, f32)]) -> Vec<u8> {
        let data_len = (frames.len() * 4) as u32;
        let mut bytes = Vec::with_capacity(44 + data_len as usize);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        bytes.extend_from_slice(&(sample_rate * 4).to_le_bytes());
        bytes.extend_from_slice(&4u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        for &(left, right) in frames {
            for sample in [left, right] {
                let value = (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        bytes
    }

    #[test]
    fn pcm_is_split_into_256_frame_extrema() {
        let frames = 600usize;
        let mut pcm = vec![0.0f32; frames * 2];
        pcm[10 * 2] = -0.9;
        pcm[10 * 2 + 1] = 0.1;
        pcm[512..1024].fill(0.2); // strictly positive second block
        pcm[300 * 2] = 0.8;
        pcm[300 * 2 + 1] = 0.2;
        let set = peaks_from_pcm(1000, &pcm, Channels::Peak);
        assert_eq!(set.frames, 600);
        assert_eq!(set.levels[0].len(), 3);
        assert_eq!(set.levels[1].len(), 2);
        assert_eq!(set.levels[2].len(), 1);
        assert!((set.levels[0][0].min + 0.9).abs() < 1e-6);
        assert!((set.levels[0][0].max - 0.1).abs() < 1e-6);
        assert!((set.levels[0][1].min - 0.2).abs() < 1e-6);
        assert!((set.levels[0][1].max - 0.8).abs() < 1e-6);
        let merged = set.merge_frames(0, 600).expect("merged");
        assert!((merged.min + 0.9).abs() < 1e-6);
        assert!((merged.max - 0.8).abs() < 1e-6);
    }

    #[test]
    fn level_aggregation_keeps_extrema_not_average() {
        let set = PeakSet::from_base(
            vec![
                Peak {
                    min: -1.0,
                    max: 0.2,
                },
                Peak { min: 0.1, max: 1.0 },
                Peak {
                    min: -0.3,
                    max: 0.3,
                },
            ],
            768,
            1000,
        );
        assert_eq!(set.levels[1].len(), 2);
        assert_eq!(set.levels[1][0].min, -1.0);
        assert_eq!(set.levels[1][0].max, 1.0);
        assert_eq!(set.levels[2].len(), 1);
        let merged = set.merge_frames(0, 768).expect("merged");
        assert_eq!(merged.min, -1.0);
        assert_eq!(merged.max, 1.0);
    }

    #[test]
    fn frame_window_uses_real_time_and_offset() {
        assert_eq!(frame_span(1000, 1.0, 0.2, 10.0, 0.0, 1.0, 2000), (200, 300));
        assert_eq!(
            frame_span(1000, 1.0, 0.0, 10.0, 9.0, 10.0, 2000),
            (900, 1000)
        );
        assert_eq!(frame_span(1000, 1.0, -0.1, 10.0, 0.0, 1.0, 2000), (0, 0));
        assert_eq!(frame_span(1000, 1.0, 0.0, 10.0, 0.0, 10.0, 500), (0, 500));
        assert_eq!(frame_span(0, 1.0, 0.0, 10.0, 0.0, 1.0, 500), (0, 0));
    }

    #[test]
    fn pixel_sampling_merges_min_max_not_average() {
        let set = PeakSet::from_base(
            vec![
                Peak {
                    min: -1.0,
                    max: 0.4,
                },
                Peak {
                    min: -0.4,
                    max: 1.0,
                },
            ],
            512,
            1000,
        );
        let peak = set.merge_frames(0, 512).expect("peak");
        assert_eq!(peak.min, -1.0);
        assert_eq!(peak.max, 1.0);
        assert_eq!(set.merge_frames(128, 384).expect("peak").max, 1.0);
        assert!(set.merge_frames(512, 700).is_none());
    }

    #[test]
    fn local_pcm_blocks_are_sampled_per_frame() {
        let mut frames = vec![Peak { min: 0.0, max: 0.0 }; PCM_BLOCK_FRAMES];
        frames[5] = Peak {
            min: -0.5,
            max: 0.25,
        };
        frames[2000] = Peak { min: 0.0, max: 0.9 };
        let snapshot = DetailSnapshot {
            first_block: 0,
            blocks: vec![Arc::from(frames)],
        };
        let local = sample_detail(&snapshot, 5, 6).expect("frame detail");
        assert_eq!(local.min, -0.5);
        assert_eq!(local.max, 0.25);
        let later = sample_detail(&snapshot, 2000, 2001).expect("frame detail");
        assert_eq!(later.max, 0.9);
        let window = sample_detail(&snapshot, 0, PCM_BLOCK_FRAMES as u64).expect("window");
        assert_eq!(window.min, -0.5);
        assert_eq!(window.max, 0.9);
    }

    #[test]
    fn cache_evicts_least_recently_used_entry() {
        let mut cache = WaveCache::new(24, 8);
        let keys: Vec<WaveKey> = (1..=4)
            .map(|sample_rate| WaveKey {
                source: version("voice.wav", 1, 1),
                sample_rate,
                channels: CHANNELS,
                algorithm: ALGORITHM_VERSION,
            })
            .collect();
        for (index, key) in keys.iter().take(3).enumerate() {
            assert!(cache.insert(key.clone(), Arc::new(flat_set(index as u32 + 1, 256))));
        }
        assert!(cache.get(&keys[0]).is_some());
        assert!(cache.insert(keys[3].clone(), Arc::new(flat_set(4, 256))));
        assert!(cache.get(&keys[0]).is_some());
        assert!(cache.get(&keys[1]).is_none());
        assert!(cache.get(&keys[2]).is_some());
        assert!(cache.get(&keys[3]).is_some());

        let mut bounded = WaveCache::new(1 << 20, 2);
        for rate in 1..=3 {
            let key = WaveKey {
                source: version("voice.wav", 1, 1),
                sample_rate: rate,
                channels: CHANNELS,
                algorithm: ALGORITHM_VERSION,
            };
            assert!(bounded.insert(key, Arc::new(flat_set(rate, 256))));
        }
        assert_eq!(bounded.entries.len(), 2);
    }

    #[test]
    fn pcm_cache_is_bounded_too() {
        let bytes = PCM_BLOCK_FRAMES * std::mem::size_of::<Peak>();
        let mut cache = PcmCache::new(bytes, 8);
        let wave = request("voice.wav").wave_key(1000);
        for block in 0..2 {
            let frames = vec![Peak { min: 0.0, max: 0.0 }; PCM_BLOCK_FRAMES];
            assert!(cache.insert(
                PcmKey {
                    wave: wave.clone(),
                    block,
                },
                Arc::from(frames)
            ));
        }
        assert!(
            cache
                .get(&PcmKey {
                    wave: wave.clone(),
                    block: 0
                })
                .is_none()
        );
        assert!(cache.get(&PcmKey { wave, block: 1 }).is_some());
    }

    #[test]
    fn cache_key_separates_rate_channel_and_algorithm() {
        let mut cache = WaveCache::new(1 << 20, 16);
        let source = version("voice.wav", 1, 1);
        let keys = [
            WaveKey {
                source: source.clone(),
                sample_rate: 1000,
                channels: Channels::Peak,
                algorithm: 1,
            },
            WaveKey {
                source: source.clone(),
                sample_rate: 2000,
                channels: Channels::Peak,
                algorithm: 1,
            },
            WaveKey {
                source: source.clone(),
                sample_rate: 1000,
                channels: Channels::Mono,
                algorithm: 1,
            },
            WaveKey {
                source,
                sample_rate: 1000,
                channels: Channels::Peak,
                algorithm: 2,
            },
        ];
        for (index, key) in keys.iter().enumerate() {
            assert!(cache.insert(key.clone(), Arc::new(flat_set(index as u32 + 1, 256))));
        }
        for key in &keys {
            assert!(cache.get(key).is_some());
        }
    }

    #[test]
    fn re_dub_drops_stale_source_version_and_hint() {
        let mut state = Store::new();
        let first = request("voice.wav");
        let mut old_key = first.wave_key(1000);
        old_key.source = version("voice.wav", 100, 1);
        assert!(
            state
                .cache
                .insert(old_key.clone(), Arc::new(flat_set(1000, 256)))
        );
        state.hints.insert(first.clone(), 1000);
        let current = version("voice.wav", 200, 2);
        state.prune_stale(Path::new("voice.wav"), &current);
        state.cache.drop_stale(Path::new("voice.wav"), &current);
        assert!(state.hints.is_empty());
        assert!(state.cache.get(&old_key).is_none());
        let rewritten = RequestKey {
            source: current,
            channels: CHANNELS,
            algorithm: ALGORITHM_VERSION,
        };
        assert!(state.lookup(&rewritten).is_none());
    }

    #[test]
    fn completed_peak_job_fills_cache_and_hint() {
        let store = Arc::new(Mutex::new(Store::new()));
        let request = request("voice.wav");
        let id = JobId::Peaks(request.clone());
        store
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .jobs
            .insert(
                id.clone(),
                Job {
                    progress: Arc::new(AtomicU32::new(0)),
                },
            );
        let data = peaks_from_pcm(1000, &vec![0.0f32; 512], Channels::Peak);
        finish_peak_job(&store, &request, Ok(Decoded::Peaks(data)));
        let mut state = store.lock().unwrap_or_else(|err| err.into_inner());
        assert!(!state.jobs.contains_key(&id));
        assert!(state.failures.is_empty());
        assert_eq!(state.hints.get(&request), Some(&1000));
        let cached = state.lookup(&request).expect("cached waveform");
        assert_eq!(cached.frames, 256);
        assert_eq!(cached.sample_rate, 1000);
    }

    #[test]
    fn failed_peak_job_records_retry_state() {
        let store = Arc::new(Mutex::new(Store::new()));
        let request = request("voice.wav");
        let id = JobId::Peaks(request.clone());
        finish_peak_job(&store, &request, Err(anyhow!("boom")));
        let mut state = store.lock().unwrap_or_else(|err| err.into_inner());
        let failure = state.failures.get(&id).expect("failure recorded");
        assert!(failure.retry_at > Instant::now());
        assert!(state.lookup(&request).is_none());
        assert!(!state.jobs.contains_key(&id));
    }

    #[test]
    fn completed_detail_job_fills_local_pcm_cache() {
        let store = Arc::new(Mutex::new(Store::new()));
        let request = request("voice.wav");
        let id = JobId::Details {
            request: request.clone(),
            first: 0,
            last: 0,
        };
        store
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .jobs
            .insert(
                id.clone(),
                Job {
                    progress: Arc::new(AtomicU32::new(0)),
                },
            );
        let mut frames = vec![Peak { min: 0.0, max: 0.0 }; PCM_BLOCK_FRAMES];
        frames[5] = Peak {
            min: -0.5,
            max: 0.25,
        };
        finish_detail_job(
            &store,
            &id,
            Ok(Decoded::Blocks {
                sample_rate: 1000,
                blocks: vec![(0, frames)],
            }),
        );
        let mut state = store.lock().unwrap_or_else(|err| err.into_inner());
        assert!(!state.jobs.contains_key(&id));
        assert!(state.failures.is_empty());
        let wave = request.wave_key(1000);
        let blocks = state.details.snapshot(&wave, 0, 0).expect("detail cached");
        let snapshot = DetailSnapshot {
            first_block: 0,
            blocks,
        };
        let local = sample_detail(&snapshot, 5, 6).expect("frame detail");
        assert_eq!(local.min, -0.5);
        assert_eq!(local.max, 0.25);
    }

    #[test]
    fn wav_decode_streams_peaks_and_detail_blocks() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("tone.wav");
        let frames: Vec<(f32, f32)> = (0..600)
            .map(|index| match index {
                10 => (-0.5, -0.5),
                300 => (0.75, 0.75),
                _ => (0.0, 0.0),
            })
            .collect();
        std::fs::write(&path, build_wav(1000, &frames))?;
        let progress = Arc::new(AtomicU32::new(0));
        let decoded = decode_audio(
            &path,
            DecodeMode::Peaks,
            Channels::Peak,
            0.6,
            progress.clone(),
        )?;
        let Decoded::Peaks(set) = decoded else {
            panic!("expected peaks");
        };
        assert_eq!(set.sample_rate, 1000);
        assert_eq!(set.frames, 600);
        assert_eq!(set.levels[0].len(), 3);
        assert!(set.levels[0][0].min <= -0.49);
        assert!(set.levels[0][1].max >= 0.74);
        assert_eq!(progress.load(Ordering::Relaxed), 100);

        let decoded = decode_audio(
            &path,
            DecodeMode::Blocks { first: 0, last: 0 },
            Channels::Peak,
            0.6,
            Arc::new(AtomicU32::new(0)),
        )?;
        let Decoded::Blocks { blocks, .. } = decoded else {
            panic!("expected blocks");
        };
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].0, 0);
        assert_eq!(blocks[0].1.len(), 600);
        Ok(())
    }

    #[test]
    fn waveform_job_runs_off_thread_and_fills_cache() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("voice.wav");
        let frames: Vec<(f32, f32)> = (0..600)
            .map(|index| match index {
                10 => (-0.5, -0.5),
                300 => (0.75, 0.75),
                _ => (0.0, 0.0),
            })
            .collect();
        std::fs::write(&path, build_wav(1000, &frames))?;
        let source = SourceVersion::of(&path).context("metadata")?;
        let request = RequestKey {
            source,
            channels: CHANNELS,
            algorithm: ALGORITHM_VERSION,
        };
        let store = Arc::new(Mutex::new(Store::new()));
        let ctx = egui::Context::default();
        let view = ensure_peak_job(&store, &ctx, &request, &path, 0.6, Instant::now());
        assert!(view.progress.is_some());
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let ready = store
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .lookup(&request)
                .is_some();
            if ready {
                break;
            }
            if Instant::now() >= deadline {
                panic!("波形任务未完成");
            }
            thread::sleep(Duration::from_millis(10));
        }
        let mut state = store.lock().unwrap_or_else(|err| err.into_inner());
        assert!(!state.jobs.contains_key(&JobId::Peaks(request.clone())));
        let cached = state.lookup(&request).expect("缓存命中");
        assert_eq!(cached.sample_rate, 1000);
        assert_eq!(cached.frames, 600);
        assert_eq!(cached.levels[0].len(), 3);
        Ok(())
    }
}
