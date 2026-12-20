use super::POSES;
use crate::timeline::{arr, st};
use egui::{Id, TextureHandle, TextureOptions, Ui};
use image::RgbaImage;
use serde_json::{Value as V, json};
use std::{
    collections::{HashMap, HashSet, VecDeque, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::Duration,
};

const THUMB_POINTS: u32 = 72;
const THUMB_SIZE: f32 = THUMB_POINTS as f32;
const CARD_WIDTH: f32 = 90.;
const CARD_HEIGHT: f32 = 122.;
const LIST_HEIGHT: f32 = 44.;
const LIST_THUMB: f32 = 36.;
const CACHE_BUDGET: usize = 64 * 1024 * 1024;
const DECODE_WORKERS: usize = 2;
const READY_RESULTS: usize = 16;

const POSE_WORDS: &[&[&str]] = &[
    &[
        "待机", "静止", "静息", "休息", "默认", "自然", "常态", "放松", "复位", "rest", "silence",
        "resting", "neutral", "default", "idle", "relaxed",
    ],
    &[
        "张开", "张嘴", "张口", "开口", "打开", "微张", "半开", "open", "a", "ai", "ah", "opened",
        "opening",
    ],
    &[
        "横嘴",
        "张大",
        "大张",
        "咧开",
        "咧嘴",
        "拉宽",
        "宽阔",
        "wide",
        "e",
        "ee",
        "smile",
        "wider",
        "widest",
        "widened",
        "widening",
        "stretch",
        "stretched",
    ],
    &[
        "圆嘴", "圆", "圆形", "圆唇", "嘟嘴", "撅嘴", "噘嘴", "撮嘴", "哦", "喔", "欧", "round",
        "u", "rounded", "rounding", "circle", "circular", "pucker", "puckered", "o", "oh", "ooh",
        "oo",
    ],
    &[
        "闭嘴",
        "闭唇",
        "双唇闭合",
        "闭合",
        "闭口",
        "合拢",
        "合上",
        "紧闭",
        "抿嘴",
        "闭紧",
        "closed",
        "mbp",
        "m",
        "b",
        "p",
        "close",
        "shut",
        "sealed",
        "seal",
        "clench",
        "clenched",
        "pressed",
        "press",
    ],
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Confidence {
    High,
    Medium,
    Low,
    Tie,
}

impl Confidence {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::High => "高",
            Self::Medium => "中",
            Self::Low => "低",
            Self::Tie => "并列",
        }
    }

    fn rank(self) -> u8 {
        match self {
            Self::High => 3,
            Self::Medium => 2,
            Self::Low => 1,
            Self::Tie => 0,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct LayerCandidate {
    pub(crate) index: usize,
    pub(crate) path: String,
    pub(crate) matched: String,
    pub(crate) confidence: Confidence,
    pub(crate) frames: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct FrameCandidate {
    pub(crate) frame: usize,
    pub(crate) labels: Vec<String>,
    pub(crate) matched: Vec<String>,
    pub(crate) confidence: Confidence,
}

#[derive(Clone, Debug)]
pub(crate) struct PoseSuggestion {
    pub(crate) pose: usize,
    pub(crate) candidates: Vec<FrameCandidate>,
    pub(crate) confidence: Confidence,
}

#[derive(Clone, Debug)]
pub(crate) struct FrameEntry {
    pub(crate) number: usize,
    pub(crate) labels: Vec<String>,
    pub(crate) keyframe: bool,
    url: Option<String>,
    reason: &'static str,
}

#[derive(Clone)]
pub(crate) struct FrameSource {
    root: PathBuf,
    layer: String,
    pub(crate) layer_path: String,
    revision: String,
    state_key: String,
    pub(crate) entries: Vec<FrameEntry>,
}

impl FrameSource {
    pub(crate) fn new(
        root: &Path,
        project: &V,
        layer: &V,
        count: usize,
        scope: String,
        layer_path: String,
    ) -> Self {
        let id = st(layer, "id");
        let layer_id = if id.is_empty() {
            format!("name:{}", st(layer, "name"))
        } else {
            id.to_owned()
        };
        let material = crate::render::material(project, layer);
        let frames = arr(
            material,
            if layer["type"] == "expression" {
                "speakingFrames"
            } else {
                "frames"
            },
        );
        let count = count.min(100_000);
        let mut entries = Vec::with_capacity(count.min(4096));
        for index in 0..count {
            let frame = frames.get(index);
            let url = frame
                .and_then(|value| value["url"].as_str())
                .filter(|value| !value.is_empty())
                .map(str::to_owned);
            let labels = frame_labels(frame, layer, index);
            let keyframe = frame_keyframe(frame, layer, index);
            let reason = if url.is_some() {
                ""
            } else if layer["type"] == "composite" {
                "嵌套元件帧"
            } else {
                "无图片源"
            };
            entries.push(FrameEntry {
                number: index + 1,
                labels,
                keyframe,
                url,
                reason,
            });
        }
        let mut hasher = DefaultHasher::new();
        "aa-mouth-frame-source-v1".hash(&mut hasher);
        root.to_string_lossy().hash(&mut hasher);
        layer_id.hash(&mut hasher);
        st(layer, "type").hash(&mut hasher);
        st(layer, "aaSymbol").hash(&mut hasher);
        count.hash(&mut hasher);
        for entry in &entries {
            entry.number.hash(&mut hasher);
            entry.keyframe.hash(&mut hasher);
            entry.url.hash(&mut hasher);
            entry.labels.hash(&mut hasher);
        }
        let revision = format!("{:016x}", hasher.finish());
        let state_key = format!("{scope}@{revision}");
        Self {
            root: root.to_path_buf(),
            layer: layer_id,
            layer_path,
            revision,
            state_key,
            entries,
        }
    }

    pub(crate) fn state_key(&self) -> &str {
        &self.state_key
    }

    fn thumbnail_key(&self, frame: usize, size: u32, density: u32) -> Key {
        Key {
            source: self.revision.clone(),
            layer: self.layer.clone(),
            frame,
            size,
            density,
        }
    }

    fn thumb_key(&self, frame: usize, density: u32) -> Key {
        self.thumbnail_key(frame, THUMB_POINTS, density)
    }

    fn max_px(density: u32) -> u32 {
        ((u64::from(THUMB_POINTS) * u64::from(density) + 50) / 100).clamp(16, 512) as u32
    }
}

fn add_text_labels(value: &V, labels: &mut Vec<String>) {
    for key in ["label", "keyframeLabel"] {
        if let Some(label) = value[key].as_str().filter(|label| !label.trim().is_empty()) {
            labels.push(label.trim().to_owned());
        }
    }
    if let Some(tags) = value["tags"].as_array() {
        for tag in tags {
            if let Some(tag) = tag.as_str().filter(|tag| !tag.trim().is_empty()) {
                labels.push(tag.trim().to_owned());
            }
        }
    }
}

fn frame_labels(frame: Option<&V>, layer: &V, index: usize) -> Vec<String> {
    let mut labels = Vec::new();
    if let Some(frame) = frame {
        add_text_labels(frame, &mut labels);
    }
    for key in ["aaFrameLabels", "frameLabels"] {
        if let Some(value) = layer[key].as_array().and_then(|values| values.get(index)) {
            match value {
                V::String(label) if !label.trim().is_empty() => {
                    labels.push(label.trim().to_owned())
                }
                V::Object(_) => add_text_labels(value, &mut labels),
                _ => {}
            }
        }
    }
    if let Some(items) = layer["aaSymbolLabels"]
        .get((index + 1).to_string())
        .and_then(V::as_array)
    {
        labels.extend(items.iter().filter_map(V::as_str).map(str::to_owned));
    }
    let mut seen = HashSet::new();
    labels.retain(|label| seen.insert(label.to_lowercase()));
    labels
}

fn frame_keyframe(frame: Option<&V>, layer: &V, index: usize) -> bool {
    fn explicit(value: &V) -> bool {
        value["keyframe"].as_bool() == Some(true)
            || value["key"].as_bool() == Some(true)
            || value["isKeyframe"].as_bool() == Some(true)
    }
    if frame.is_some_and(explicit)
        || layer["aaSymbolLabels"]
            .get((index + 1).to_string())
            .is_some()
    {
        return true;
    }
    for key in ["aaFrameLabels", "frameLabels"] {
        if let Some(value) = layer[key].as_array().and_then(|values| values.get(index))
            && explicit(value)
        {
            return true;
        }
    }
    false
}

pub(crate) fn layer_path(layers: &[V], layer: &V) -> String {
    let mut parts = Vec::new();
    let mut current = layer;
    for _ in 0..=layers.len() {
        let name = st(current, "name");
        let id = st(current, "id");
        let part = if name.is_empty() { id } else { name };
        if !part.is_empty() {
            parts.push(part.to_owned());
        }
        let parent = st(current, "parentId");
        if parent.is_empty() {
            break;
        }
        let Some(next) = layers.iter().find(|value| st(value, "id") == parent) else {
            break;
        };
        current = next;
    }
    parts.reverse();
    if parts.is_empty() {
        st(layer, "id").to_owned()
    } else {
        parts.join(" / ")
    }
}

fn normalized(input: &str) -> String {
    let mut out = String::new();
    let mut separator = false;
    let mut previous_lower = false;
    for ch in input.chars() {
        if ch.is_ascii_uppercase() && previous_lower {
            separator = true;
        }
        if ch.is_alphabetic() {
            if separator && !out.is_empty() {
                out.push(' ');
            }
            out.extend(ch.to_lowercase());
            separator = false;
            previous_lower = ch.is_ascii_lowercase();
        } else {
            separator = true;
            previous_lower = false;
        }
    }
    out
}

// A pose prefers its longest Chinese word, but different poses stay visible as conflicts.
fn match_label(label: &str) -> Vec<(usize, String)> {
    let text = normalized(label);
    if text.is_empty() {
        return Vec::new();
    }
    let compact: String = text.chars().filter(|ch| !ch.is_whitespace()).collect();
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let mut out = Vec::new();
    for (pose, words) in POSE_WORDS.iter().enumerate() {
        let mut chinese: Option<&'static str> = None;
        let mut english: Option<&'static str> = None;
        for &word in *words {
            if word.is_ascii() {
                if tokens.contains(&word)
                    && english.is_none_or(|seen| word.chars().count() > seen.chars().count())
                {
                    english = Some(word);
                }
            } else if compact.contains(word)
                && chinese.is_none_or(|seen| word.chars().count() > seen.chars().count())
            {
                chinese = Some(word);
            }
        }
        if let Some(word) = chinese.or(english) {
            out.push((pose, word.to_owned()));
        }
    }
    if out.is_empty()
        && let Some(key) = super::rules::pose(label)
        && let Some(idx) = POSES.iter().position(|(k, _)| *k == key)
    {
        out.push((idx, label.to_owned()));
    }
    out
}

fn frame_hits(entry: &FrameEntry) -> Vec<(usize, Vec<String>)> {
    let mut hits = std::collections::BTreeMap::<usize, Vec<String>>::new();
    for label in &entry.labels {
        for (pose, word) in match_label(label) {
            hits.entry(pose).or_default().push(word);
        }
    }
    for words in hits.values_mut() {
        let mut seen = HashSet::new();
        words.retain(|word| seen.insert(word.clone()));
    }
    hits.into_iter().collect()
}

pub(crate) fn suggestions(source: &FrameSource) -> Vec<PoseSuggestion> {
    let mut lists = vec![Vec::new(); POSES.len()];
    for entry in &source.entries {
        let hits = frame_hits(entry);
        if hits.is_empty() {
            continue;
        }
        let conflict = hits.len() > 1;
        for (pose, matched) in hits {
            lists[pose].push(FrameCandidate {
                frame: entry.number,
                labels: entry.labels.clone(),
                matched,
                confidence: if conflict {
                    Confidence::Tie
                } else {
                    Confidence::High
                },
            });
        }
    }
    let mut out = Vec::new();
    for (pose, mut candidates) in lists.into_iter().enumerate() {
        if candidates.is_empty() {
            continue;
        }
        let confidence = if candidates.len() == 1 && candidates[0].confidence == Confidence::High {
            Confidence::High
        } else {
            Confidence::Tie
        };
        for candidate in &mut candidates {
            candidate.confidence = confidence;
        }
        out.push(PoseSuggestion {
            pose,
            candidates,
            confidence,
        });
    }
    out
}

fn mouth_hint(path: &str) -> Option<(String, bool)> {
    const HINTS: &[(&str, bool)] = &[
        ("嘴巴", true),
        ("嘴型", true),
        ("嘴部", true),
        ("唇部", true),
        ("双唇", true),
        ("口腔", true),
        ("口部", true),
        ("口型", true),
        ("嘴", true),
        ("唇", true),
        ("mouth", true),
        ("mouths", true),
        ("muzzle", true),
        ("lips", true),
        ("lip", true),
        ("jaw", true),
        ("jaws", true),
        ("oral", true),
        ("说话", false),
        ("speak", false),
        ("speech", false),
        ("talk", false),
    ];
    let text = normalized(path);
    let compact: String = text.chars().filter(|ch| !ch.is_whitespace()).collect();
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let mut hits = Vec::new();
    for &(word, strong) in HINTS {
        let hit = if word.is_ascii() {
            tokens.contains(&word)
        } else {
            compact.contains(word)
        };
        if hit {
            hits.push((word, strong));
        }
    }
    if tokens.contains(&"口") {
        hits.push(("口", true));
    }
    hits.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| b.0.chars().count().cmp(&a.0.chars().count()))
    });
    hits.into_iter()
        .next()
        .map(|(word, strong)| (word.to_owned(), strong))
}

fn backdrop(path: &str) -> bool {
    let text = normalized(path);
    let compact: String = text.chars().filter(|ch| !ch.is_whitespace()).collect();
    compact.contains("背景")
        || compact.contains("布景")
        || text
            .split_whitespace()
            .any(|word| matches!(word, "background" | "backdrop" | "bg"))
}

pub(crate) fn locate_mouth_layers(template: &V, project: &V) -> Vec<LayerCandidate> {
    let layers = arr(template, "objects");
    let mut out = Vec::new();
    for (index, layer) in layers.iter().enumerate() {
        if layer["type"] == "background" {
            continue;
        }
        let path = layer_path(layers, layer);
        if backdrop(&path) {
            continue;
        }
        let Some((matched, strong)) = mouth_hint(&path) else {
            continue;
        };
        let frames = super::frame_count(project, layer);
        let confidence = match (strong, frames >= 2) {
            (true, true) => Confidence::High,
            (true, false) | (false, true) => Confidence::Medium,
            (false, false) => Confidence::Low,
        };
        out.push(LayerCandidate {
            index,
            path,
            matched,
            confidence,
            frames,
        });
    }
    out.sort_by(|a, b| {
        b.confidence
            .rank()
            .cmp(&a.confidence.rank())
            .then_with(|| b.frames.cmp(&a.frames))
            .then_with(|| a.path.cmp(&b.path))
    });
    out.truncate(4);
    out
}

pub(crate) fn frame_index(number: usize, count: usize) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let index = number.checked_sub(1)?;
    (index < count).then_some(index)
}

