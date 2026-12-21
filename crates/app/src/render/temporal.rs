use super::*;

pub(super) fn tick(time: f32, fps: f32) -> u64 {
    let frame_no = time.max(0.) * fps / 1000.;
    let rounded = frame_no.round();
    (if (frame_no - rounded).abs() < 0.001 {
        rounded
    } else {
        frame_no.floor()
    }) as u64
}
impl Renderer {
    pub(super) fn has_feedback(&self, frame: &Frame) -> bool {
        frame
            .objects
            .iter()
            .flat_map(|o| arr(o, "_passes"))
            .any(|e| {
                let q = &e["_effectParams"];
                q["api"] == 3
                    && self
                        .registry()
                        .resolve(q)
                        .is_ok_and(|fx| fx.graph.plan(&q["nodes"]).is_ok_and(|g| g.feedback))
            })
    }
    // Rebuild the same sequence of project frames after seeking, editing or switching scenes.
    pub fn draw_scene(&mut self, root: &Path, p: &V, s: &V, time: f32, setup: bool) {
        // Inspect evaluated tracks so dormant definitions or unrelated assets never
        // change timing for old scenes. Reuse this evaluation on the common path.
        let frame = evaluate_with(root, p, s, time, setup, self.registry());
        if let Some(text) = &mut self.deferred_subtitle {
            text.0.clone_from(&frame.subtitle);
            text.1.clone_from(&frame.subtitle_style);
        }
        let temporal = !setup && self.has_feedback(&frame);
        if !temporal {
            self.filters.history.clear();
            self.draw(root, p, &frame);
            return;
        }
        let fps = n(&p["meta"], "fps", 25.).clamp(1., 240.);
        let tick = tick(time, fps);
        let key =
            format!("{root:?}/{}:{fps}", crate::editor::version(p)) + &crate::editor::version(s);
        let Some(start) = self.playback.seek(key, tick, &mut self.filters.history) else {
            return;
        };
        for i in start..=tick {
            let t = i as f32 * 1000. / fps;
            if t == time {
                self.draw(root, p, &frame);
            } else {
                let f = evaluate_with(root, p, s, t, false, self.registry());
                self.draw(root, p, &f);
            }
            if !self.warning.is_empty() {
                self.playback = Default::default();
                self.filters.history.clear();
                return;
            }
            self.playback
                .remember(i, tick, fps.round() as u64, &self.filters.history);
        }
    }
}
