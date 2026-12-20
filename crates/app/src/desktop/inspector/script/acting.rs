use super::super::section;
use crate::{
    editor::uid,
    timeline::{arr, duration, n, st},
};
use anyhow::{Context, Result, ensure};
use egui::{DragValue, Ui};
use serde_json::{Value as V, json};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
};

const ALGORITHM_VERSION: u32 = 1;
const FRAME_MS: u32 = 40;
const MAX_SMOOTHING: u32 = 24;
const ACCENT_MIN: f32 = 0.15;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Preset {
    Natural,
    Bounce,
    Roar,
    Shake,
    Music,
    Custom,
}

impl Preset {
    const ALL: [Self; 6] = [
        Self::Natural,
        Self::Bounce,
        Self::Roar,
        Self::Shake,
        Self::Music,
        Self::Custom,
    ];

    fn key(self) -> &'static str {
        match self {
            Self::Natural => "natural",
            Self::Bounce => "bounce",
            Self::Roar => "roar",
            Self::Shake => "shake",
            Self::Music => "music",
            Self::Custom => "custom",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Natural => "自然说话",
            Self::Bounce => "沙雕弹跳",
            Self::Roar => "愤怒咆哮",
            Self::Shake => "激动摇头",
            Self::Music => "音乐卡点 / 节奏闪光",
            Self::Custom => "自定义",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|preset| preset.key() == key)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Params {
    threshold: f32,
    strength: f32,
    smoothing: u32,
    dx: f32,
    dy: f32,
    lift: f32,
    scale_x: f32,
    scale_y: f32,
    rotation: f32,
    alpha: f32,
    flash: bool,
}

impl Params {
    fn defaults(preset: Preset) -> Self {
        let mut params = Self {
            threshold: 0.08,
            strength: 1.,
            smoothing: 2,
            dx: 0.,
            dy: 0.,
            lift: 0.,
            scale_x: 0.,
            scale_y: 0.,
            rotation: 0.,
            alpha: 0.,
            flash: false,
        };
        match preset {
            Preset::Natural => params.scale_y = 0.02,
            Preset::Bounce => {
                params.lift = 0.06;
                params.scale_y = 0.08;
            }
            Preset::Roar => {
                params.scale_x = 0.10;
                params.scale_y = 0.10;
                params.rotation = 2.0;
            }
            Preset::Shake => params.rotation = 5.0,
            Preset::Music => {
                params.scale_x = 0.05;
                params.scale_y = 0.05;
                params.alpha = 0.25;
            }
            Preset::Custom => {}
        }
        params
    }

    fn sanitized(mut self) -> Self {
        self.threshold = finite(self.threshold, 0.08).clamp(0., 0.99);
        self.strength = finite(self.strength, 1.).clamp(0., 1.);
        self.smoothing = self.smoothing.min(MAX_SMOOTHING);
        self.dx = finite(self.dx, 0.).clamp(-10000., 10000.);
        self.dy = finite(self.dy, 0.).clamp(-10000., 10000.);
        self.lift = finite(self.lift, 0.).clamp(0., 1.);
        self.scale_x = finite(self.scale_x, 0.).clamp(-0.9, 5.);
        self.scale_y = finite(self.scale_y, 0.).clamp(-0.9, 5.);
        self.rotation = finite(self.rotation, 0.).clamp(-180., 180.);
        self.alpha = finite(self.alpha, 0.).clamp(0., 1.);
        self
    }