pub(crate) fn apply_frame(cfg: &mut V, key: &str, number: usize, count: usize) -> bool {
    if frame_index(number, count).is_none() || !cfg.is_object() {
        return false;
    }
    cfg[key] = json!(number);
    true
}

pub(crate) fn fill_two_frame(cfg: &mut V, count: usize) -> bool {
    if count != 2 || !cfg.is_object() {
        return false;
    }
    let old = cfg.clone();
    cfg["mode"] = json!("simple");
    if cfg.get("rest").is_none() {
        cfg["rest"] = json!(1);
    }
    if cfg.get("open").is_none() {
        cfg["open"] = json!(2);
    }
    *cfg != old
}

pub(crate) fn merge_suggestions(cfg: &mut V, source: &FrameSource, active: &[usize]) -> usize {
    if !cfg.is_object() {
        return 0;
    }
    let count = source.entries.len();
    let mut added = 0;
    for suggestion in suggestions(source) {
        if !active.contains(&suggestion.pose)
            || suggestion.confidence != Confidence::High
            || suggestion.candidates.len() != 1
            || frame_index(suggestion.candidates[0].frame, count).is_none()
        {
            continue;
        }
        let key = POSES[suggestion.pose].0;
        if cfg.get(key).is_none() {
            cfg[key] = json!(suggestion.candidates[0].frame);
            added += 1;
        }
    }
    added
}

