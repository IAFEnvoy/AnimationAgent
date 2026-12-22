//! Bounded video textures and a small number of pull-driven FFmpeg decoders.
//! This cache is separate from static sprites: clips do not keep their frames
//! forever, and a seek never writes PNGs into the document or the preview cache.
use super::{Frame, Renderer, V, material, resolve, st, transform::AlphaMap};
use crate::media::video::{Clip, Stream};
use anyhow::{Result, bail, ensure};
use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};

mod proxy;

const MAX_CLIPS: usize = 24;
const MAX_STREAMS: usize = 2;
const MAX_FRAMES: usize = 48;
const MAX_BYTES: usize = 96 * 1024 * 1024;

#[derive(Default)]
pub(super) struct Videos {
    clips: VecDeque<(String, OpenClip)>,
    streams: VecDeque<(String, Stream)>,
    frames: Cache<FrameTexture>,
    reverse: ReverseWindow,
}

// Decode a small forward run once, then serve descending indices. Never retain
// more than one 48 MiB window, even if multiple reversed clips share the stage.
#[derive(Default)]
struct ReverseWindow {
    key: String,
    first: u64,
    frames: Vec<image::RgbaImage>,
}
impl ReverseWindow {
    fn take(&mut self, key: &str, index: u64) -> Option<image::RgbaImage> {
        if self.key != key || index < self.first || index - self.first >= self.frames.len() as u64 {
            return None;
        }
        self.frames.truncate((index - self.first) as usize + 1);
        self.frames.pop()
    }
    fn read(&mut self, key: &str, index: u64, clip: &Clip) -> Result<image::RgbaImage> {
        if let Some(frame) = self.take(key, index) {
            return Ok(frame);
        }
        self.frames.clear();
        self.key = key.to_owned();
        let count = (48 * 1024 * 1024 / clip.frame_bytes()).clamp(1, 24) as u64;
        self.first = index.saturating_sub(count - 1);
        let mut stream = clip.stream(self.first)?;
        for frame in self.first..index {
            self.frames.push(stream.read(frame)?);
        }
        stream.read(index)
    }
}
#[test]
fn reverse_window_respects_replacement_and_skipped_frames() {
    let mut w = ReverseWindow {
        key: "a".into(),
        first: 7,
        frames: (7..11).map(|x| image::RgbaImage::new(x, 1)).collect(),
    };
    assert!(w.take("b", 9).is_none());
    assert_eq!(w.take("a", 9).unwrap().width(), 9);
    assert!(w.take("a", 10).is_none());
    assert_eq!(w.take("a", 7).unwrap().width(), 7);
    assert!(w.take("a", 6).is_none());
}

enum OpenClip {
    Open(Arc<Clip>, Option<[u32; 2]>),
    Failed(Instant, String),
}

#[derive(Clone)]
pub(super) struct FrameTexture {
    pub(super) group: wgpu::BindGroup,
    pub(super) alpha: Option<AlphaMap>,
}

struct Slot<T> {
    url: String,
    index: u64,
    crop: [f32; 4],
    value: T,
    weight: usize,
    used_this_draw: bool,
}

struct Cache<T> {
    slots: VecDeque<Slot<T>>,
    weight: usize,
}
impl<T> Default for Cache<T> {
    fn default() -> Self {
        Self {
            slots: VecDeque::new(),
            weight: 0,
        }
    }
}
impl<T: Clone> Cache<T> {
    fn get(&mut self, url: &str, index: u64, crop: [f32; 4]) -> Option<T> {
        let i = self
            .slots
            .iter()
            .position(|s| s.url == url && s.index == index && s.crop == crop)?;
        let mut slot = self.slots.remove(i).unwrap();
        slot.used_this_draw = true;
        let value = slot.value.clone();
        self.slots.push_back(slot);
        Some(value)
    }

    fn make_room(&mut self, weight: usize) -> Result<()> {
        while self.slots.len() >= MAX_FRAMES || self.weight + weight > MAX_BYTES {
            // Encoded draws still retain bind groups used during this pass.
            // Do not count their bytes as freed until the next pass.
            let Some(i) = self.slots.iter().position(|s| !s.used_this_draw) else {
                bail!("同一画面的视频纹理超出缓存上限");
            };
            self.weight -= self.slots.remove(i).unwrap().weight;
        }
        Ok(())
    }

