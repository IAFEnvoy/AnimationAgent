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
        hold: hold.clamp(1, 12),
    };
    let poses = visemes(&pcm, &span, &opts);
    Ok(poses
        .iter()
        .enumerate()
        .filter(|(i, v)| *i == 0 || poses[*i - 1] != **v)
        .map(|(i, v)| (i as u32 * 40, v.key()))
        .collect())
}
