//! Non-destructive source windows. All clocks and fades are in milliseconds;
//! fades and placement are in scene time, in/out points in source time.
use super::{V, json, n, st};

#[derive(Debug, Clone, PartialEq)]
pub struct VideoClip {
    pub source_in_ms: f32,
    pub source_out_ms: f32,
    pub start_ms: f32,
    pub playback_rate: f32,
    pub end_mode: String,
    pub audio_enabled: bool,
    pub volume: f32,
    pub fade_in_ms: f32,
    pub fade_out_ms: f32,
    pub crop: [f32; 4],
}

impl VideoClip {
    pub fn read(o: &V, asset: &V) -> Self {
        let v = &o["videoClip"];
        let limit = n(asset, "durationMs", n(v, "sourceOutMs", 1.)).clamp(1., 86_400_000.);
        let source_in_ms = n(v, "sourceInMs", 0.).clamp(0., limit - 1.);
        let source_out_ms = n(v, "sourceOutMs", limit).max(source_in_ms + 1.).min(limit);
        let edge = |key| n(&v["crop"], key, 0.).clamp(0., 0.99);
        let (l, t) = (edge("left"), edge("top"));
        let mut clip = Self {
            source_in_ms,
            source_out_ms,
            start_ms: n(v, "startMs", 0.).clamp(0., 86_400_000.),
            playback_rate: n(v, "playbackRate", 1.).clamp(0.25, 4.),
            end_mode: match st(v, "endMode") {
                "loop" => "loop",
                "hold" => "hold",
                "hide" => "hide",
                _ if asset["loop"] == true => "loop",
                _ => "hide",
            }
            .into(),
            audio_enabled: v["audioEnabled"] == true,
            volume: n(v, "volume", 1.).clamp(0., 2.),
            fade_in_ms: n(v, "fadeInMs", 0.),
            fade_out_ms: n(v, "fadeOutMs", 0.),
            crop: [
                l,
                t,
                edge("right").min(0.99 - l),
                edge("bottom").min(0.99 - t),
            ],
        };
        let duration = clip.duration_ms();
        clip.fade_in_ms = clip.fade_in_ms.clamp(0., duration);
        clip.fade_out_ms = clip.fade_out_ms.clamp(0., duration);
        clip
    }
    pub fn duration_ms(&self) -> f32 {
        (self.source_out_ms - self.source_in_ms).max(1.) / self.playback_rate.clamp(0.25, 4.)
    }
    pub fn source_time(&self, scene_ms: f32) -> Option<f32> {
        let elapsed = scene_ms - self.start_ms;
        if elapsed < 0. || !elapsed.is_finite() {
            return None;
        }
        let duration = self.duration_ms();
        let local = if elapsed < duration {
            elapsed
        } else {
            match self.end_mode.as_str() {
                "loop" => elapsed.rem_euclid(duration),
                "hold" => return Some((self.source_out_ms - 1.).max(self.source_in_ms)),
                _ => return None,
            }
        };
        Some((self.source_in_ms + local * self.playback_rate).min(self.source_out_ms.next_down()))
    }
    // A freeze replaces frames in the source window without moving sound or later clips.
    pub fn picture_time(&self, o: &V, scene_ms: f32) -> Option<f32> {
        let time = self.source_time(scene_ms)?;
        let freeze = &o["aaVideoFreeze"];
        let start = n(freeze, "sourceMs", -1.);
        let span = n(freeze, "durationMs", 0.).clamp(0., 86_400_000.) * self.playback_rate;
        Some(
            // Splitting during a freeze must keep the held frame on the right half.
            if start >= 0. && time >= start && time < start + span {
                start
            } else {
                time
            },
        )
    }
    pub fn write(&self, o: &mut V) {
        let [left, top, right, bottom] = self.crop;
        o["videoClip"] = json!({"sourceInMs":self.source_in_ms,"sourceOutMs":self.source_out_ms,
            "startMs":self.start_ms,"playbackRate":self.playback_rate,"endMode":self.end_mode,
            "audioEnabled":self.audio_enabled,"volume":self.volume,"fadeInMs":self.fade_in_ms,
            "fadeOutMs":self.fade_out_ms,"crop":{"left":left,"top":top,"right":right,"bottom":bottom}});
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn video_clip_source_boundaries_and_scene_tail() {
        let asset = json!({"durationMs":8000});
        let mut o = json!({"videoClip":{"startMs":200,"sourceInMs":1000,"sourceOutMs":4000,"playbackRate":2,"audioEnabled":true}});
        let mut clip = VideoClip::read(&o, &asset);
        assert_eq!(clip.source_time(199.), None);
        assert_eq!(clip.source_time(200.), Some(1000.));
        assert_eq!(clip.source_time(1200.), Some(3000.));
        assert_eq!(clip.source_time(1700.), None);
        clip.end_mode = "hold".into();
        assert_eq!(clip.source_time(1800.), Some(3999.));
        clip.end_mode = "loop".into();
        assert_eq!(clip.source_time(1800.), Some(1200.));
        clip.write(&mut o);
        assert_eq!(clip, VideoClip::read(&o, &asset));
        let mut scene = json!({"script":[],"setup":{"objects":[o]}});
        assert_eq!(super::super::length(&scene), 1700.);
        scene["script"] = json!([{"type":"action","duration":2500}]);
        assert_eq!(super::super::length(&scene), 2500.);
    }
}