pub(crate) fn references(cfg: &V, active: &[usize], count: usize) -> Vec<(usize, &'static str)> {
    let mut out = Vec::new();
    for &pose in active {
        let Some(&(key, label)) = POSES.get(pose) else {
            continue;
        };
        let Some(number) = cfg[key]
            .as_u64()
            .and_then(|number| usize::try_from(number).ok())
        else {
            continue;
        };
        if frame_index(number, count).is_some() {
            out.push((number, label));
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    source: String,
    layer: String,
    frame: usize,
    size: u32,
    density: u32,
}

#[derive(Default)]
struct Queue {
    scope: String,
    generation: u64,
    pending: VecDeque<ThumbRequest>,
    requested: HashSet<Key>,
}

struct ThumbRequest {
    key: Key,
    root: PathBuf,
    url: String,
    max_px: u32,
    generation: u64,
}

struct DecodeResult {
    key: Key,
    generation: u64,
    image: Result<RgbaImage, String>,
}

struct Service {
    state: Arc<(Mutex<Queue>, Condvar)>,
    rx: Mutex<Receiver<DecodeResult>>,
}

impl Service {
    fn start() -> Option<Self> {
        let (tx, rx) = mpsc::sync_channel(READY_RESULTS);
        let state = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let mut workers = 0;
        for index in 0..DECODE_WORKERS {
            let state = state.clone();
            let tx = tx.clone();
            if thread::Builder::new()
                .name(format!("mouth-thumb-{index}"))
                .spawn(move || worker(state, tx))
                .is_ok()
            {
                workers += 1;
            }
        }
        drop(tx);
        (workers > 0).then(|| Self {
            state,
            rx: Mutex::new(rx),
        })
    }

    fn ensure_scope(&self, scope: &str) -> bool {
        let (lock, _) = &*self.state;
        let mut queue = lock.lock().unwrap();
        if queue.scope == scope {
            return false;
        }
        queue.scope = scope.to_owned();
        queue.generation = queue.generation.wrapping_add(1);
        queue.pending.clear();
        queue.requested.clear();
        true
    }

    fn request(&self, scope: &str, requests: Vec<ThumbRequest>) {
        let (lock, ready) = &*self.state;
        let mut queue = lock.lock().unwrap();
        if queue.scope != scope {
            return;
        }
        let desired: HashSet<Key> = requests.iter().map(|request| request.key.clone()).collect();
        let mut pending = VecDeque::new();
        while let Some(request) = queue.pending.pop_front() {
            if desired.contains(&request.key) {
                pending.push_back(request);
            } else {
                queue.requested.remove(&request.key);
            }
        }
        queue.pending = pending;
        for mut request in requests {
            if queue.requested.contains(&request.key) {
                continue;
            }
            request.generation = queue.generation;
            queue.requested.insert(request.key.clone());
            queue.pending.push_back(request);
        }
        if !queue.pending.is_empty() {
            ready.notify_all();
        }
    }

    fn poll(
        &self,
        ctx: &egui::Context,
        scope: &str,
        cache: &mut TextureCache,
        failed: &mut HashSet<Key>,
    ) -> bool {
        let mut got = false;
        let results = {
            let receiver = self.rx.lock().unwrap();
            receiver.try_iter().collect::<Vec<_>>()
        };
        for result in results {
            let (generation, same_scope) = {
                let (lock, _) = &*self.state;
                let queue = lock.lock().unwrap();
                (queue.generation, queue.scope == scope)
            };
            if !same_scope || result.generation != generation {
                continue;
            }
            got = true;
            match result.image {
                Ok(image) => {
                    let size = [image.width() as usize, image.height() as usize];
                    let bytes = size[0] * size[1] * 4;
                    let color = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
                    let name = format!("mouth-thumb-{}-{}", result.key.source, result.key.frame);
                    let texture = ctx.load_texture(name, color, TextureOptions::LINEAR);
                    cache.insert(result.key.clone(), texture, bytes);
                    self.completed(&result.key);
                }
                Err(_) => {
                    failed.insert(result.key.clone());
                    self.completed(&result.key);
                }
            }
        }
        got
    }

    fn completed(&self, key: &Key) {
        let (lock, _) = &*self.state;
        let mut queue = lock.lock().unwrap();
        queue.requested.remove(key);
    }

    fn outstanding(&self, scope: &str) -> bool {
        let (lock, _) = &*self.state;
        let queue = lock.lock().unwrap();
        queue.scope == scope && (!queue.pending.is_empty() || !queue.requested.is_empty())
    }
}

fn worker(state: Arc<(Mutex<Queue>, Condvar)>, tx: SyncSender<DecodeResult>) {
    loop {
        let request = {
            let (lock, ready) = &*state;
            let mut queue = lock.lock().unwrap();
            loop {
                if let Some(request) = queue.pending.pop_front() {
                    break request;
                }
                queue = ready.wait(queue).unwrap();
            }
        };
        let generation = request.generation;
        if !current(&state, generation) {
            continue;
        }
        let image = decode(&request.root, &request.url, request.max_px);
        if !current(&state, generation) {
            continue;
        }
        if tx
            .send(DecodeResult {
                key: request.key,
                generation,
                image,
            })
            .is_err()
        {
            return;
        }
    }
}

fn current(state: &Arc<(Mutex<Queue>, Condvar)>, generation: u64) -> bool {
    let (lock, _) = &**state;
    lock.lock().unwrap().generation == generation
}

fn decode(root: &Path, url: &str, max_px: u32) -> Result<RgbaImage, String> {
    let path = crate::render::resolve(root, url).map_err(|error| error.to_string())?;
    let image = image::open(path).map_err(|error| error.to_string())?;
    Ok(image.thumbnail(max_px.max(1), max_px.max(1)).to_rgba8())
}

fn decode_service() -> Option<&'static Service> {
    static SERVICE: OnceLock<Option<Service>> = OnceLock::new();
    SERVICE.get_or_init(Service::start).as_ref()
}

struct Lru<K> {
    capacity: usize,
    bytes: usize,
    tick: u64,
    entries: HashMap<K, (usize, u64)>,
}

impl<K: Clone + Eq + Hash> Lru<K> {
    fn new(capacity: usize) -> Self {
        Self {
            capacity,
            bytes: 0,
            tick: 0,
            entries: HashMap::new(),
        }
    }

    fn get(&mut self, key: &K) -> bool {
        self.tick = self.tick.wrapping_add(1);
        if let Some((_, used)) = self.entries.get_mut(key) {
            *used = self.tick;
            true
        } else {
            false
        }
    }

    fn insert(&mut self, key: K, bytes: usize) -> Vec<K> {
        let mut evicted = Vec::new();
        if let Some((old, _)) = self.entries.remove(&key) {
            self.bytes -= old;
        }
        if bytes > self.capacity {
            return evicted;
        }
        self.tick = self.tick.wrapping_add(1);
        self.entries.insert(key, (bytes, self.tick));
        self.bytes += bytes;
        while self.bytes > self.capacity {
            let Some(victim) = self
                .entries
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some((old, _)) = self.entries.remove(&victim) {
                self.bytes -= old;
                evicted.push(victim);
            } else {
                break;
            }
        }
        evicted
    }

    fn contains(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    fn bytes(&self) -> usize {
        self.bytes
    }
}

struct TextureCache {
    lru: Lru<Key>,
    textures: HashMap<Key, TextureHandle>,
}

impl TextureCache {
    fn new(capacity: usize) -> Self {
        Self {
            lru: Lru::new(capacity),
            textures: HashMap::new(),
        }
    }

    fn clear(&mut self) {
        self.lru.clear();
        self.textures.clear();
    }

    fn contains(&self, key: &Key) -> bool {
        self.textures.contains_key(key)
    }

    fn get(&mut self, key: &Key) -> Option<TextureHandle> {
        if self.lru.get(key) {
            self.textures.get(key).cloned()
        } else {
            None
        }
    }

    fn insert(&mut self, key: Key, texture: TextureHandle, bytes: usize) {
        self.textures.remove(&key);
        let evicted = self.lru.insert(key.clone(), bytes);
        for key in evicted {
            self.textures.remove(&key);
        }
        if self.lru.contains(&key) {
            self.textures.insert(key, texture);
        }
    }
}

fn thumbnail_cache(ctx: &egui::Context) -> Arc<Mutex<TextureCache>> {
    let id = Id::unique("aa-mouth-thumbnail-cache");
    ctx.data_mut(|data| {
        if let Some(cache) = data.get_temp::<Arc<Mutex<TextureCache>>>(id) {
            return cache;
        }
        let cache = Arc::new(Mutex::new(TextureCache::new(CACHE_BUDGET)));
        data.insert_temp(id, cache.clone());
        cache
    })
}

#[derive(Clone)]
pub(crate) struct State {
    pub(crate) open: Option<usize>,
    pub(crate) query: String,
    pub(crate) only_keys: bool,
    pub(crate) grid: bool,
    cursor: Option<usize>,
    failed: HashSet<Key>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            open: None,
            query: String::new(),
            only_keys: false,
            grid: true,
            cursor: None,
            failed: HashSet::new(),
        }
    }
}