    fn insert(&mut self, url: &str, index: u64, crop: [f32; 4], value: T, weight: usize) {
        self.weight += weight;
        self.slots.push_back(Slot {
            url: url.into(),
            index,
            crop,
            value,
            weight,
            used_this_draw: true,
        });
    }
}

impl Videos {
    pub(super) fn begin_draw(&mut self) {
        for slot in &mut self.frames.slots {
            slot.used_this_draw = false;
        }
    }
}

pub(super) fn project_has_video(p: &V) -> bool {
    ["backgrounds", "props"].into_iter().any(|k| {
        p["assets"][k]
            .as_array()
            .is_some_and(|assets| assets.iter().any(|a| a["type"] == "video"))
    })
}

pub(super) enum Source<'a> {
    Static,
    Hidden,
    Video(&'a str, f64, bool, [f32; 4]),
}

pub(super) fn source<'a>(p: &'a V, o: &'a V, f: &Frame) -> Source<'a> {
    let a = material(p, o);
    if o["aaVideoAudioOnly"] == true {
        return Source::Hidden;
    }
    if a["type"] == "video" && o["videoClip"].is_object() {
        let clip = crate::timeline::VideoClip::read(o, a);
        let time = if f.setup {
            clip.picture_time(o, clip.start_ms)
                .unwrap_or(clip.source_in_ms)
        } else if let Some(t) = clip.picture_time(o, f.time) {
            t
        } else {
            return Source::Hidden;
        };
        // Instance timing already accounts for looping.
        return Source::Video(st(a, "url"), time.into(), false, clip.crop);
    }
    match legacy_source(p, o, f) {
        Some((url, t, repeat)) => Source::Video(url, t, repeat, [0.; 4]),
        None => Source::Static,
    }
}

fn crop_image(img: image::RgbaImage, [left, top, right, bottom]: [f32; 4]) -> image::RgbaImage {
    let (w, h) = img.dimensions();
    let span = |size: u32, start: f32, end: f32| {
        let edge = |v: f32| (v * size as f32).round() as u32;
        let first = edge(start).min(size - 1);
        (first, edge(1. - end).clamp(first + 1, size) - first)
    };
    let (x, width) = span(w, left, right);
    let (y, height) = span(h, top, bottom);
    if (width, height) == (w, h) {
        img
    } else {
        image::imageops::crop_imm(&img, x, y, width, height).to_image()
    }
}

fn legacy_source<'a>(p: &'a V, o: &'a V, f: &Frame) -> Option<(&'a str, f64, bool)> {
    let a = material(p, o);
    if a["type"] != "video"
        || (f.setup
            && a["stillFrameSource"] == "custom"
            && !st(a, "stillFrameCustomUrl").is_empty())
    {
        return None;
    }
    let time = if f.setup {
        0.
    } else {
        o["_frameTime"].as_f64().unwrap_or(f64::from(f.time))
    };
    Some((
        st(a, "url"),
        time,
        o["_loop"].as_bool().unwrap_or(a["loop"] != false),
    ))
}

