//! Non-destructive source windows. All clocks and fades are in milliseconds;
//! fades and placement are in scene time, in/out points in source time.
use super::{V, json, n, st};

#[derive(Debug, Clone, PartialEq)]
pub struct VideoClip {
    pub source_in_ms: f32,
    pub source_out_ms: f32,
    pub start_ms: f32,
    pub reverse: bool,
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
        let source_in_ms = n(v, "sourceInMs", 0.).clamp(0., (limit - 1.).min(limit.next_down()));
        let source_out_ms = n(v, "sourceOutMs", limit)
            .max(source_in_ms + 1.)
            .max(source_in_ms.next_up())
            .min(limit);
        let edge = |key| n(&v["crop"], key, 0.).clamp(0., 0.99);
        let (l, t) = (edge("left"), edge("top"));
        let mut clip = Self {
            source_in_ms,
            source_out_ms,
            start_ms: n(v, "startMs", 0.).clamp(0., 86_400_000.),
            reverse: v["reverse"] == true,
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
                "hold" if self.reverse => return Some(self.source_in_ms),
                "hold" => return Some((self.source_out_ms - 1.).max(self.source_in_ms)),
                _ => return None,
            }
        };
        let distance = local * self.playback_rate;
        // The out point is exclusive. Match the millisecond convention of hold.
        let time = if self.reverse {
            self.source_out_ms - 1. - distance
        } else {
            self.source_in_ms + distance
        };
        Some(
            time.min(self.source_out_ms.next_down())
                .max(self.source_in_ms),
        )
    }
    // A freeze replaces frames in the source window without moving sound or later clips.
    pub fn picture_time(&self, o: &V, scene_ms: f32) -> Option<f32> {
        let time = self.source_time(scene_ms)?;
        let freeze = &o["aaVideoFreeze"];
        let start = n(freeze, "sourceMs", -1.);
        let span = n(freeze, "durationMs", 0.).clamp(0., 86_400_000.) * self.playback_rate;
        let elapsed = if self.reverse {
            start - time
        } else {
            time - start
        };
        Some(
            // Splitting during a freeze must keep the held frame on the right half.
            if start >= 0. && elapsed >= 0. && elapsed < span {
                start
            } else {
                time
            },
        )
    }
    pub fn write(&self, o: &mut V) {
        let [left, top, right, bottom] = self.crop;
        o["videoClip"] = json!({"sourceInMs":self.source_in_ms,"sourceOutMs":self.source_out_ms,
            "startMs":self.start_ms,"reverse":self.reverse,"playbackRate":self.playback_rate,"endMode":self.end_mode,
            "audioEnabled":self.audio_enabled,"volume":self.volume,"fadeInMs":self.fade_in_ms,
            "fadeOutMs":self.fade_out_ms,"crop":{"left":left,"top":top,"right":right,"bottom":bottom}});
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reverse_window_freeze_and_tail() {
        let a = json!({"durationMs":5000});
        let mut o = json!({"videoClip":{"reverse":true,"sourceInMs":200,"sourceOutMs":2200,"startMs":500,"playbackRate":2},
            "aaVideoFreeze":{"sourceMs":1799,"durationMs":300}});
        let mut c = VideoClip::read(&o, &a);
        assert!(!VideoClip::read(&V::Null, &a).reverse);
        assert_eq!(c.source_time(499.), None);
        assert_eq!(c.source_time(500.), Some(2199.));
        assert_eq!(c.picture_time(&o, 999.), Some(1799.));
        assert_eq!(c.picture_time(&o, 1000.), Some(1199.));
        assert_eq!(c.source_time(1499.9), Some(200.));
        assert_eq!(c.source_time(1500.), None);
        c.end_mode = "hold".into();
        assert_eq!(c.source_time(1500.), Some(200.));
        c.end_mode = "loop".into();
        assert_eq!(c.source_time(1500.), Some(2199.));
        assert_eq!(c.picture_time(&o, 1800.), Some(1799.));
        c.write(&mut o);
        assert_eq!(VideoClip::read(&o, &a), c);
        c.source_out_ms = 1600.;
        c.start_ms = 800.;
        assert_eq!(c.picture_time(&o, 800.), Some(1799.));
    }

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