impl State {
    pub(crate) fn begin(&mut self, pose: usize, source: &FrameSource, current: Option<usize>) {
        self.open = Some(pose);
        self.query.clear();
        self.only_keys = false;
        self.cursor = current.and_then(|number| frame_index(number, source.entries.len()));
        self.failed.clear();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Open,
    Applied(usize),
    Cancelled,
}

fn search_match(entry: &FrameEntry, query: &str) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return true;
    }
    if let Some(number) = query.strip_prefix('#')
        && !number.is_empty()
        && number.chars().all(|ch| ch.is_ascii_digit())
    {
        return entry.number.to_string() == number;
    }
    if !query.is_empty() && query.chars().all(|ch| ch.is_ascii_digit()) {
        return entry.number.to_string() == query;
    }
    let query = normalized(query);
    if query.is_empty() {
        return false;
    }
    entry.number.to_string().contains(&query)
        || entry
            .labels
            .iter()
            .any(|label| normalized(label).contains(&query))
}

fn labels_text(labels: &[String]) -> String {
    if labels.is_empty() {
        "无标签".into()
    } else {
        labels.join(" / ")
    }
}

fn references_text(refs: &[(usize, &'static str)], number: usize) -> String {
    let mut labels = refs
        .iter()
        .filter(|(frame, _)| *frame == number)
        .map(|(_, label)| *label)
        .collect::<Vec<_>>();
    labels.sort_unstable();
    labels.dedup();
    labels.join(" / ")
}

fn fallback_text(entry: &FrameEntry, failed: bool, available: bool) -> &'static str {
    if entry.url.is_none() {
        entry.reason
    } else if failed {
        "读取失败"
    } else if !available {
        "缩略图不可用"
    } else {
        "加载中…"
    }
}

fn show_thumbnail(ui: &mut Ui, handle: Option<&TextureHandle>, text: &str, size: f32) {
    if let Some(handle) = handle {
        ui.add(
            egui::Image::new(handle)
                .fit_to_exact_size(egui::vec2(size, size))
                .maintain_aspect_ratio(true),
        );
        return;
    }
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let bg = ui.visuals().extreme_bg_color;
    let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
    let text_color = ui.visuals().weak_text_color();
    ui.painter().rect_filled(rect, 4., bg);
    ui.painter()
        .rect_stroke(rect, 4., stroke, egui::StrokeKind::Inside);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(10.),
        text_color,
    );
}

