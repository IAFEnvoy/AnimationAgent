use super::*;
use std::collections::BTreeMap;

type History = HashMap<String, g::Texture>;
// History outputs are immutable RGBA8 targets, never scratch surfaces.
const LIMIT: u64 = 128 * 1024 * 1024;
const MAX_ENTRIES: usize = 128;
const RECENT: u64 = 4;

struct Snapshot {
    history: History,
    bytes: u64,
    stamp: u64,
    rank: u32,
}

#[derive(Default)]
pub(super) struct Playback {
    key: String,
    pub cursor: Option<u64>,
    // Indexed by the first frame to render AFTER restoring the history.
    entries: BTreeMap<u64, Snapshot>,
    bytes: u64,
    clock: u64,
    rendered: u64,
    pub sequential: bool,
}

impl Playback {
    pub fn seek(&mut self, key: String, tick: u64, history: &mut History) -> Option<u64> {
        if self.key != key {
            *self = Self {
                key,
                sequential: self.sequential,
                ..Default::default()
            };
            history.clear();
        }
        self.rendered = 0;
        if self.cursor == Some(tick) {
            return None;
        }
        let live = self.cursor.filter(|&last| last < tick).map(|last| last + 1);
        if let Some((&next, entry)) = self.entries.range_mut(..=tick).next_back()
            && next > live.unwrap_or(0)
        {
            self.clock += 1;
            entry.stamp = self.clock;
            history.clone_from(&entry.history);
            return Some(next);
        }
        if live.is_none() {
            history.clear();
        }
        Some(live.unwrap_or(0))
    }
    pub fn remember(&mut self, tick: u64, target: u64, interval: u64, history: &History) {
        self.rendered += 1;
        self.cursor = Some(tick);
        if self.sequential {
            return;
        }
        let next = tick + 1;
        let periodic = next.is_multiple_of(interval);
        if !periodic && target - tick >= RECENT {
            return;
        }
        self.clock += 1;
        if let Some(old) = self.entries.get_mut(&next) {
            old.stamp = self.clock;
            return;
        }
        let bytes = history
            .values()
            .map(|t| u64::from(t.width()) * u64::from(t.height()) * 4)
            .sum::<u64>();
        self.insert(next, interval, bytes, history);
    }
    fn insert(&mut self, next: u64, interval: u64, bytes: u64, history: &History) {
        if bytes > LIMIT {
            return;
        }
        // Keep the recent neighborhood, then favor progressively wider intervals.
        let rank = if next.is_multiple_of(interval) {
            1 + (next / interval).trailing_zeros()
        } else {
            0
        };
        self.entries.insert(
            next,
            Snapshot {
                history: history.clone(),
                bytes,
                stamp: self.clock,
                rank,
            },
        );
        self.bytes += bytes;
        // For 4K outputs leave space for older anchors even with only two slots.
        let hot = (LIMIT / bytes.max(1) / 2).clamp(1, RECENT);
        while self.bytes > LIMIT || self.entries.len() > MAX_ENTRIES {
            let victim = *self
                .entries
                .iter()
                .min_by_key(|(_, entry)| {
                    let recent = self.clock - entry.stamp < hot;
                    (recent, if recent { 0 } else { entry.rank }, entry.stamp)
                })
                .unwrap()
                .0;
            self.bytes -= self.entries.remove(&victim).unwrap().bytes;
        }
    }
}
impl Renderer {
    pub fn sequential_export(&mut self) {
        self.drop_checkpoints();
        self.playback.sequential = true;
    }
    // Drop extra references only. Keep the current output and live history for playback.
    pub fn drop_checkpoints(&mut self) {
        self.playback.entries.clear();
        self.playback.bytes = 0;
    }
    pub fn feedback_stats(&self) -> (u64, usize, u64) {
        (
            self.playback.rendered,
            self.playback.entries.len(),
            self.playback.bytes,
        )
    }
}

#[test]
fn plugin_checkpoint_capacity() {
    let mut cache = Playback::default();
    let mut empty = HashMap::new();
    for i in 0..10000 {
        cache.remember(i, i, 25, &empty);
    }
    assert_eq!(cache.entries.len(), MAX_ENTRIES);
    assert_eq!(cache.seek(String::new(), 9999, &mut empty), None);
    assert_eq!(cache.seek(String::new(), 9998, &mut empty), Some(9998));
    assert!(cache.seek(String::new(), 5100, &mut empty).unwrap() >= 4800);
}

#[test]
fn plugin_checkpoint_byte_budget() {
    let mut cache = Playback::default();
    let history = HashMap::new();
    for next in 1..=210 {
        cache.clock += 1;
        cache.insert(next, 25, LIMIT / 2, &history);
        assert!(cache.bytes <= LIMIT);
    }
    assert!(cache.entries.contains_key(&200));
    assert!(cache.entries.contains_key(&210));
    cache.insert(211, 25, LIMIT + 1, &history);
    assert!(!cache.entries.contains_key(&211));
}
