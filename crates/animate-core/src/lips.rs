use anicraft_doc::audio::analysis::Viseme;
use anyhow::{Result, ensure};

/// Classify decoded interleaved stereo, retaining only changes of mouth pose.
/// Millisecond timestamps remain stable when the project frame rate changes.
pub fn lip_keys(
    samples: Vec<f32>,
    rate: u32,
    threshold: f32,
    hold: u32,
) -> Result<Vec<(u32, &'static str)>> {
    use anicraft_doc::audio::{
        Pcm,
        analysis::{LipOptions, MAX_ANALYSIS_FRAMES, Span, visemes},
    };
    let pcm = Pcm::new(rate, 2, samples).map_err(|err| anyhow::anyhow!("{err}"))?;
    let frames = (pcm.frames() as u64 * 25).div_ceil(rate as u64);
    ensure!(frames <= MAX_ANALYSIS_FRAMES as u64, "录音过长，请分段分析");
    let span = Span {
        fps: 25.,
        offset: 0,
        frames: frames as u32,
        heard: pcm.frames() as u64,
    };
    let opts = LipOptions {
        threshold: threshold.clamp(0., 0.99),
        hold: 1,
    };
    let mut poses = visemes(&pcm, &span, &opts);
    for speech in poses.split_mut(|pose| *pose == Viseme::Rest) {
        smooth_speech(speech, hold.clamp(1, 12) as usize);
    }
    Ok(poses
        .iter()
        .enumerate()
        .filter(|(i, v)| *i == 0 || poses[*i - 1] != **v)
        .map(|(i, v)| (i as u32 * 40, v.key()))
        .collect())
}

// Smooth within speech so a hold cannot extend a mouth pose into silence.
fn smooth_speech(poses: &mut [Viseme], hold: usize) {
    let mut start = 0;
    while start < poses.len() {
        let pose = poses[start];
        let end = start + poses[start..].iter().take_while(|&&v| v == pose).count();
        if end - start < hold && pose != Viseme::Closed {
            let neighbour = start
                .checked_sub(1)
                .map(|i| poses[i])
                .filter(|v| *v != Viseme::Closed)
                .or_else(|| poses.get(end).copied().filter(|v| *v != Viseme::Closed));
            if let Some(neighbour) = neighbour {
                poses[start..end].fill(neighbour);
            }
        }
        start = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouth_returns_to_rest_during_pauses_even_with_long_hold() -> Result<()> {
        let rate = 16_000;
        let samples = (0..rate * 24 / 25)
            .flat_map(|i| {
                let frame = i / (rate / 25);
                let v = if (1..9).contains(&frame) || (13..23).contains(&frame) {
                    (i as f32 * std::f32::consts::TAU * 750. / rate as f32).sin() * 0.4
                } else {
                    0.
                };
                [v, v]
            })
            .collect();
        let keys = lip_keys(samples, rate, 0.08, 12)?;
        assert_eq!(keys[0], (0, "rest"));
        assert_eq!(keys[1].0, 40);
        assert_ne!(keys[1].1, "rest");
        assert!(keys.contains(&(360, "rest")));
        assert_eq!(keys.last(), Some(&(920, "rest")));
        Ok(())
    }
}