fn queue_thumbnail(
    source: &FrameSource,
    failed: &HashSet<Key>,
    cache: &mut TextureCache,
    jobs: &mut Vec<ThumbRequest>,
    index: usize,
    density: u32,
) {
    let Some(entry) = source.entries.get(index) else {
        return;
    };
    let Some(url) = entry.url.as_ref() else {
        return;
    };
    let key = source.thumb_key(entry.number, density);
    if failed.contains(&key) || cache.contains(&key) || jobs.iter().any(|job| job.key == key) {
        return;
    }
    jobs.push(ThumbRequest {
        key,
        root: source.root.clone(),
        url: url.clone(),
        max_px: FrameSource::max_px(density),
        generation: 0,
    });
}

#[allow(clippy::too_many_arguments)]
fn grid_card(
    ui: &mut Ui,
    source: &FrameSource,
    index: usize,
    state: &mut State,
    cache: &Arc<Mutex<TextureCache>>,
    density: u32,
    refs: &[(usize, &'static str)],
    ready: bool,
) {
    let Some(entry) = source.entries.get(index) else {
        return;
    };
    let selected = state.cursor == Some(index);
    let key = source.thumb_key(entry.number, density);
    let handle = cache.lock().unwrap().get(&key);
    let failed = state.failed.contains(&key);
    let reference = references_text(refs, entry.number);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(CARD_WIDTH, CARD_HEIGHT), egui::Sense::click());
    let fill = if selected {
        ui.visuals().selection.bg_fill
    } else if response.hovered() {
        ui.visuals().widgets.hovered.weak_bg_fill
    } else {
        ui.visuals().widgets.inactive.weak_bg_fill
    };
    let stroke = ui.visuals().selection.stroke;
    ui.painter().rect_filled(rect, 4., fill);
    if selected {
        ui.painter()
            .rect_stroke(rect, 4., stroke, egui::StrokeKind::Inside);
    }
    let tooltip = if reference.is_empty() {
        format!("帧 #{} · {}", entry.number, labels_text(&entry.labels))
    } else {
        format!("帧 #{} · 当前引用：{reference}", entry.number)
    };
    let response = response.on_hover_text(tooltip);
    let warn = ui.visuals().warn_fg_color;
    let current_color = ui.visuals().selection.stroke.color;
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect.shrink(4.))
            .layout(egui::Layout::top_down(egui::Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(2., 2.);
            show_thumbnail(
                ui,
                handle.as_ref(),
                fallback_text(entry, failed, ready),
                THUMB_SIZE,
            );
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(format!("#{}", entry.number)).strong());
                if entry.keyframe {
                    ui.colored_label(warn, "◆");
                }
                if !reference.is_empty() {
                    ui.colored_label(current_color, "当前");
                }
            });
            ui.add(
                egui::Label::new(egui::RichText::new(labels_text(&entry.labels)).small())
                    .truncate(),
            );
        },
    );
    if response.clicked() {
        state.cursor = Some(index);
    }
}