    fn from_json(value: &V, preset: Preset) -> Self {
        let mut params = Self::defaults(preset);
        if !value.is_object() {
            return params;
        }
        params.threshold = value_f32(value, "threshold", params.threshold);
        params.strength = value_f32(value, "strength", params.strength);
        params.dx = value_f32(value, "dx", params.dx);
        params.dy = value_f32(value, "dy", params.dy);
        params.lift = value_f32(value, "lift", params.lift);
        params.scale_x = value_f32(value, "scaleX", params.scale_x);
        params.scale_y = value_f32(value, "scaleY", params.scale_y);
        params.rotation = value_f32(value, "rotation", params.rotation);
        params.alpha = value_f32(value, "alpha", params.alpha);
        if let Some(smoothing) = value["smoothing"].as_u64() {
            params.smoothing = smoothing.min(u64::from(MAX_SMOOTHING)) as u32;
        }
        if let Some(flash) = value["flash"].as_bool() {
            params.flash = flash;
        }
        params.sanitized()
    }
}

fn finite(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

fn value_f32(value: &V, key: &str, fallback: f32) -> f32 {
    value[key]
        .as_f64()
        .map(|v| v as f32)
        .map(|v| finite(v, fallback))
        .unwrap_or(fallback)
}

fn params_json(params: &Params) -> V {
    json!({
        "threshold": params.threshold,
        "strength": params.strength,
        "smoothing": params.smoothing,
        "dx": params.dx,
        "dy": params.dy,
        "lift": params.lift,
        "scaleX": params.scale_x,
        "scaleY": params.scale_y,
        "rotation": params.rotation,
        "alpha": params.alpha,
        "flash": params.flash,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Key {
    ms: u32,
    dx: f32,
    dy: f32,
    scale_x: f32,
    scale_y: f32,
    rotation: f32,
    alpha: f32,
}

impl Key {
    fn identity(ms: u32) -> Self {
        Self {
            ms,
            dx: 0.,
            dy: 0.,
            scale_x: 1.,
            scale_y: 1.,
            rotation: 0.,
            alpha: 1.,
        }
    }

    fn to_json(self) -> V {
        json!([
            self.ms,
            self.dx,
            self.dy,
            self.scale_x,
            self.scale_y,
            self.rotation,
            self.alpha
        ])
    }
}

#[derive(Clone)]
struct SourceContext {
    audio_path: String,
    path: PathBuf,
    target: String,
    line_id: String,
    model_id: String,
    duration_ms: u32,
    height: f32,
    revision: V,
}

#[derive(Clone)]
struct Prepared {
    source: SourceContext,
    preset: Preset,
    params: Params,
    raw_levels: Vec<f32>,
    shaped_levels: Vec<f32>,
    keys: Vec<Key>,
    signature: String,
    cheap: String,
}

#[derive(Clone)]
struct State {
    preset: Preset,
    params: Params,
    preview: Option<Arc<Prepared>>,
    pending: Option<Arc<Mutex<mpsc::Receiver<Result<Prepared>>>>>,
    notice: Option<String>,
    error: Option<String>,
    stale_key: Option<String>,
    stale: Option<String>,
}

impl State {
    fn load(cfg: &V) -> Self {
        let stored = &cfg["aaPerformance"];
        let preset = Preset::from_key(st(stored, "preset")).unwrap_or(Preset::Natural);
        let params = if stored["params"].is_object() {
            Params::from_json(&stored["params"], preset)
        } else {
            let mut params = Params::defaults(preset);
            if let Some(threshold) = cfg["aaLipThreshold"].as_f64() {
                params.threshold = finite(threshold as f32, params.threshold);
            }
            params.sanitized()
        };
        Self {
            preset,
            params,
            preview: None,
            pending: None,
            notice: None,
            error: None,
            stale_key: None,
            stale: None,
        }
    }
}

/// The speaker lip-sync uses is the dialogue's `instanceId` (see
/// `timeline::evaluate` / `mouth_bindings`). Keep the performance target identical.
fn target_for_block(block: &V) -> &str {
    if block["type"] == "dialogue" {
        st(block, "instanceId")
    } else {
        ""
    }
}

fn source_context(root: &Path, block: &V, objs: &[V]) -> Result<SourceContext> {
    ensure!(block["type"] == "dialogue", "只有对白片段支持声音驱动表演");
    let target = target_for_block(block).to_owned();
    ensure!(!target.is_empty(), "本句未指定说话对象，已跳过");
    let audio_path = st(&block["ttsConfig"], "audioPath").to_owned();
    ensure!(!audio_path.is_empty(), "本句还没有配音");
    let path = crate::render::resolve(root, &audio_path).context("找不到配音文件")?;
    let revision = crate::package::fingerprint(&path).context("无法读取配音内容")?;
    let target_obj = objs
        .iter()
        .find(|o| o["id"] == target)
        .context("说话对象不在当前场景")?;
    let model_id = st(&target_obj["extraInfo"], "modelId").to_owned();
    let height = n(target_obj, "height", 0.).max(0.);
    let duration_ms = duration(block).round().max(1.) as u32;
    Ok(SourceContext {
        audio_path,
        path,
        target,
        line_id: st(block, "id").to_owned(),
        model_id,
        duration_ms,
        height,
        revision,
    })
}

fn signature_base(
    line: &str,
    target: &str,
    model: &str,
    audio: &str,
    duration_ms: u32,
    height: f32,
    preset: Preset,
    params: &Params,
) -> V {
    json!({
        "algorithmVersion": ALGORITHM_VERSION,
        "lineId": line,
        "target": target,
        "modelId": model,
        "audioPath": audio,
        "rangeMs": [0, duration_ms],
        "height": height,
        "preset": preset.key(),
        "params": params_json(params),
    })
}

fn cheap_json(
    line: &str,
    target: &str,
    model: &str,
    audio: &str,
    duration_ms: u32,
    height: f32,
    preset: Preset,
    params: &Params,
) -> String {
    signature_base(
        line,
        target,
        model,
        audio,
        duration_ms,
        height,
        preset,
        params,
    )
    .to_string()
}

fn full_signature(ctx: &SourceContext, preset: Preset, params: &Params) -> String {
    let mut value = signature_base(
        &ctx.line_id,
        &ctx.target,
        &ctx.model_id,
        &ctx.audio_path,
        ctx.duration_ms,
        ctx.height,
        preset,
        params,
    );
    value["audioRevision"] = ctx.revision.clone();
    value.to_string()
}

fn block_cheap(block: &V, objs: &[V], preset: Preset, params: &Params) -> String {
    let target = target_for_block(block);
    let duration_ms = duration(block).round().max(1.) as u32;
    let (model_id, height) = objs
        .iter()
        .find(|o| o["id"] == target)
        .map(|o| {
            (
                st(&o["extraInfo"], "modelId").to_owned(),
                n(o, "height", 0.).max(0.),
            )
        })
        .unwrap_or_default();
    cheap_json(
        st(block, "id"),
        target,
        &model_id,
        st(&block["ttsConfig"], "audioPath"),
        duration_ms,
        height,
        preset,
        params,
    )
}

fn frame_levels(samples: &[f32], rate: f64, duration_ms: u32) -> Vec<f32> {
    let frames = duration_ms.div_ceil(FRAME_MS) as usize;
    let available = samples.len() / 2;
    if !rate.is_finite() || rate <= 0. {
        return vec![0.; frames];
    }
    let mut out = Vec::with_capacity(frames);
    let mut at = 0u32;
    for _ in 0..frames {
        let end_ms = at.saturating_add(FRAME_MS).min(duration_ms);
        let a = ((f64::from(at) * rate / 1000.).round() as usize).min(available);
        let b = ((f64::from(end_ms) * rate / 1000.).round() as usize)
            .min(available)
            .max(a);
        if a >= b {
            out.push(0.);
        } else {
            let stride = ((b - a) / 4096).max(1);
            let (mut sum, mut count) = (0f64, 0u32);
            let mut j = a;
            while j < b {
                let l = f64::from(samples[j * 2]);
                let r = f64::from(samples[j * 2 + 1]);
                sum += (l * l + r * r) * 0.5;
                count += 1;
                j += stride;
            }
            let value = (sum / f64::from(count.max(1))).sqrt() as f32;
            out.push(if value.is_finite() { value } else { 0. });
        }
        at = at.saturating_add(FRAME_MS);
    }
    out
}

/// `levels` as shares of the loudest one (`0..=1`); silence stays silence.
fn normalised(levels: &[f32]) -> Vec<f32> {
    let peak = levels
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .fold(0.0f32, f32::max);
    if peak <= 1e-9 {
        return vec![0.0; levels.len()];
    }
    levels
        .iter()
        .map(|v| {
            if v.is_finite() {
                (v / peak).clamp(0.0, 1.0)
            } else {
                0.0
            }
        })
        .collect()
}

/// Normalised levels gated by the threshold and smoothed over `smoothing` frames either side,
/// following AniCraft's `levels`/`normalised`/`shape` analysis.
fn shape(levels: &[f32], threshold: f32, smoothing: u32) -> Vec<f32> {
    let threshold = finite(threshold, 0.).clamp(0.0, 0.99);
    let gated: Vec<f32> = levels
        .iter()
        .map(|&value| {
            let value = if value.is_finite() {
                value.clamp(0.0, 1.0)
            } else {
                0.0
            };
            if value <= threshold || value <= 0.0 {
                0.0
            } else {
                (value - threshold) / (1.0 - threshold)
            }
        })
        .collect();
    let radius = smoothing.min(MAX_SMOOTHING) as usize;
    if radius == 0 || gated.len() < 2 {
        return gated;
    }
    let mut sums = Vec::with_capacity(gated.len() + 1);
    let mut sum = 0.0f64;
    sums.push(sum);
    for value in &gated {
        sum += f64::from(*value);
        sums.push(sum);
    }
    (0..gated.len())
        .map(|i| {
            let a = i.saturating_sub(radius);
            let b = (i + radius + 1).min(gated.len());
            let total = sums.get(b).copied().unwrap_or(sum) - sums.get(a).copied().unwrap_or(0.0);
            ((total / (b - a).max(1) as f64) as f32).clamp(0.0, 1.0)
        })
        .collect()
}

fn accent_peak(levels: &[f32], i: usize) -> bool {
    let value = levels.get(i).copied().unwrap_or(0.);
    if value < ACCENT_MIN {
        return false;
    }
    let previous = if i == 0 { 0. } else { levels[i - 1] };
    let next = levels.get(i + 1).copied().unwrap_or(0.);
    value > previous && value >= next
}

fn build_keys(
    levels: &[f32],
    duration_ms: u32,
    preset: Preset,
    params: &Params,
    height: f32,
) -> Vec<Key> {
    let mut keys = Vec::with_capacity(levels.len() + 1);
    let mut sign = 1.0f32;
    for (index, &level) in levels.iter().enumerate() {
        if preset == Preset::Shake && index > 0 && accent_peak(levels, index - 1) {
            sign = -sign;
        }
        let value = level.clamp(0., 1.) * params.strength.clamp(0., 1.);
        let mut key = Key::identity(index as u32 * FRAME_MS);
        match preset {
            Preset::Natural => {
                key.scale_y = 1. + params.scale_y * value;
            }
            Preset::Bounce => {
                key.dy = -params.lift * height.max(0.) * value;
                key.scale_y = 1. + params.scale_y * value;
            }
            Preset::Roar => {
                key.scale_x = 1. + params.scale_x * value;
                key.scale_y = 1. + params.scale_y * value;
                key.rotation = params.rotation * value;
            }
            Preset::Shake => {
                key.rotation = sign * params.rotation * value;
            }
            Preset::Music => {
                key.scale_x = 1. + params.scale_x * value;
                key.scale_y = 1. + params.scale_y * value;
                if params.flash {
                    key.alpha = (1. - params.alpha * value).clamp(0., 1.);
                }
            }
            Preset::Custom => {
                key.dx = params.dx * value;
                key.dy = params.dy * value;
                key.scale_x = 1. + params.scale_x * value;
                key.scale_y = 1. + params.scale_y * value;
                key.rotation = params.rotation * value;
                if params.flash {
                    key.alpha = (1. - params.alpha * value).clamp(0., 1.);
                }
            }
        }
        keys.push(key);
    }
    if keys.last().map(|key| key.ms) != Some(duration_ms) {
        keys.push(Key::identity(duration_ms));
    }
    if let Some(first) = keys.first_mut() {
        *first = Key::identity(first.ms);
    }
    if let Some(last) = keys.last_mut() {
        *last = Key::identity(last.ms);
    }
    keys
}

fn prepare(root: &Path, block: &V, objs: &[V], preset: Preset, params: Params) -> Result<Prepared> {
    let params = params.sanitized();
    let source = source_context(root, block, objs)?;
    let (samples, rate) = decode_audio(&source.path)?;
    let raw_levels = normalised(&frame_levels(&samples, rate, source.duration_ms));
    let shaped_levels = shape(&raw_levels, params.threshold, params.smoothing);
    let keys = build_keys(
        &shaped_levels,
        source.duration_ms,
        preset,
        &params,
        source.height,
    );
    let signature = full_signature(&source, preset, &params);
    let cheap = cheap_json(
        &source.line_id,
        &source.target,
        &source.model_id,
        &source.audio_path,
        source.duration_ms,
        source.height,
        preset,
        &params,
    );
    Ok(Prepared {
        source,
        preset,
        params,
        raw_levels,
        shaped_levels,
        keys,
        signature,
        cheap,
    })
}

fn validate_preview(
    root: &Path,
    block: &V,
    objs: &[V],
    preset: Preset,
    params: Params,
    preview: &Prepared,
) -> Result<()> {
    let params = params.sanitized();
    let source = source_context(root, block, objs)?;
    ensure!(
        full_signature(&source, preset, &params) == preview.signature,
        "预览已过期：配音、目标或参数已变化，请重新预览"
    );
    Ok(())
}

fn apply_layer(block: &mut V, preview: &Prepared) -> Option<String> {
    let id = block["ttsConfig"]["aaPerformance"]["id"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(uid);
    if !block["ttsConfig"].is_object() {
        block["ttsConfig"] = json!({});
    }
    let keys: Vec<V> = preview.keys.iter().copied().map(Key::to_json).collect();
    block["ttsConfig"]["aaPerformance"] = json!({
        "id": id.clone(),
        "lineId": preview.source.line_id.clone(),
        "instanceId": preview.source.target.clone(),
        "target": preview.source.target.clone(),
        "modelId": preview.source.model_id.clone(),
        "audioPath": preview.source.audio_path.clone(),
        "audioRevision": preview.source.revision.clone(),
        "rangeMs": [0, preview.source.duration_ms],
        "preset": preview.preset.key(),
        "params": params_json(&preview.params),
        "algorithmVersion": ALGORITHM_VERSION,
        "keys": keys,
    });
    Some(id)
}

fn delete_layer(block: &mut V) -> bool {
    block["ttsConfig"]
        .as_object_mut()
        .and_then(|cfg| cfg.remove("aaPerformance"))
        .is_some()
}

fn stored_cache_key(block: &V, objs: &[V], stored: &V) -> String {
    let target = target_for_block(block);
    let model = objs
        .iter()
        .find(|o| o["id"] == target)
        .map(|o| st(&o["extraInfo"], "modelId"))
        .unwrap_or("");
    json!({
        "audioPath": st(&block["ttsConfig"], "audioPath"),
        "lineId": st(block, "id"),
        "target": target,
        "modelId": model,
        "storedAudioPath": st(stored, "audioPath"),
        "storedLineId": st(stored, "lineId"),
        "storedTarget": st(stored, "target"),
        "storedModelId": st(stored, "modelId"),
        "storedRevision": stored["audioRevision"].clone(),
    })
    .to_string()
}

fn stored_stale(root: &Path, block: &V, objs: &[V], stored: &V) -> Option<String> {
    if !stored.is_object() {
        return Some("旧记录无效".into());
    }
    let current_audio = st(&block["ttsConfig"], "audioPath");
    if st(stored, "audioPath") != current_audio {
        return Some("配音已更换".into());
    }
    let target = target_for_block(block);
    if st(stored, "target") != target {
        return Some("说话对象已更换".into());
    }
    let line = st(block, "id");
    let stored_line = st(stored, "lineId");
    if !stored_line.is_empty() && !line.is_empty() && stored_line != line {
        return Some("片段已更换".into());
    }
    let Some(obj) = objs.iter().find(|o| o["id"] == target) else {
        return Some("说话对象不在当前场景".into());
    };
    if st(stored, "modelId") != st(&obj["extraInfo"], "modelId") {
        return Some("人物模型阶段已切换".into());
    }
    let revision = &stored["audioRevision"];
    if revision.is_null() {
        return Some("旧修饰层缺少音源版本，请重新生成".into());
    }
    let Ok(file) = crate::render::resolve(root, current_audio) else {
        return Some("配音文件缺失".into());
    };
    match crate::package::fingerprint(&file) {
        Ok(current) if current == *revision => None,
        Ok(_) => Some("配音内容已更改".into()),
        Err(_) => Some("无法校验配音内容".into()),
    }
}

fn percent(ui: &mut Ui, label: &str, value: &mut f32, min: f32, max: f32) {
    let mut shown = *value * 100.;
    let changed = ui
        .add(
            DragValue::new(&mut shown)
                .speed(0.1)
                .range(min..=max)
                .prefix(format!("{label} "))
                .suffix("%"),
        )
        .changed();
    if changed {
        *value = shown / 100.;
    }
}

fn pixels(ui: &mut Ui, label: &str, value: &mut f32) {
    ui.add(
        DragValue::new(value)
            .speed(1.)
            .range(-10000.0..=10000.0)
            .prefix(format!("{label} "))
            .suffix(" px"),
    );
}

fn degrees(ui: &mut Ui, label: &str, value: &mut f32) {
    ui.add(
        DragValue::new(value)
            .speed(0.1)
            .range(-180.0..=180.0)
            .prefix(format!("{label} "))
            .suffix("°"),
    );
}

fn draw_levels(ui: &mut Ui, preview: &Prepared) {
    use egui::{Color32, Sense, Shape, Stroke, vec2};
    let width = ui.available_width().max(120.);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 58.), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4., Color32::from_rgb(30, 33, 39));
    let top = rect.top() + 4.;
    let bottom = rect.bottom() - 4.;
    let count = preview.shaped_levels.len().max(1);
    let x_of = |index: f32| rect.left() + rect.width() * (index + 0.5) / count as f32;
    let y_of = |value: f32| bottom - value.clamp(0., 1.) * (bottom - top);
    let raw: Vec<_> = preview
        .raw_levels
        .iter()
        .enumerate()
        .map(|(index, &value)| egui::pos2(x_of(index as f32), y_of(value)))
        .collect();
    if raw.len() > 1 {
        painter.add(Shape::line(raw, Stroke::new(1., Color32::from_gray(96))));
    }
    let shaped: Vec<_> = preview
        .shaped_levels
        .iter()
        .enumerate()
        .map(|(index, &value)| egui::pos2(x_of(index as f32), y_of(value)))
        .collect();
    if shaped.len() > 1 {
        painter.add(Shape::line(
            shaped,
            Stroke::new(1.5, Color32::from_rgb(132, 194, 255)),
        ));
    }
    let threshold = y_of(preview.params.threshold.clamp(0., 1.));
    painter.line_segment(
        [
            egui::pos2(rect.left(), threshold),
            egui::pos2(rect.right(), threshold),
        ],
        Stroke::new(1., Color32::from_gray(120)),
    );
}

pub(super) fn panel(ui: &mut Ui, block: &mut V, root: &Path, objs: &[V]) {
    if block["type"] != "dialogue" {
        return;
    }
    let cfg = &block["ttsConfig"];
    if st(cfg, "audioPath").is_empty() {
        section(ui, "声音驱动表演", false, |ui| {
            ui.weak("先导入或合成配音，再生成声音驱动的动作修饰层。");
        });
        return;
    }
    let target = target_for_block(block).to_owned();
    if target.is_empty() {
        section(ui, "声音驱动表演", false, |ui| {
            ui.weak("本句未指定说话对象，跳过声音驱动表演。");
        });
        return;
    }
    if !objs.iter().any(|o| o["id"] == target) {
        section(ui, "声音驱动表演", false, |ui| {
            ui.weak("说话对象不在当前场景，跳过声音驱动表演。");
        });
        return;
    }
    let target_name = objs
        .iter()
        .find(|o| o["id"] == target)
        .map(|o| st(o, "name").to_owned())
        .unwrap_or_else(|| target.clone());
    let line = st(block, "id").to_owned();
    let audio = st(cfg, "audioPath").to_owned();
    let state_id = ui.make_persistent_id((
        "acting-state",
        root,
        line.clone(),
        audio.clone(),
        target.clone(),
    ));
    let mut state = ui
        .data(|data| data.get_temp::<State>(state_id))
        .unwrap_or_else(|| State::load(cfg));
    section(ui, "声音驱动表演", false, |ui| {
        ui.weak("从本句配音的真实音量生成独立修饰层；预览不写入工程。");
        ui.weak(format!("目标 {target_name}（{target}）"));
        ui.add(egui::Label::new(format!("音源 {audio}")).truncate());
        let previous_preset = state.preset;
        egui::ComboBox::from_id_salt("acting-preset")
            .selected_text(state.preset.label())
            .width(ui.available_width().min(220.))
            .show_ui(ui, |ui| {
                for preset in Preset::ALL {
                    ui.selectable_value(&mut state.preset, preset, preset.label());
                }
            });
        if state.preset != previous_preset {
            state.params = Params::defaults(state.preset);
            state.preview = None;
            state.notice = None;
            state.error = None;
        }
        ui.add(egui::Slider::new(&mut state.params.threshold, 0.0..=0.99).text("底噪阈值"));
        ui.add(egui::Slider::new(&mut state.params.strength, 0.0..=1.0).text("强度"));
        ui.add(
            egui::Slider::new(&mut state.params.smoothing, 0..=MAX_SMOOTHING).text("平滑（帧）"),
        );
        match state.preset {
            Preset::Natural => {
                percent(ui, "纵向伸缩", &mut state.params.scale_y, 0., 100.);
            }
            Preset::Bounce => {
                percent(ui, "上移身高", &mut state.params.lift, 0., 100.);
                percent(ui, "纵向伸缩", &mut state.params.scale_y, 0., 100.);
            }
            Preset::Roar => {
                percent(ui, "横向伸缩", &mut state.params.scale_x, 0., 100.);
                percent(ui, "纵向伸缩", &mut state.params.scale_y, 0., 100.);
                degrees(ui, "轻微旋转", &mut state.params.rotation);
            }
            Preset::Shake => {
                degrees(ui, "重音摇摆", &mut state.params.rotation);
                ui.weak("相邻重音方向交替，静音时回到基线。");
            }
            Preset::Music => {
                percent(ui, "横向峰值缩放", &mut state.params.scale_x, 0., 100.);
                percent(ui, "纵向峰值缩放", &mut state.params.scale_y, 0., 100.);
                ui.checkbox(&mut state.params.flash, "节奏闪光");
                if state.params.flash {
                    percent(ui, "透明度下降", &mut state.params.alpha, 0., 100.);
                } else {
                    ui.weak("透明度闪光默认关闭。");
                }
            }
            Preset::Custom => {
                pixels(ui, "横向位移", &mut state.params.dx);
                pixels(ui, "纵向位移", &mut state.params.dy);
                percent(ui, "横向伸缩", &mut state.params.scale_x, -50., 100.);
                percent(ui, "纵向伸缩", &mut state.params.scale_y, -50., 100.);
                degrees(ui, "旋转", &mut state.params.rotation);
                ui.checkbox(&mut state.params.flash, "透明度随音量变化");
                if state.params.flash {
                    percent(ui, "透明度下降", &mut state.params.alpha, 0., 100.);
                }
                ui.weak("自定义覆盖位移、缩放、旋转与透明度；元件帧、镜头与背景不在本修饰层内。");
            }
        }

        let stored = &block["ttsConfig"]["aaPerformance"];
        if stored.is_object() {
            let key = stored_cache_key(block, objs, stored);
            if state.stale_key.as_deref() != Some(key.as_str()) {
                state.stale = stored_stale(root, block, objs, stored);
                state.stale_key = Some(key);
            }
            if let Some(reason) = &state.stale {
                ui.colored_label(
                    egui::Color32::YELLOW,
                    format!("已过期：{reason}。旧结果保留，重新预览并应用后替换。"),
                );
            } else {
                ui.weak(format!("已应用 · {} 个动作键", arr(stored, "keys").len()));
            }
        } else {
            state.stale_key = None;
            state.stale = None;
        }

        ui.horizontal(|ui| {
            if let Some(rx) = &state.pending {
                let result = rx.lock().unwrap().try_recv();
                match result {
                    Err(mpsc::TryRecvError::Empty) => {
                        ui.spinner();
                        ui.label("分析配音中…");
                    }
                    output => {
                        state.pending = None;
                        match output.unwrap_or_else(|_| Err(anyhow::anyhow!("分析任务意外退出")))
                        {
                            Ok(preview) => state.preview = Some(Arc::new(preview)),
                            Err(err) => state.error = Some(err.to_string()),
                        }
                    }
                }
            } else if ui.button("生成预览").clicked() {
                let (tx, rx) = mpsc::channel();
                let root = root.to_owned();
                let input = block.clone();
                let targets: Vec<_> = objs.iter().filter(|o| o["id"] == target).cloned().collect();
                let (preset, params) = (state.preset, state.params);
                let ctx = ui.ctx().clone();
                state.preview = None;
                state.notice = None;
                state.error = None;
                state.pending = Some(Arc::new(Mutex::new(rx)));
                std::thread::spawn(move || {
                    let _ = tx.send(prepare(&root, &input, &targets, preset, params));
                    ctx.request_repaint();
                });
            }
            let cheap = block_cheap(block, objs, state.preset, &state.params);
            if state
                .preview
                .as_ref()
                .is_some_and(|preview| preview.cheap == cheap)
            {
                ui.weak("预览有效（未写入）");
            } else if state.preview.is_some() {
                ui.colored_label(egui::Color32::YELLOW, "设置或配音已变化，预览已过期");
            }
        });
        if let Some(preview) = state.preview.as_ref() {
            let cheap = block_cheap(block, objs, preview.preset, &preview.params);
            if preview.cheap == cheap {
                ui.weak(format!(
                    "{} 个动作键 · {} 个采样帧",
                    preview.keys.len(),
                    preview.shaped_levels.len()
                ));
                draw_levels(ui, preview);
            }
        }
        let cheap = block_cheap(block, objs, state.preset, &state.params);
        let preview_current = state
            .preview
            .as_ref()
            .is_some_and(|preview| preview.cheap == cheap);
        if ui
            .add_enabled(preview_current, egui::Button::new("应用到本句"))
            .clicked()
            && let Some(preview) = state.preview.clone()
        {
            match validate_preview(root, block, objs, state.preset, state.params, &preview) {
                Ok(()) => {
                    if let Some(id) = apply_layer(block, &preview) {
                        state.notice = Some(format!("已应用动作修饰层 {id}；手工动作保持不变。"));
                        state.error = None;
                    } else {
                        state.error = Some("无法写入配音设置".into());
                    }
                }
                Err(error) => {
                    state.error = Some(error.to_string());
                }
            }
        }
        let has_layer = block["ttsConfig"]["aaPerformance"].is_object();
        if ui
            .add_enabled(has_layer, egui::Button::new("删除修饰层"))
            .clicked()
            && delete_layer(block)
        {
            state.pending = None;
            state.preview = None;
            state.notice = Some("已删除动作修饰层；手工动作与配音设置保留。".into());
            state.error = None;
        }
        if let Some(notice) = &state.notice {
            ui.weak(notice);
        }
        if let Some(error) = &state.error {
            ui.colored_label(egui::Color32::LIGHT_RED, error);
        }
    });
    ui.data_mut(|data| data.insert_temp(state_id, state));
}

use crate::media::decode as decode_audio;

#[cfg(test)]
mod tests {
    use super::*;

    fn write_wav(path: &Path, samples: &[f32], rate: u32) -> Result<()> {
        let data_len = (samples.len() * 2) as u32;
        let mut wav = Vec::with_capacity(44 + samples.len() * 2);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * 2).to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        for &sample in samples {
            let value = (sample.clamp(-1., 1.) * 32767.) as i16;
            wav.extend_from_slice(&value.to_le_bytes());
        }
        std::fs::write(path, wav)?;
        Ok(())
    }

    fn voice(rate: u32, loud_ms: u32, total_ms: u32) -> Vec<f32> {
        let rate_f = rate as f32;
        (0..(rate * total_ms / 1000))
            .map(|index| {
                let ms = index as f32 * 1000. / rate_f;
                if ms >= loud_ms as f32 {
                    0.
                } else {
                    let phase = std::f32::consts::TAU * 440. * index as f32 / rate_f;
                    0.5 * phase.sin()
                }
            })
            .collect()
    }

    fn block() -> V {
        json!({
            "id": "line-1",
            "type": "dialogue",
            "instanceId": "actor",
            "actions": [{"id": "manual", "type": "set_transform", "target": "actor", "params": {"x": 77}}],
            "ttsConfig": {
                "duration": 800,
                "audioPath": "voice.wav",
                "aaLipKeys": [[0, "open"], [200, "rest"]],
                "aaLipThreshold": 0.08
            }
        })
    }

    fn objects() -> Vec<V> {
        vec![json!({
            "id": "actor",
            "type": "composite",
            "height": 500,
            "extraInfo": {"kind": "actor_cast", "modelId": "model-1"}
        })]
    }

    fn key_at(keys: &[Key], ms: u32) -> Key {
        *keys.iter().find(|key| key.ms == ms).expect("key at time")
    }

    #[test]
    fn target_matches_mouth_speaker() {
        let mut value = block();
        assert_eq!(target_for_block(&value), "actor");
        value["instanceId"] = json!("other");
        assert_eq!(target_for_block(&value), "other");
        assert_eq!(
            target_for_block(&json!({"type":"narration","instanceId":"x"})),
            ""
        );
        assert_eq!(
            target_for_block(&json!({"type":"action","instanceId":"x"})),
            ""
        );
    }

    #[test]
    fn presets_match_their_default_full_strength() {
        let natural = Params::defaults(Preset::Natural);
        assert_eq!(natural.scale_y, 0.02);
        let bounce = Params::defaults(Preset::Bounce);
        assert_eq!((bounce.lift, bounce.scale_y), (0.06, 0.08));
        let roar = Params::defaults(Preset::Roar);
        assert_eq!((roar.scale_x, roar.scale_y), (0.10, 0.10));
        assert!(roar.rotation > 0.);
        assert_eq!(Params::defaults(Preset::Shake).rotation, 5.0);
        let music = Params::defaults(Preset::Music);
        assert!(!music.flash);
        assert!(music.scale_x > 0. && music.alpha > 0.);

        let full = build_keys(&[1., 1., 1.], 120, Preset::Natural, &natural, 500.);
        assert_eq!(full[0], Key::identity(0));
        assert!((full[1].scale_y - 1.02).abs() < 1e-6);
        assert_eq!(full.last().unwrap().scale_y, 1.);
        let bounce_keys = build_keys(&[1., 1., 1.], 120, Preset::Bounce, &bounce, 500.);
        assert!((bounce_keys[1].dy + 30.).abs() < 1e-4);
        assert!((bounce_keys[1].scale_y - 1.08).abs() < 1e-6);
        let roar_keys = build_keys(&[1., 1., 1.], 120, Preset::Roar, &roar, 500.);
        assert!((roar_keys[1].scale_x - 1.1).abs() < 1e-6);
        let music_keys = build_keys(&[1., 1., 1.], 120, Preset::Music, &music, 500.);
        assert_eq!(music_keys[1].alpha, 1.);
        let mut flashing = music;
        flashing.flash = true;
        let flash_keys = build_keys(&[1., 1., 1.], 120, Preset::Music, &flashing, 500.);
        assert!(flash_keys[1].alpha < 1.);
    }

    #[test]
    fn levels_are_normalised_gated_and_smoothed() {
        let levels = normalised(&[0., 0.5, 1.]);
        assert_eq!(levels, vec![0., 0.5, 1.]);
        assert_eq!(normalised(&[0., 0., 0.]), vec![0., 0., 0.]);
        let gated = shape(&levels, 0.25, 0);
        assert_eq!(gated[0], 0.);
        assert!((gated[1] - (0.5 - 0.25) / 0.75).abs() < 1e-6);
        assert_eq!(gated[2], 1.);
        let smoothed = shape(&[0., 1., 0.], 0., 1);
        assert!((smoothed[0] - 0.5).abs() < 1e-6);
        assert!((smoothed[1] - 1. / 3.).abs() < 1e-6);
        assert!((smoothed[2] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn shake_alternates_on_accents_and_is_zero_in_silence() {
        let params = Params::defaults(Preset::Shake);
        let levels = [0., 0.8, 0., 0.8, 0., 0.];
        let keys = build_keys(&levels, 240, Preset::Shake, &params, 500.);
        assert_eq!(keys.first().unwrap().rotation, 0.);
        assert!(keys[1].rotation > 0.);
        assert_eq!(keys[2].rotation, 0.);
        assert!(keys[3].rotation < 0.);
        assert_eq!(keys[4].rotation, 0.);
        assert_eq!(keys.last().unwrap().rotation, 0.);
    }

    #[test]
    fn real_wav_volume_generates_adjustable_keys_with_unit_ends() -> Result<()> {
        let dir = tempfile::tempdir()?;
        write_wav(
            &dir.path().join("voice.wav"),
            &voice(16000, 400, 800),
            16000,
        )?;
        let block = block();
        let objs = objects();
        let mut params = Params::defaults(Preset::Natural);
        params.threshold = 0.05;
        params.smoothing = 0;
        let preview = prepare(dir.path(), &block, &objs, Preset::Natural, params)?;
        assert_eq!(preview.keys.first(), Some(&Key::identity(0)));
        assert_eq!(preview.keys.last().unwrap().ms, 800);
        assert_eq!(preview.keys.last(), Some(&Key::identity(800)));
        assert!(preview.raw_levels[0] > 0.9);
        assert_eq!(preview.raw_levels[15], 0.);
        assert!(key_at(&preview.keys, 160).scale_y > 1.01);
        assert_eq!(key_at(&preview.keys, 600).scale_y, 1.);
        assert_eq!(key_at(&preview.keys, 760).scale_y, 1.);
        assert!(preview.keys.windows(2).all(|pair| pair[0].ms < pair[1].ms));
        let weaker = prepare(
            dir.path(),
            &block,
            &objs,
            Preset::Natural,
            Params {
                strength: 0.5,
                ..params
            },
        )?;
        assert!(key_at(&weaker.keys, 160).scale_y < key_at(&preview.keys, 160).scale_y);
        let muted = prepare(
            dir.path(),
            &block,
            &objs,
            Preset::Natural,
            Params {
                strength: 0.,
                ..params
            },
        )?;
        assert!(muted.keys.iter().all(|key| key.scale_y == 1.));
        Ok(())
    }

    #[test]
    fn silent_source_produces_unit_keys_only() -> Result<()> {
        let dir = tempfile::tempdir()?;
        write_wav(&dir.path().join("voice.wav"), &vec![0.; 16000], 16000)?;
        let preview = prepare(
            dir.path(),
            &block(),
            &objects(),
            Preset::Shake,
            Params::defaults(Preset::Shake),
        )?;
        assert!(preview.keys.iter().all(|key| *key == Key::identity(key.ms)));
        assert_eq!(preview.keys.first().unwrap().ms, 0);
        assert_eq!(preview.keys.last().unwrap().ms, 800);
        Ok(())
    }

    #[test]
    fn apply_replaces_only_the_generated_layer_and_delete_keeps_manual_actions() -> Result<()> {
        let dir = tempfile::tempdir()?;
        write_wav(
            &dir.path().join("voice.wav"),
            &voice(16000, 400, 800),
            16000,
        )?;
        let mut block = block();
        let objs = objects();
        let manual = block["actions"].clone();
        let preview = prepare(
            dir.path(),
            &block,
            &objs,
            Preset::Natural,
            Params::defaults(Preset::Natural),
        )?;
        validate_preview(
            dir.path(),
            &block,
            &objs,
            Preset::Natural,
            Params::defaults(Preset::Natural),
            &preview,
        )?;
        let id = apply_layer(&mut block, &preview).expect("generated layer id");
        assert_eq!(block["actions"], manual);
        assert_eq!(block["ttsConfig"]["audioPath"], "voice.wav");
        assert_eq!(
            block["ttsConfig"]["aaLipKeys"],
            json!([[0, "open"], [200, "rest"]])
        );
        let performance = &block["ttsConfig"]["aaPerformance"];
        assert_eq!(performance["id"], id);
        assert_eq!(performance["target"], "actor");
        assert_eq!(performance["instanceId"], "actor");
        assert_eq!(performance["audioPath"], "voice.wav");
        assert_eq!(performance["preset"], "natural");
        assert_eq!(performance["algorithmVersion"], ALGORITHM_VERSION);
        assert_eq!(performance["rangeMs"], json!([0, 800]));
        assert_eq!(performance["keys"][0], json!([0, 0., 0., 1., 1., 0., 1.]));
        let last = performance["keys"].as_array().unwrap().last().unwrap();
        assert_eq!(last[0], 800);
        assert_eq!(last[6], 1.);
        let first_id = performance["id"].clone();
        let _ = apply_layer(&mut block, &preview).expect("stable layer id");
        assert_eq!(block["ttsConfig"]["aaPerformance"]["id"], first_id);
        assert_eq!(block["actions"], manual);

        assert!(delete_layer(&mut block));
        assert!(block["ttsConfig"]["aaPerformance"].is_null());
        assert_eq!(block["actions"], manual);
        assert_eq!(block["ttsConfig"]["audioPath"], "voice.wav");
        assert!(!delete_layer(&mut block));
        Ok(())
    }

    #[test]
    fn stale_source_target_model_and_audio_are_detected() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let wav = dir.path().join("voice.wav");
        write_wav(&wav, &voice(16000, 400, 800), 16000)?;
        let mut block = block();
        let objs = objects();
        let preview = prepare(
            dir.path(),
            &block,
            &objs,
            Preset::Natural,
            Params::defaults(Preset::Natural),
        )?;
        apply_layer(&mut block, &preview).expect("layer");
        let stored = block["ttsConfig"]["aaPerformance"].clone();
        assert_eq!(stored_stale(dir.path(), &block, &objs, &stored), None);

        let mut changed = block.clone();
        changed["instanceId"] = json!("other");
        assert!(
            stored_stale(dir.path(), &changed, &objs, &stored)
                .is_some_and(|reason| reason.contains("说话对象"))
        );

        let mut changed_objs = objs.clone();
        changed_objs[0]["extraInfo"]["modelId"] = json!("model-2");
        assert!(
            stored_stale(dir.path(), &block, &changed_objs, &stored)
                .is_some_and(|reason| reason.contains("模型"))
        );

        write_wav(&wav, &voice(16000, 200, 800), 16000)?;
        assert!(
            stored_stale(dir.path(), &block, &objs, &stored)
                .is_some_and(|reason| reason.contains("配音内容"))
        );

        let mut changed_audio = block.clone();
        changed_audio["ttsConfig"]["audioPath"] = json!("missing.wav");
        assert!(
            stored_stale(dir.path(), &changed_audio, &objs, &stored)
                .is_some_and(|reason| reason.contains("配音"))
        );

        write_wav(&wav, &voice(16000, 400, 800), 16000)?;
        let mut current = objs.clone();
        current.clear();
        assert!(
            stored_stale(dir.path(), &block, &current, &stored)
                .is_some_and(|reason| reason.contains("不在当前场景"))
        );
        Ok(())
    }

    #[test]
    fn expired_preview_is_rejected_before_apply() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let wav = dir.path().join("voice.wav");
        write_wav(&wav, &voice(16000, 400, 800), 16000)?;
        let block = block();
        let objs = objects();
        let params = Params::defaults(Preset::Natural);
        let preview = prepare(dir.path(), &block, &objs, Preset::Natural, params)?;
        validate_preview(dir.path(), &block, &objs, Preset::Natural, params, &preview)?;
        assert!(
            validate_preview(
                dir.path(),
                &block,
                &objs,
                Preset::Natural,
                Params {
                    strength: 0.5,
                    ..params
                },
                &preview,
            )
            .is_err()
        );
        write_wav(&wav, &voice(16000, 200, 800), 16000)?;
        assert!(
            validate_preview(dir.path(), &block, &objs, Preset::Natural, params, &preview).is_err()
        );
        Ok(())
    }
}
