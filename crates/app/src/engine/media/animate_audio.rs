//! Resolve Animate sound keyframes once, in scene time, before preview/export.
use super::*;

#[derive(Default)]
struct Playing {
    clips: Vec<usize>,
    until: f64,
}

impl Mix {
    pub(super) fn animate_audio(
        &mut self,
        root: &Path,
        project: &V,
        scene: &V,
        base: f32,
        end: f32,
        mut check: impl FnMut() -> Result<()>,
    ) -> Result<()> {
        let mut events = vec![];
        for track in arr(&scene["setup"], "objects")
            .iter()
            .filter(|o| o["type"] == "audio")
        {
            for cue in arr(track, "aaAnimateCues") {
                let at = base + n(cue, "startMs", 0.).max(0.);
                if at < end {
                    events.push((at, track, cue));
                }
            }
        }
        // Stable ties preserve layer order. Stop addresses ALL playing instances
        // of this library sound, even those started on another layer.
        events.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut playing = std::collections::HashMap::<&str, Playing>::new();
        for (at, track, cue) in events {
            check()?;
            let id = st(track, "refId");
            let state = playing.entry(id).or_default();
            let start = f64::from(at) / 1000.;
            let mode = st(cue, "sync");
            let limit = match mode {
                "stop" => {
                    for i in state.clips.drain(..) {
                        self.0[i].end = self.0[i].end.min(start);
                    }
                    state.until = start;
                    continue;
                }
                "start" if state.until > start + 1e-9 => continue,
                "event" | "start" => end,
                "stream" => end.min(base + n(cue, "endMs", 0.)),
                _ => continue,
            };
            let url = st(asset(project, track), "url");
            let before = self.0.len();
            // Decode through the normal shared PCM cache. The source window and
            // repeat count are applied below, after the true duration is known.
            let options = json!({"loop":true,"volume":n(track,"volume",1.),
                "fadeIn":n(track,"fadeIn",0.),"fadeOut":n(track,"fadeOut",0.)});
            self.add(root, url, at, limit, &options, &mut check)?;
            let Some(clip) = self.0.get_mut(before) else {
                continue;
            };
            let duration = clip.samples.len() as f64 / (2. * clip.rate);
            // Round trim points to native sample frames, not milliseconds.
            let quantize = |ms: f64| (ms * clip.rate / 1000.).round() / clip.rate;
            let from = quantize(f64::from(n(cue, "inMs", 0.).max(0.)));
            let to = cue["outMs"]
                .as_f64()
                .map_or(duration, |ms| duration.min(quantize(ms)));
            let period = to - from;
            if period < 0.5 / clip.rate {
                self.0.pop();
                continue;
            }
            let plays = cue["plays"].as_u64().unwrap_or(1);
            if plays != 0 && track["loop"] != true {
                clip.end = clip.end.min(start + period * plays as f64);
            }
            clip.repeat = false;
            clip.offset = from;
            clip.video_period = Some(period);
            state.until = state.until.max(clip.end);
            state.clips.push(before);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_overlaps_start_suppresses_stop_cuts_all_and_stream_is_bounded() -> Result<()> {
        let dir = tempfile::tempdir()?;
        super::super::audit_tests::test_wav(dir.path())?;
        let p = json!({"assets":{"sounds":[{"id":"snd","url":"test.wav"}]}});
        let ep = json!({"scenes":[{"script":[{"type":"action","duration":100}]},
        {"script":[{"type":"action","duration":500}],"setup":{"objects":[
            {"type":"audio","refId":"snd","aaAnimateCues":[
                {"sync":"event","startMs":10,"endMs":20},
                {"sync":"start","startMs":30},
                {"sync":"event","startMs":50},
                {"sync":"start","startMs":100},
                {"sync":"stream","startMs":220,"endMs":255},
                {"sync":"event","startMs":300,"inMs":20,"outMs":60,"plays":2}]},
            {"type":"audio","refId":"snd","aaAnimateCues":[{"sync":"stop","startMs":80}]}
        ]}}]});
        let export = Mix::episode(dir.path(), &p, &ep)?;
        let preview = Mix::prepare_preview(dir.path(), &p, &ep, |_| Ok(()))?.mix;
        for (time, want) in [
            (0.105, 0.),
            (0.14, 0.25),
            (0.16, 0.5),
            (0.19, 0.),
            (0.21, 0.25),
            (0.31, 0.),
            (0.34, 0.25),
            (0.36, 0.),
            (0.47, 0.25),
            (0.49, 0.),
            (0.16, 0.5),
        ] {
            assert_eq!(export.sample(time), [want; 2], "t={time}");
            assert_eq!(preview.sample(time), export.sample(time));
        }
        Ok(())
    }

    #[test]
    fn trimmed_loop_restarts_at_in_point_and_stops_at_stream_boundary() -> Result<()> {
        let dir = tempfile::tempdir()?;
        super::super::audit_tests::test_wav(dir.path())?;
        let path = dir.path().join("test.wav");
        let mut bytes = fs::read(&path)?;
        // Silence up to 20ms, then 20ms of tone, then silence. A loop that
        // restarts at sample zero or ignores outMs will have the wrong phase.
        bytes[44..44 + 160 * 2].fill(0);
        bytes[44 + 320 * 2..].fill(0);
        fs::write(path, bytes)?;
        let p = json!({"assets":{"sounds":[{"id":"snd","url":"test.wav"}]}});
        let ep = json!({"scenes":[{"script":[{"type":"action","duration":250}],
        "setup":{"objects":[{"type":"audio","refId":"snd","volume":0.5,"aaAnimateCues":[
            {"sync":"stream","startMs":10,"endMs":100,"inMs":20,"outMs":60,"plays":0},
            {"sync":"event","startMs":120,"inMs":80,"outMs":30}
        ]}]}}]});
        let mix = Mix::episode(dir.path(), &p, &ep)?;
        for (t, expected) in [
            (0.015, 0.125),
            (0.035, 0.),
            (0.055, 0.125),
            (0.075, 0.),
            (0.095, 0.125),
            (0.101, 0.),
            (0.145, 0.),
        ] {
            assert_eq!(mix.sample(t), [expected; 2], "t={t}");
        }
        Ok(())
    }
}