impl Renderer {
    pub(super) fn video_frame(
        &mut self,
        url: &str,
        time: f64,
        repeat: bool,
        reverse: bool,
        crop: [f32; 4],
    ) -> Result<FrameTexture> {
        let path = resolve(&self.root, url)?;
        let revision = proxy::revision(&path).ok();
        let preview = proxy::enabled(self.playback.sequential, std::thread::current().name());
        // Namespace all three LRUs, not just the on-disk samples. A replacement
        // must never reuse the old decoder, frame or negative probe result.
        let key = match &revision {
            Some(stamp) => format!("{preview}:{stamp}:{url}"),
            None => {
                // Without a reliable timestamp, do not reuse even in-memory frames.
                use std::sync::atomic::{AtomicU64, Ordering};
                static NEXT: AtomicU64 = AtomicU64::new(0);
                format!("unstamped:{}:{url}", NEXT.fetch_add(1, Ordering::Relaxed))
            }
        };
        let url = key.as_str();
        let clips = &mut self.videos.clips;
        let existing = clips
            .iter()
            .position(|(u, _)| u == url)
            .and_then(|i| clips.remove(i));
        let (clip, size, first) = match existing {
            Some((url, OpenClip::Open(clip, size))) => {
                clips.push_back((url, OpenClip::Open(clip.clone(), size)));
                (clip, size, None)
            }
            Some((url, OpenClip::Failed(at, e))) if at.elapsed() < Duration::from_secs(3) => {
                clips.push_back((url, OpenClip::Failed(at, e.clone())));
                bail!(e);
            }
            _ => {
                let open = Clip::open(&path);
                if clips.len() == MAX_CLIPS {
                    if let Some((expired, _)) = clips.pop_front() {
                        self.videos.streams.retain(|(u, _)| u != &expired);
                        // Assets are immutable within a document, but an evicted
                        // clip may have been replaced on disk before it reopens.
                        let cache = &mut self.videos.frames;
                        cache.slots.retain(|slot| {
                            if slot.url == expired && !slot.used_this_draw {
                                cache.weight -= slot.weight;
                                false
                            } else {
                                true
                            }
                        });
                    }
                }
                match open {
                    Ok((clip, first)) => {
                        let size = if preview {
                            proxy::dimensions(first.width(), first.height())
                        } else {
                            None
                        };
                        let clip = Arc::new(clip);
                        clips.push_back((url.into(), OpenClip::Open(clip.clone(), size)));
                        (clip, size, Some(first))
                    }
                    Err(e) => {
                        clips.push_back((
                            url.into(),
                            OpenClip::Failed(Instant::now(), format!("{e:#}")),
                        ));
                        return Err(e);
                    }
                }
            }
        };
        let index = clip.index(time, repeat);
        if let Some(cached) = self.videos.frames.get(url, index, crop) {
            return Ok(cached);
        }
        let bytes = size.map_or_else(|| clip.frame_bytes(), |[w, h]| (w * h * 4) as usize);
        let weight = bytes + bytes.div_ceil(32);
        self.videos.frames.make_room(weight)?;
        let sample = size.map(|size| proxy::Sample::new(size, revision.as_deref(), index));
        let img = if let Some(img) = sample.as_ref().and_then(proxy::Sample::load) {
            img
        } else {
            let img = match first.filter(|_| index == 0) {
                Some(first) => first,
                None if reverse => {
                    if self.videos.streams.len() == MAX_STREAMS {
                        self.videos.streams.pop_front();
                    }
                    self.videos.reverse.read(url, index, &clip)?
                }
                None => {
                    let streams = &mut self.videos.streams;
                    let stream = streams
                        .iter()
                        .position(|(u, _)| u == url)
                        .and_then(|i| streams.remove(i))
                        .map(|(_, s)| s);
                    let mut stream = match stream {
                        Some(stream) if stream.can_read(index) => stream,
                        other => {
                            drop(other);
                            if streams.len() == MAX_STREAMS {
                                streams.pop_front();
                            }
                            clip.stream(index)?
                        }
                    };
                    let frame = stream.read(index)?;
                    streams.push_back((url.into(), stream));
                    frame
                }
            };
            match sample {
                Some(sample) => sample.generate(&img),
                None => img,
            }
        };
        let img = crop_image(img, crop);
        let limit = self.device.limits().max_texture_dimension_2d;
        ensure!(
            img.width() <= limit && img.height() <= limit,
            "视频纹理超出设备尺寸上限"
        );
        let alpha = AlphaMap::from_image(&img);
        let group = self.upload_sprite(&img);
        let frame = FrameTexture { group, alpha };
        self.videos
            .frames
            .insert(url, index, crop, frame.clone(), weight);
        Ok(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_cache_evicts_old_entries_and_pins_live_draws() -> Result<()> {
        let mut c = Cache::default();
        let weight = MAX_BYTES / 2;
        for index in 0..2 {
            c.make_room(weight)?;
            c.insert("a", index, [0.; 4], index, weight);
        }
        assert!(c.make_room(1).is_err());
        for slot in &mut c.slots {
            slot.used_this_draw = false;
        }
        assert_eq!(c.get("a", 0, [0.; 4]), Some(0));
        c.make_room(weight)?;
        assert_eq!(c.get("a", 1, [0.; 4]), None);
        c.insert("b", 1, [0.; 4], 3, weight);
        assert_eq!(c.get("b", 1, [0.; 4]), Some(3));
        assert_eq!(c.weight, MAX_BYTES);
        Ok(())
    }

    #[test]
    fn video_material_respects_setup_local_time_and_loop_override() {
        let object =
            serde_json::json!({"type":"prop","refId":"video","_frameTime":250,"_loop":true});
        let mut project = serde_json::json!({"assets":{"props":[{"id":"video","type":"video","loop":false,"url":"assets/v.webm"}]}});
        let mut frame = Frame {
            setup: false,
            objects: vec![],
            camera: V::Null,
            subtitle: String::new(),
            subtitle_style: V::Null,
            time: 400.,
        };
        assert!(project_has_video(&project));
        assert_eq!(
            legacy_source(&project, &object, &frame),
            Some(("assets/v.webm", 250., true))
        );
        frame.setup = true;
        assert_eq!(
            legacy_source(&project, &object, &frame),
            Some(("assets/v.webm", 0., true))
        );
        project["assets"]["props"][0]["stillFrameSource"] = "custom".into();
        project["assets"]["props"][0]["stillFrameCustomUrl"] = "assets/still.png".into();
        assert!(legacy_source(&project, &object, &frame).is_none());
        let mut instance = object;
        instance["videoClip"] = serde_json::json!({"startMs":200,"sourceInMs":1000,"sourceOutMs":2000,"playbackRate":2,"endMode":"hide","crop":{"left":0.25}});
        let check = |frame: &Frame, expected: Option<f64>| match (
            expected,
            source(&project, &instance, frame),
        ) {
            (None, Source::Hidden) => (),
            (Some(t), Source::Video("assets/v.webm", actual, false, crop)) => {
                assert_eq!(actual, t);
                assert_eq!(crop, [0.25, 0., 0., 0.]);
            }
            _ => panic!("unexpected video visibility at {}", frame.time),
        };
        check(&frame, Some(1000.));
        frame.setup = false;
        for (time, expected) in [
            (199., None),
            (200., Some(1000.)),
            (400., Some(1400.)),
            (700., None),
        ] {
            frame.time = time;
            check(&frame, expected);
        }
    }

    #[test]
    fn crop_is_instance_specific_and_preserves_alpha() {
        let crop = [0.25, 0.5, 0.125, 0.25];
        let img = image::RgbaImage::from_fn(8, 8, |x, y| {
            image::Rgba([x as u8, y as u8, 0, (x + y) as u8])
        });
        let out = crop_image(img, crop);
        assert_eq!(out.dimensions(), (5, 2));
        assert_eq!(out.get_pixel(0, 0).0, [2, 4, 0, 6]);
        assert_eq!(out.get_pixel(4, 1).0, [6, 5, 0, 11]);
        let mut cache = Cache::default();
        cache.insert("a", 0, crop, 42, 1);
        assert_eq!(cache.get("a", 0, [0.; 4]), None);
        assert_eq!(cache.get("a", 0, crop), Some(42));
    }

    #[test]
    #[ignore = "requires a graphics adapter and complete FFmpeg with libvpx on PATH"]
    fn video_renderer_composes_transparency_and_rewinds() -> Result<()> {
        use serde_json::json;
        let root = tempfile::tempdir()?;
        std::fs::write(
            root.path().join("v.webm"),
            include_bytes!("../engine/media/video-fixtures/alpha.webm"),
        )?;
        let project =
            json!({"assets":{"props":[{"id":"v","type":"video","url":"v.webm","loop":false}]}});
        let mut frame = Frame {
            setup: false,
            objects: vec![
                json!({"id":"o","refId":"v","type":"prop","x":0,"y":0,"width":32,"height":16,"receiveLighting":false}),
            ],
            camera: json!({"x":0,"y":0,"width":32,"height":16,"zoom":1}),
            subtitle: String::new(),
            subtitle_style: V::Null,
            time: 0.,
        };
        let mut r = Renderer::headless(32, 16)?;
        r.transparent_output = true;
        let mut draw = |time| -> Result<Vec<u8>> {
            frame.time = time;
            r.draw(root.path(), &project, &frame);
            ensure!(r.warning.is_empty(), "{}", r.warning);
            r.pixels()
        };
        let first = draw(0.)?;
        let alpha = |x| first[(8 * 32 + x) * 4 + 3];
        assert_eq!(alpha(4usize), 0);
        assert!((120..=134).contains(&alpha(14)));
        assert_eq!(alpha(26), 255);
        assert_ne!(draw(900.)?, first);
        assert_eq!(draw(9000.)?, draw(1700.)?);
        assert_eq!(draw(0.)?, first);
        Ok(())
    }
}