#[allow(clippy::too_many_arguments)]
fn list_row(
    ui: &mut Ui,
    source: &FrameSource,
    index: usize,
    state: &mut State,
    cache: &Arc<Mutex<TextureCache>>,
    density: u32,
    refs: &[(usize, &'static str)],
    ready: bool,
) {
    let Some(entry) = source.entries.get(index) else {
        return;
    };
    let selected = state.cursor == Some(index);
    let key = source.thumb_key(entry.number, density);
    let handle = cache.lock().unwrap().get(&key);
    let failed = state.failed.contains(&key);
    let reference = references_text(refs, entry.number);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), LIST_HEIGHT),
        egui::Sense::click(),
    );
    let fill = if selected {
        ui.visuals().selection.bg_fill
    } else if response.hovered() {
        ui.visuals().widgets.hovered.weak_bg_fill
    } else {
        ui.visuals().widgets.inactive.weak_bg_fill
    };
    let stroke = ui.visuals().selection.stroke;
    ui.painter().rect_filled(rect, 4., fill);
    if selected {
        ui.painter()
            .rect_stroke(rect, 4., stroke, egui::StrokeKind::Inside);
    }
    let tooltip = if reference.is_empty() {
        format!("帧 #{} · {}", entry.number, labels_text(&entry.labels))
    } else {
        format!("帧 #{} · 当前引用：{reference}", entry.number)
    };
    let response = response.on_hover_text(tooltip);
    let warn = ui.visuals().warn_fg_color;
    let weak = ui.visuals().weak_text_color();
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect.shrink(4.))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            show_thumbnail(
                ui,
                handle.as_ref(),
                fallback_text(entry, failed, ready),
                LIST_THUMB,
            );
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(format!("#{}", entry.number)).strong());
                    if entry.keyframe {
                        ui.colored_label(warn, "◆");
                    }
                    ui.add(
                        egui::Label::new(egui::RichText::new(labels_text(&entry.labels)).small())
                            .truncate(),
                    );
                });
                ui.colored_label(
                    weak,
                    if reference.is_empty() {
                        "当前未引用".to_owned()
                    } else {
                        format!("当前引用：{reference}")
                    },
                );
            });
        },
    );
    if response.clicked() {
        state.cursor = Some(index);
    }
}

