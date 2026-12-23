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
                q["profile"] == "graph"
                    && self
                        .registry()
                        .resolve(q)
                        .is_ok_and(|fx| fx.graph.plan(&q["nodes"]).is_ok_and(|g| g.feedback))
            })
    }
    // Rebuild the same sequence of project frames after seeking, editing or switching scenes.
    pub fn draw_scene(&mut self, root: &Path, p: &V, s: &V, time: f32, setup: bool) {
        // The normal stage/export path is not subject to MCP request limits.
        let mut remaining = u64::MAX;
        let _ = self.draw_scene_checked(root, p, s, time, setup, &mut remaining, |_| Ok(()));
        if !setup {
            self.compose_transition(root, p, s, time);
        }
    }

    /// Reuse the normal temporal compositor with a caller-owned draw budget and
    /// a preflight for each frame, including frames used only for feedback.
    pub(crate) fn draw_scene_checked(
        &mut self,
        root: &Path,
        p: &V,
        s: &V,
        time: f32,
        setup: bool,
        remaining: &mut u64,
        mut preflight: impl FnMut(&Frame) -> Result<()>,
    ) -> Result<()> {
        // Inspect evaluated tracks so dormant definitions or unrelated assets never
        // change timing for old scenes. Reuse this evaluation on the common path.
        let frame = evaluate_with(root, p, s, time, setup, self.registry());
        if let Some(text) = &mut self.deferred_subtitle {
            text.0.clone_from(&frame.subtitle);
            text.1.clone_from(&frame.subtitle_style);
        }
        let temporal = !setup && self.has_feedback(&frame);
        if !temporal {
            ensure!(*remaining > 0, "超过场景预览渲染帧数上限");
            preflight(&frame)?;
            *remaining -= 1;
            self.filters.history.clear();
            self.draw(root, p, &frame);
            return Ok(());
        }
        let fps = n(&p["meta"], "fps", 25.).clamp(1., 240.);
        let tick = tick(time, fps);
        let key =
            format!("{root:?}/{}:{fps}", crate::editor::version(p)) + &crate::editor::version(s);
        let Some(start) = self.playback.seek(key, tick, &mut self.filters.history) else {
            return Ok(());
        };
        let count = (tick - start).saturating_add(1);
        ensure!(count <= *remaining, "超过场景预览历史回放帧数上限");
        *remaining -= count;
        for i in start..=tick {
            let t = i as f32 * 1000. / fps;
            let evaluated;
            let current = if t == time {
                &frame
            } else {
                evaluated = evaluate_with(root, p, s, t, false, self.registry());
                &evaluated
            };
            if let Err(error) = preflight(current) {
                self.playback = Default::default();
                self.filters.history.clear();
                return Err(error);
            }
            self.draw(root, p, current);
            if !self.warning.is_empty() {
                self.playback = Default::default();
                self.filters.history.clear();
                return Ok(());
            }
            self.playback
                .remember(i, tick, fps.round() as u64, &self.filters.history);
        }
        Ok(())
    }
}
