use std::{collections::VecDeque, time::Duration};

pub(super) const WINDOW: usize = 240;

#[derive(Default)]
pub(in crate::desktop) struct Phases {
    pub(in crate::desktop) workspace: Option<Duration>,
    pub(in crate::desktop) stage: Option<Duration>,
}

struct Sample {
    total: Duration,
    phases: Phases,
}

#[derive(Default)]
pub(super) struct Samples {
    history: VecDeque<Sample>,
    pub paused: bool,
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.
}

fn distribution(times: impl Iterator<Item = Duration>) -> String {
    let mut times: Vec<_> = times.collect();
    let count = times.len();
    if count == 0 {
        return "暂无采样".into();
    }
    let average = times.iter().copied().map(ms).sum::<f64>() / count as f64;
    let slow = times.iter().filter(|&&t| ms(t) > 33.33).count();
    let peak = ms(*times.iter().max().unwrap());
    let (_, p95, _) = times.select_nth_unstable((count * 95).div_ceil(100) - 1);
    let p95 = ms(*p95);
    format!(
        "{count} 次 · 平均 {average:.2} ms · P95 {p95:.2} ms · 峰值 {peak:.2} ms · 超过 33.33 ms {slow} 次"
    )
}

impl Samples {
    pub fn record(&mut self, total: Duration, phases: Phases) {
        if self.paused {
            return;
        }
        if self.history.len() == WINDOW {
            self.history.pop_front();
        }
        self.history.push_back(Sample { total, phases });
    }

    pub fn clear(&mut self) {
        self.history.clear();
    }

    pub fn summary(&self) -> String {
        let total = distribution(self.history.iter().map(|sample| sample.total));
        let workspace = distribution(self.history.iter().filter_map(|s| s.phases.workspace));
        let stage = distribution(self.history.iter().filter_map(|s| s.phases.stage));
        let state = if self.paused {
            "已暂停"
        } else {
            "采样中"
        };
        let mut summary = format!(
            "界面更新（{state}） · {total}\n工作区（含时间轴与停靠面板） · {workspace}\n舞台界面 · {stage}"
        );
        if let Some(peak) = self.history.iter().max_by_key(|sample| sample.total) {
            let phase = |time: Option<Duration>| {
                time.map_or_else(|| "无样本".into(), |t| format!("{:.2} ms", ms(t)))
            };
            summary.push_str(&format!(
                "\n整次更新峰值对应的同次分段 · 工作区 {} · 舞台界面 {}",
                phase(peak.phases.workspace),
                phase(peak.phases.stage)
            ));
        }
        summary
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rolling_window_evicts_old_spikes_and_retains_nearest_rank_p95() {
        let mut samples = Samples::default();
        samples.record(Duration::from_secs(30), Phases::default());
        for i in 0..WINDOW {
            samples.record(
                Duration::from_millis(if i < 228 { 10 } else { 50 }),
                Phases::default(),
            );
        }
        assert_eq!(samples.history.len(), WINDOW);
        let summary = samples.summary();
        for part in ["平均 12.00", "P95 10.00", "峰值 50.00", "33.33 ms 12 次"] {
            assert!(summary.contains(part), "{summary}");
        }
    }

    #[test]
    fn phase_counts_omit_skipped_passes_and_peak_uses_the_same_update() {
        let mut samples = Samples::default();
        samples.record(
            Duration::from_millis(80),
            Phases {
                workspace: None,
                stage: Some(Duration::from_millis(6)),
            },
        );
        samples.record(
            Duration::from_millis(65),
            Phases {
                workspace: Some(Duration::from_millis(42)),
                stage: None,
            },
        );
        let summary = samples.summary();
        assert!(summary.contains("工作区（含时间轴与停靠面板） · 1 次 · 平均 42.00"));
        assert!(summary.contains("舞台界面 · 1 次 · 平均 6.00"));
        assert!(summary.contains("工作区 无样本 · 舞台界面 6.00 ms"));
    }

    #[test]
    fn pause_preserves_window_and_clear_works_while_paused() {
        let mut samples = Samples::default();
        samples.record(Duration::from_millis(5), Phases::default());
        samples.paused = true;
        samples.record(Duration::from_secs(1), Phases::default());
        assert!(samples.summary().contains("已暂停） · 1 次 · 平均 5.00"));
        samples.clear();
        assert!(samples.summary().contains("已暂停） · 暂无采样"));
        samples.paused = false;
        samples.record(Duration::from_millis(7), Phases::default());
        assert!(samples.summary().contains("采样中） · 1 次 · 平均 7.00"));
    }
}
