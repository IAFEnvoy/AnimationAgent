use super::*;

const ATTACK: f64 = 0.06;
const RELEASE: f64 = 0.25;

#[derive(Default)]
pub(super) struct Ducking {
    spans: Vec<(f64, f64)>,
    depth: f32,
}

impl Ducking {
    // Voice clips arrive in timeline order. Analyze once so seeks and offline
    // sampling use the same envelope without any audio-thread state.
    pub(super) fn analyze(&mut self, voice: &mut Clip, episode: &V) {
        let duck = episode["aaAutoDuck"] == true;
        let normalize = episode["aaNormalizeVoice"] == true;
        if (!normalize && !duck) || voice.gain <= 0. {
            return;
        }
        self.depth = 1. - n(episode, "aaDuckGain", 0.3).clamp(0., 1.);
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
                    .filter(|(_, last)| start <= *last + RELEASE + ATTACK)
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

    pub(super) fn gain(&self, t: f64) -> f32 {
        let i = self.spans.partition_point(|&(_, end)| end + RELEASE <= t);
        let Some(&(start, end)) = self.spans.get(i) else {
            return 1.;
        };
        let weight = ((t - start) / ATTACK + 1.).min((end - t) / RELEASE + 1.);
        1. - self.depth * weight.clamp(0., 1.) as f32
    }
}

#[test]
fn gated_voice_gain_and_ducking_are_seekable() {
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
    assert_eq!(duck.gain(0.3), 1.);
    duck.analyze(
        &mut voice,
        &json!({"aaAutoDuck":true,"aaDuckGain":0.2,"aaNormalizeVoice":true}),
    );
    assert!((voice.gain * 0.25 - 0.063).abs() < 0.001);
    for (t, expected) in [(0.8, 1.), (0.3, 0.2), (0.17, 0.6), (0.525, 0.6), (0., 1.)] {
        assert!((duck.gain(t) - expected).abs() < 0.001);
    }
}
