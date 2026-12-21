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

const MAX_CLIPS: usize = 24;
const MAX_STREAMS: usize = 2;
const MAX_FRAMES: usize = 48;
const MAX_BYTES: usize = 96 * 1024 * 1024;

#[derive(Default)]
pub(super) struct Videos {
    clips: VecDeque<(String, OpenClip)>,
    streams: VecDeque<(String, Stream)>,
    frames: Cache<FrameTexture>,
}

enum OpenClip {
    Open(Arc<Clip>),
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
    fn get(&mut self, url: &str, index: u64) -> Option<T> {
        let i = self
            .slots
            .iter()
            .position(|s| s.url == url && s.index == index)?;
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

    fn insert(&mut self, url: &str, index: u64, value: T, weight: usize) {
        self.weight += weight;
        self.slots.push_back(Slot {
            url: url.into(),
            index,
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

pub(super) fn source<'a>(p: &'a V, o: &'a V, f: &Frame) -> Option<(&'a str, f64, bool)> {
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
    ) -> Result<FrameTexture> {
        let clips = &mut self.videos.clips;
        let existing = clips
            .iter()
            .position(|(u, _)| u == url)
            .and_then(|i| clips.remove(i));
        let (clip, first) = match existing {
            Some((url, OpenClip::Open(clip))) => {
                clips.push_back((url, OpenClip::Open(clip.clone())));
                (clip, None)
            }
            Some((url, OpenClip::Failed(at, e))) if at.elapsed() < Duration::from_secs(3) => {
                clips.push_back((url, OpenClip::Failed(at, e.clone())));
                bail!(e);
            }
            _ => {
                let open = resolve(&self.root, url).and_then(|path| Clip::open(&path));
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
                        let clip = Arc::new(clip);
                        clips.push_back((url.into(), OpenClip::Open(clip.clone())));
                        (clip, Some(first))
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
        if let Some(cached) = self.videos.frames.get(url, index) {
            return Ok(cached);
        }
        let weight = clip.frame_bytes() + clip.frame_bytes().div_ceil(32);
        self.videos.frames.make_room(weight)?;
        let img = match first.filter(|_| index == 0) {
            Some(first) => first,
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
        let limit = self.device.limits().max_texture_dimension_2d;
        ensure!(
            img.width() <= limit && img.height() <= limit,
            "视频纹理超出设备尺寸上限"
        );
        let alpha = AlphaMap::from_image(&img);
        let group = self.upload_sprite(&img);
        let frame = FrameTexture { group, alpha };
        self.videos.frames.insert(url, index, frame.clone(), weight);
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
            c.insert("a", index, index, weight);
        }
        assert!(c.make_room(1).is_err());
        for slot in &mut c.slots {
            slot.used_this_draw = false;
        }
        assert_eq!(c.get("a", 0), Some(0));
        c.make_room(weight)?;
        assert_eq!(c.get("a", 1), None);
        c.insert("b", 1, 3, weight);
        assert_eq!(c.get("b", 1), Some(3));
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
            source(&project, &object, &frame),
            Some(("assets/v.webm", 250., true))
        );
        frame.setup = true;
        assert_eq!(
            source(&project, &object, &frame),
            Some(("assets/v.webm", 0., true))
        );
        project["assets"]["props"][0]["stillFrameSource"] = "custom".into();
        project["assets"]["props"][0]["stillFrameCustomUrl"] = "assets/still.png".into();
        assert!(source(&project, &object, &frame).is_none());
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