pub(crate) fn show_modal(
    ui: &mut Ui,
    source: &FrameSource,
    state: &mut State,
    refs: &[(usize, &'static str)],
) -> Outcome {
    let Some(pose) = state.open.filter(|pose| *pose < POSES.len()) else {
        state.open = None;
        return Outcome::Open;
    };
    let ctx = ui.ctx().clone();
    let service = decode_service();
    let cache = thumbnail_cache(&ctx);
    let scope_key = source.state_key().to_owned();
    let density = (ctx.pixels_per_point().max(0.5) * 100.).round() as u32;
    if let Some(service) = service {
        if service.ensure_scope(&scope_key) {
            cache.lock().unwrap().clear();
        }
        let mut cache_guard = cache.lock().unwrap();
        if service.poll(&ctx, &scope_key, &mut cache_guard, &mut state.failed) {
            ctx.request_repaint();
        }
    }
    let mut apply = false;
    let mut cancel = false;
    let response = egui::Modal::new(Id::unique(("aa-mouth-frame-picker", source.state_key())))
        .frame(egui::Frame::window(&ctx.global_style())).show(&ctx, |ui| {
            ui.set_width(560.);
            ui.heading(format!(
                "选择帧 · {} · {}",
                POSES[pose].1, source.layer_path
            ));
            ui.weak("单击试看，方向键移动，Enter 应用，Esc 取消。缩略图取自工程原始帧；嵌套元件帧仅显示占位。");
            ui.separator();
            let mut filter_focused = false;
            ui.horizontal_wrapped(|ui| {
                let filter = ui.add(
                    egui::TextEdit::singleline(&mut state.query)
                        .hint_text("帧号或标签，如 12 / 张嘴 / open")
                        .desired_width(260.),
                );
                filter_focused = filter.has_focus();
                ui.selectable_value(&mut state.grid, true, "网格");
                ui.selectable_value(&mut state.grid, false, "列表");
                let has_keyframes = source.entries.iter().any(|entry| entry.keyframe);
                if !has_keyframes {
                    state.only_keys = false;
                }
                ui.add_enabled(
                    has_keyframes,
                    egui::Checkbox::new(&mut state.only_keys, "只看关键帧"),
                );
            });
            let filtered = source
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| {
                    (!state.only_keys || entry.keyframe) && search_match(entry, &state.query)
                })
                .map(|(index, _)| index)
                .collect::<Vec<_>>();
            if state
                .cursor
                .is_some_and(|cursor| !filtered.contains(&cursor))
            {
                state.cursor = None;
            }
            let grid = state.grid;
            let width = ui.available_width().max(1.);
            let cols = if grid {
                ((width + 6.) / (CARD_WIDTH + 6.)).floor().max(1.) as usize
            } else {
                1
            };
            let mut navigation = 0isize;
            let mut enter = false;
            ui.input_mut(|input| {
                if !filter_focused
                    && input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft)
                {
                    navigation -= 1;
                }
                if !filter_focused
                    && input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight)
                {
                    navigation += 1;
                }
                if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
                    navigation -= cols as isize;
                }
                if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
                    navigation += cols as isize;
                }
                if input.consume_key(egui::Modifiers::NONE, egui::Key::Enter) {
                    enter = true;
                }
            });
            if navigation != 0 && !filtered.is_empty() {
                let position = state
                    .cursor
                    .and_then(|cursor| filtered.iter().position(|&index| index == cursor));
                state.cursor = match position {
                    Some(position) => {
                        let next = (position as isize + navigation)
                            .clamp(0, filtered.len() as isize - 1)
                            as usize;
                        Some(filtered[next])
                    }
                    None => Some(filtered[0]),
                };
            }
            if enter && state.cursor.is_some() {
                apply = true;
            }
            if filtered.is_empty() {
                ui.add_space(8.);
                ui.weak("没有匹配的帧");
            } else if let Some(cursor) = state.cursor {
                if let Some(entry) = source.entries.get(cursor) {
                    let key = source.thumb_key(entry.number, density);
                    let handle = cache.lock().unwrap().get(&key);
                    let failed = state.failed.contains(&key);
                    let reference = references_text(refs, entry.number);
                    ui.horizontal(|ui| {
                        show_thumbnail(
                            ui,
                            handle.as_ref(),
                            fallback_text(entry, failed, service.is_some()),
                            THUMB_SIZE,
                        );
                        ui.vertical(|ui| {
                            ui.strong(format!("试看 · 帧 #{}", entry.number));
                            ui.add(
                                egui::Label::new(format!(
                                    "标签：{}",
                                    labels_text(&entry.labels)
                                ))
                                .truncate(),
                            );
                            if reference.is_empty() {
                                ui.weak("当前未被引用");
                            } else {
                                ui.weak(format!("当前引用：{reference}"));
                            }
                        });
                    });
                }
            } else {
                ui.weak("未选择帧。单击卡片或按方向键开始试看。");
            }
            if !filtered.is_empty() {
                let row_height = if grid { CARD_HEIGHT } else { LIST_HEIGHT };
                egui::ScrollArea::vertical()
                    .id_salt(("mouth-frame-scroll", grid))
                    .max_height(300.)
                    .auto_shrink([false, false])
                    .show_viewport(ui, |ui, viewport| {
                        let spacing = ui.spacing().item_spacing;
                        let rows = filtered.len().div_ceil(cols);
                        let stride = row_height + spacing.y;
                        ui.set_height((stride * rows as f32 - spacing.y).max(0.));
                        let first_visible =
                            ((viewport.min.y.max(0.) / stride).floor() as usize).min(rows);
                        let last_visible =
                            (((viewport.max.y.max(0.) / stride).floor() as usize) + 1)
                                .min(rows)
                                .max(first_visible);
                        let first = first_visible.saturating_sub(1);
                        let last = (last_visible + 1).min(rows);
                        let mut jobs = Vec::new();
                        if service.is_some() {
                            let mut cache_guard = cache.lock().unwrap();
                            for row in first..last {
                                for col in 0..cols {
                                    if let Some(&index) = filtered.get(row * cols + col) {
                                        queue_thumbnail(
                                            source,
                                            &state.failed,
                                            &mut cache_guard,
                                            &mut jobs,
                                            index,
                                            density,
                                        );
                                    }
                                }
                            }
                            if let Some(index) = state.cursor {
                                queue_thumbnail(
                                    source,
                                    &state.failed,
                                    &mut cache_guard,
                                    &mut jobs,
                                    index,
                                    density,
                                );
                            }
                        }
                        if let Some(service) = service {
                            service.request(&scope_key, jobs);
                        }
                        let y_min = ui.max_rect().top() + first as f32 * stride;
                        let y_max = ui.max_rect().top() + last as f32 * stride;
                        let rect = egui::Rect::from_x_y_ranges(
                            ui.max_rect().x_range(),
                            y_min..=y_max,
                        );
                        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                            for row in first..last {
                                ui.push_id(("mouth-frame-row", row), |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.;
                                        for col in 0..cols {
                                            let Some(&index) = filtered.get(row * cols + col) else {
                                                break;
                                            };
                                            if grid {
                                                grid_card(
                                                    ui,
                                                    source,
                                                    index,
                                                    state,
                                                    &cache,
                                                    density,
                                                    refs,
                                                    service.is_some(),
                                                );
                                            } else {
                                                list_row(
                                                    ui,
                                                    source,
                                                    index,
                                                    state,
                                                    &cache,
                                                    density,
                                                    refs,
                                                    service.is_some(),
                                                );
                                            }
                                        }
                                    });
                                    ui.add_space(spacing.y);
                                });
                            }
                        });
                    });
            }
            if let Some(service) = service
                && service.outstanding(&scope_key)
            {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(state.cursor.is_some(), egui::Button::new("应用"))
                    .clicked()
                {
                    apply = true;
                }
                if ui.button("取消").clicked() {
                    cancel = true;
                }
                if let Some(index) = state.cursor
                    && let Some(entry) = source.entries.get(index)
                {
                    ui.weak(format!("将绑定帧 #{}；Esc 恢复原值", entry.number));
                }
            });
        });
    if response.should_close() || cancel {
        state.open = None;
        return Outcome::Cancelled;
    }
    if apply
        && let Some(index) = state.cursor
        && let Some(entry) = source.entries.get(index)
    {
        let number = entry.number;
        state.open = None;
        return Outcome::Applied(number);
    }
    Outcome::Open
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn source_with_labels(labels: &[&str]) -> FrameSource {
        let frames = labels
            .iter()
            .enumerate()
            .map(|(index, label)| {
                let mut frame = json!({"url": format!("{index}.png")});
                if !label.is_empty() {
                    frame["label"] = json!(*label);
                }
                frame
            })
            .collect::<Vec<_>>();
        let project = json!({"assets":{"props":[{"id":"p","frames":frames}]}});
        let layer = json!({
            "id":"mouth",
            "type":"prop",
            "refId":"p",
            "aaSymbolFrames":labels.len()
        });
        FrameSource::new(
            Path::new("."),
            &project,
            &layer,
            labels.len(),
            "test".into(),
            "face / mouth".into(),
        )
    }

    #[test]
    fn labels_prefer_long_chinese_words_but_keep_conflicts() {
        assert_eq!(match_label("张嘴"), vec![(1, "张嘴".to_owned())]);
        assert_eq!(
            match_label("闭嘴_ai"),
            vec![(1, "ai".to_owned()), (4, "闭嘴".to_owned())]
        );
        assert_eq!(
            match_label("闭嘴_双唇闭合"),
            vec![(4, "双唇闭合".to_owned())]
        );
        assert_eq!(match_label("Mouth_Open"), vec![(1, "open".to_owned())]);
        assert_eq!(match_label("MouthOpen"), vec![(1, "open".to_owned())]);
        assert_eq!(match_label("open2"), vec![(1, "open".to_owned())]);
        assert_eq!(match_label("lip-sync 待机"), vec![(0, "待机".to_owned())]);
        assert_eq!(
            match_label("a e"),
            vec![(1, "a".to_owned()), (2, "e".to_owned())]
        );
        assert!(match_label("hair").is_empty());
        assert!(match_label("restore").is_empty());
    }

    #[test]
    fn frame_numbers_are_one_based_and_reject_boundaries() {
        assert_eq!(frame_index(0, 2), None);
        assert_eq!(frame_index(1, 2), Some(0));
        assert_eq!(frame_index(2, 2), Some(1));
        assert_eq!(frame_index(3, 2), None);
        let source = source_with_labels(&["", ""]);
        assert_eq!(source.entries.len(), 2);
        assert_eq!(source.entries[0].number, 1);
        assert_eq!(source.entries[1].number, 2);
        let mut cfg = json!({"mode":"simple"});
        assert!(apply_frame(&mut cfg, "rest", 2, 2));
        assert_eq!(cfg["rest"], 2);
        assert!(!apply_frame(&mut cfg, "rest", 3, 2));
        assert_eq!(cfg["rest"], 2);
    }

    #[test]
    fn unlabeled_two_frames_do_not_invent_pose_mapping() {
        let source = source_with_labels(&["", ""]);
        assert!(source.entries.iter().all(|entry| entry.labels.is_empty()));
        assert!(suggestions(&source).is_empty());
        let mut cfg = json!({"mode":""});
        assert!(!fill_two_frame(&mut cfg, 3));
        assert!(fill_two_frame(&mut cfg, 2));
        assert_eq!(cfg["mode"], "simple");
        assert_eq!(cfg["rest"], 1);
        assert_eq!(cfg["open"], 2);
        assert!(!fill_two_frame(&mut cfg, 2));
        assert_eq!(references(&cfg, &[0, 1], 2), vec![(1, "待机"), (2, "张嘴")]);
    }

    #[test]
    fn duplicate_labels_and_conflicting_labels_stay_tied() {
        let source = source_with_labels(&["张嘴", "张嘴"]);
        let found = suggestions(&source);
        let open = found.iter().find(|item| item.pose == 1).unwrap();
        assert_eq!(open.confidence, Confidence::Tie);
        assert_eq!(open.candidates.len(), 2);

        let source = source_with_labels(&["张嘴 闭嘴"]);
        let found = suggestions(&source);
        assert_eq!(found.len(), 2);
        assert!(
            found
                .iter()
                .all(|item| item.confidence == Confidence::Tie && item.candidates.len() == 1)
        );

        let source = source_with_labels(&["张嘴"]);
        let found = suggestions(&source);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].confidence, Confidence::High);
    }

    #[test]
    fn recommendations_only_fill_missing_manual_entries() {
        let source = source_with_labels(&["待机", "", "张嘴", "", ""]);
        let mut cfg = json!({"mode":"smart","rest":2,"note":"manual"});
        let added = merge_suggestions(&mut cfg, &source, &[0, 1, 2, 3, 4]);
        assert_eq!(added, 1);
        assert_eq!(cfg["rest"], 2);
        assert_eq!(cfg["open"], 3);
        assert_eq!(cfg["note"], "manual");
        assert!(cfg.get("wide").is_none());

        let source = source_with_labels(&["待机", "张嘴", "张嘴"]);
        let mut cfg = json!({"mode":"smart"});
        let added = merge_suggestions(&mut cfg, &source, &[0, 1, 2, 3, 4]);
        assert_eq!(added, 1);
        assert_eq!(cfg["rest"], 1);
        assert!(cfg.get("open").is_none());
    }

    #[test]
    fn thumbnail_cache_is_lru_and_bounded() {
        let mut lru = Lru::new(16);
        assert!(lru.insert('a', 8).is_empty());
        assert!(lru.insert('b', 8).is_empty());
        assert!(lru.get(&'a'));
        assert_eq!(lru.insert('c', 8), vec!['b']);
        assert_eq!(lru.len(), 2);
        assert_eq!(lru.bytes(), 16);
        let mut tiny = Lru::new(8);
        assert!(tiny.insert('x', 9).is_empty());
        assert_eq!(tiny.len(), 0);
        assert_eq!(tiny.bytes(), 0);
        assert_eq!(CACHE_BUDGET, 64 * 1024 * 1024);
    }

    #[test]
    fn mouth_layer_hint_uses_path_and_skips_backdrop() {
        let project =
            json!({"assets":{"props":[{"id":"p","frames":[{"url":"1.png"},{"url":"2.png"}]}]}});
        let template = json!({"objects":[
            {"id":"bg","name":"背景嘴巴","type":"background"},
            {"id":"face","name":"脸","type":"composite","refId":"p"},
            {"id":"mouth","name":"嘴型","type":"prop","refId":"p","parentId":"face"},
            {"id":"eye","name":"眼睛","type":"prop","refId":"p","parentId":"face"}
        ]});
        let found = locate_mouth_layers(&template, &project);
        assert!(
            found
                .iter()
                .any(|item| item.index == 2 && item.matched.contains("嘴"))
        );
        assert!(found.iter().all(|item| item.index != 0 && item.index != 3));
    }
}
