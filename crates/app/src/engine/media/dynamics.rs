use super::*;

/// Stored as a retained fraction and milliseconds. Missing track switches inherit
/// the complete episode profile; explicit false is a bypass, not a zero fader.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DuckProfile {
    pub keep: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
}

impl DuckProfile {
    pub const PRESETS: [(&'static str, Self); 3] = [
        (
            "轻柔",
            Self {
                keep: 0.6,
                attack_ms: 100.,
                release_ms: 450.,
            },
        ),
        (
            "对白",
            Self {
                keep: 0.3,
                attack_ms: 60.,
                release_ms: 250.,
            },
        ),
        (
            "人声优先",
            Self {
                keep: 0.1,
                attack_ms: 40.,
                release_ms: 350.,
            },
        ),
    ];
    pub fn read(v: &V) -> Self {
        let defaults = Self::PRESETS[1].1;
        Self {
            keep: n(v, "aaDuckGain", defaults.keep).clamp(0., 1.),
            attack_ms: n(v, "aaDuckAttackMs", defaults.attack_ms).clamp(0., 500.),
            release_ms: n(v, "aaDuckReleaseMs", defaults.release_ms).clamp(0., 2000.),
        }
    }
    pub fn write(self, v: &mut V) {
        v["aaAutoDuck"] = json!(true);
        v["aaDuckGain"] = json!(self.keep);
        v["aaDuckAttackMs"] = json!(self.attack_ms);
        v["aaDuckReleaseMs"] = json!(self.release_ms);
    }
    pub(super) fn track(episode: &V, track: &V) -> Option<Self> {
        match track["aaAutoDuck"].as_bool() {
            Some(false) => None,
            Some(true) => Some(Self::read(track)),
            None => (episode["aaAutoDuck"] == true).then(|| Self::read(episode)),
        }
    }
    pub(super) fn gain(self, gaps: (f64, f64)) -> f32 {
        let (since, until) = gaps;
        // Keep short pauses down instead of pumping between syllables. A zero
        // duration means an immediate transition, including at the end frame.
        let attack = f64::from(self.attack_ms);
        let release = f64::from(self.release_ms);
        let weight = if since + until <= attack + release {
            1.
        } else if since < release {
            1. - since / release
        } else if until < attack {
            1. - until / attack
        } else {
            0.
        };
        1. - (1. - self.keep) * weight as f32
    }
}

#[derive(Default)]
pub(super) struct Ducking {
    spans: Vec<(f64, f64)>,
    enabled: bool,
}

impl Ducking {
    pub(super) fn new(episode: &V) -> Self {
        Self {
            enabled: arr(episode, "bgmTracks")
                .iter()
                .any(|t| DuckProfile::track(episode, t).is_some_and(|p| p.keep < 1.)),
            spans: Vec::new(),
        }
    }
    // Voice clips arrive in timeline order. Analyze once so seeks and offline
    // sampling use the same envelope without any audio-thread state.
    pub(super) fn analyze(&mut self, voice: &mut Clip, episode: &V) {
        let duck = self.enabled;
        let normalize = episode["aaNormalizeVoice"] == true;
        if (!normalize && !duck) || voice.gain <= 0. {
            return;
        }
        let frames = ((voice.end - voice.start) * voice.rate).ceil() as usize;
        let window = (voice.rate * 0.02).round().max(1.) as usize;
        let mut energy = 0.;
        let mut count = 0;
        let mut peak = 0f32;
        for (i, chunk) in voice.samples[..frames.min(voice.samples.len() / 2) * 2]
            .chunks(window * 2)
            .enumerate()
        {
            let mut sum = 0.;
            for &sample in chunk {
                peak = peak.max(sample.abs());
                sum += f64::from(sample).powi(2);
            }
            // Exclude silence below -46 dBFS from both RMS and sidechain.
            if sum <= 0.005_f64.powi(2) * chunk.len() as f64 {
                continue;
            }
            energy += sum;
            count += chunk.len();
            if duck {
                let start = voice.start + (i * window) as f64 / voice.rate;
                let end = voice.end.min(start + (chunk.len() / 2) as f64 / voice.rate);
                if let Some((_, last)) = self
                    .spans
                    .last_mut()
                    .filter(|(_, last)| start <= *last + 1e-9)
                {
                    *last = last.max(end);
                } else {
                    self.spans.push((start, end));
                }
            }
        }
        if normalize && count > 0 {
            // -18 dBFS RMS before the user's fader. Limit boosts to 12 dB
            // and retain peak headroom on transient-heavy recordings.
            let rms = (energy / count as f64).sqrt() as f32;
            voice.gain *= (0.126 / rms).min(4.).min(0.95 / peak);
        }
    }

