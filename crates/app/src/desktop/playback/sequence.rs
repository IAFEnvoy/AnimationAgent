use super::*;

pub(super) struct Sequence {
    scenes: Vec<SceneSpan>,
}

struct SceneSpan {
    id: String,
    duration: f32,
    end: f32,
}

impl Sequence {
    pub(super) fn new(scenes: &[V]) -> Self {
        let mut end = 0.;
        let scenes = scenes
            .iter()
            .map(|scene| {
                let duration = length(scene);
                end += duration;
                SceneSpan {
                    id: st(scene, "id").to_owned(),
                    duration,
                    end,
                }
            })
            .collect();
        Self { scenes }
    }

    pub(super) fn start(&self, scene: usize) -> f32 {
        scene.checked_sub(1).map_or(0., |i| self.scenes[i].end)
    }

    pub(super) fn total(&self) -> f32 {
        self.scenes.last().map_or(0., |scene| scene.end)
    }

    pub(super) fn matches(&self, scenes: &[V], index: usize) -> bool {
        scenes.len() == self.scenes.len()
            && scenes.get(index).is_some_and(|scene| {
                let span = &self.scenes[index];
                st(scene, "id") == span.id && length(scene) == span.duration
            })
    }

    pub(super) fn position(&self, elapsed: f32, repeat: bool) -> Option<(usize, f32, bool)> {
        let total = self.total();
        if total <= 0. {
            return None;
        }
        let finished = !repeat && elapsed >= total;
        let elapsed = if repeat {
            elapsed.rem_euclid(total)
        } else {
            elapsed.min(total)
        };
        let scene = self.scenes.partition_point(|scene| scene.end <= elapsed);
        let scene = scene.min(self.scenes.len() - 1);
        Some((scene, elapsed - self.start(scene), finished))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sequence() -> Sequence {
        Sequence::new(&[100, 320, 200].map(|ms| {
            json!({
                "script": [{"type": "action", "duration": ms}]
            })
        }))
    }

    #[test]
    fn cuts_use_the_next_scene_and_keep_overshoot() {
        let sequence = sequence();
        assert_eq!(sequence.position(99., false), Some((0, 99., false)));
        assert_eq!(sequence.position(100., false), Some((1, 0., false)));
        assert_eq!(sequence.position(435., false), Some((2, 15., false)));
        assert_eq!(sequence.start(2), 420.);
    }

    #[test]
    fn episode_end_stops_or_wraps_on_the_same_clock() {
        let sequence = sequence();
        assert_eq!(sequence.position(620., false), Some((2, 200., true)));
        assert_eq!(sequence.position(940., false), Some((2, 200., true)));
        assert_eq!(sequence.position(620., true), Some((0, 0., false)));
        assert_eq!(sequence.position(1375., true), Some((1, 35., false)));
        assert_eq!(Sequence::new(&[]).position(0., true), None);
    }
}