    // One lookup per sample for all tracks. Keep gaps unmerged until each
    // track applies its own ramps. A point inside speech has zero gaps.
    pub(super) fn gaps_ms(&self, t: f64) -> (f64, f64) {
        let i = self.spans.partition_point(|&(_, end)| end <= t);
        let until = self
            .spans
            .get(i)
            .map_or(f64::INFINITY, |&(start, _)| start - t);
        if until <= 0. {
            return (0., 0.);
        }
        let since = self.spans[..i]
            .last()
            .map_or(f64::INFINITY, |&(_, end)| t - end);
        (since * 1000., until * 1000.)
    }
}

#[test]
fn gated_voice_gain_and_ducking_are_seekable() {
    let episode =
        json!({"aaAutoDuck":true,"aaDuckGain":0.2,"aaNormalizeVoice":true,"bgmTracks":[{}]});
    let profile = DuckProfile::read(&episode);
    let mut duck = Ducking::default();
    let mut samples = vec![0.; 2000];
    samples[400..800].fill(0.25);
    let mut voice = Clip {
        samples: samples.into(),
        rate: 1000.,
        start: 0.,
        end: 1.,
        offset: 0.,
        gain: 0.5,
        repeat: false,
        video_period: None,
        reverse_frames: None,
        fade_in: 0.,
        fade_out: 0.,
    };
    duck.analyze(&mut voice, &V::Null);
    assert_eq!(voice.gain, 0.5);
    assert_eq!(profile.gain(duck.gaps_ms(0.3)), 1.);
    duck = Ducking::new(&episode);
    duck.analyze(&mut voice, &episode);
    assert!((voice.gain * 0.25 - 0.063).abs() < 0.001);
    for (t, expected) in [(0.8, 1.), (0.3, 0.2), (0.17, 0.6), (0.525, 0.6), (0., 1.)] {
        assert!((profile.gain(duck.gaps_ms(t)) - expected).abs() < 0.001);
    }
}

#[test]
fn duck_profiles_preserve_legacy_defaults_and_manual_faders() {
    let mut episode = json!({"aaAutoDuck":true});
    let mut track = json!({"volume":0.45,"fadeIn":2,"loop":true});
    assert_eq!(
        DuckProfile::track(&episode, &track),
        Some(DuckProfile::PRESETS[1].1)
    );
    for (_, preset) in DuckProfile::PRESETS {
        preset.write(&mut track);
        assert_eq!(DuckProfile::read(&track), preset);
        assert_eq!(DuckProfile::track(&V::Null, &track), Some(preset));
        assert_eq!(track["volume"], json!(0.45));
        assert_eq!(track["fadeIn"], 2);
        assert_eq!(track["loop"], true);
    }
    track["aaAutoDuck"] = json!(false);
    assert_eq!(DuckProfile::track(&episode, &track), None);
    track.as_object_mut().unwrap().remove("aaAutoDuck");
    episode["aaDuckGain"] = json!(0.7);
    assert_eq!(DuckProfile::track(&episode, &track).unwrap().keep, 0.7);
    assert_eq!(DuckProfile::track(&V::Null, &track), None);
    let clamped =
        DuckProfile::read(&json!({"aaDuckGain":-1,"aaDuckAttackMs":-2,"aaDuckReleaseMs":5000}));
    assert_eq!(
        (clamped.keep, clamped.attack_ms, clamped.release_ms),
        (0., 0., 2000.)
    );
}

#[test]
fn only_tracks_with_overlapping_ramps_hold_across_short_pauses() {
    let duck = Ducking {
        enabled: true,
        spans: vec![(0.2, 0.4), (0.6, 0.8)],
    };
    let slow = DuckProfile::read(&V::Null);
    let fast = DuckProfile {
        keep: 0.,
        attack_ms: 40.,
        release_ms: 80.,
    };
    let instant = DuckProfile {
        keep: 0.,
        attack_ms: 0.,
        release_ms: 0.,
    };
    assert!((slow.gain(duck.gaps_ms(0.5)) - 0.3).abs() < 0.001);
    for (t, want) in [(0.5, 1.), (0.44, 0.5), (0.58, 0.5), (0.7, 0.), (0.1, 1.)] {
        assert!((fast.gain(duck.gaps_ms(t)) - want).abs() < 0.001);
    }
    for (t, want) in [(0.199, 1.), (0.2, 0.), (0.4, 1.), (0.6, 0.), (0.8, 1.)] {
        assert_eq!(instant.gain(duck.gaps_ms(t)), want);
    }
}
