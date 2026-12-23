//! Resolve Animate sound keyframes once, in scene time, before preview/export.
use super::*;

// Indexed by clip, never by asset: simultaneous instances can have distinct pans.
#[derive(Default)]
pub(super) struct Automation {
    pub(super) phase: f64,
    points: Vec<(f64, [f32; 2])>,
}
impl Automation {
    fn read(cue: &V, phase: f64) -> Self {
        let mut points = arr(cue, "envelope")
            .iter()
            .filter_map(|p| {
                Some((
                    p[0].as_f64()?.max(0.) / 1000.,
                    [
                        p[1].as_f64()?.clamp(0., 1.) as f32,
                        p[2].as_f64()?.clamp(0., 1.) as f32,
                    ],
                ))
            })
            .collect::<Vec<_>>();
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        Self { phase, points }
    }
    pub(super) fn gain(&self, position: f64) -> [f32; 2] {
        if self.points.is_empty() {
            return [1.; 2];
        }
        let j = self.points.partition_point(|p| p.0 <= position);
        if j == 0 {
            return self.points[0].1;
        }
        let (t, a) = self.points[j - 1];
        let Some(&(end, b)) = self.points.get(j) else {
            return a;
        };
        let u = ((position - t) / (end - t)) as f32;
        [0, 1].map(|i| a[i] + (b[i] - a[i]) * u)
    }
}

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
            let skip = quantize(f64::from(n(cue, "skipMs", 0.).max(0.)));
            let plays = cue["plays"].as_u64().unwrap_or(1);
            if plays != 0 && track["loop"] != true {
                let remaining = period * plays as f64 - skip;
                if remaining <= 0. {
                    self.0.pop();
                    continue;
                }
                clip.end = clip.end.min(start + remaining);
            }
            if skip > 0. || !arr(cue, "envelope").is_empty() {
                self.3.resize_with(before, Automation::default);
                self.3.push(Automation::read(cue, skip.rem_euclid(period)));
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
    #[test]
    fn envelope_is_per_instance_and_restarts_at_loop_in_preview_and_export() -> Result<()> {
        let dir = tempfile::tempdir()?;
        super::super::audit_tests::test_wav(dir.path())?;
        let p = json!({"assets":{"sounds":[{"id":"snd","url":"test.wav"}]}});
        let ep = json!({"scenes":[{"script":[{"type":"action","duration":200}],"setup":{"objects":[{"type":"audio","refId":"snd","aaAnimateCues":[
         {"sync":"stream","startMs":0,"endMs":100,"outMs":40,"skipMs":10,"plays":2,"envelope":[[0,1,0],[40,0,1]]},
         {"sync":"event","startMs":15,"outMs":10,"envelope":[[0,0,1]]}
        ]}]}}]});
        let export = Mix::episode(dir.path(), &p, &ep)?;
        let preview = Mix::prepare_preview(dir.path(), &p, &ep, |_| Ok(()))?.mix;
        for (t, want) in [
            (0., [0.1875, 0.0625]),
            (0.01, [0.125, 0.125]),
            (0.02, [0.0625, 0.4375]),
            (0.04, [0.1875, 0.0625]),
            (0.071, [0., 0.]),
            (0.01, [0.125, 0.125]),
        ] {
            let actual = export.sample(t);
            assert_eq!(preview.sample(t), actual);
            for i in 0..2 {
                assert!((actual[i] - want[i]).abs() < 0.00001, "{t}: {actual:?}");
            }
        }
        Ok(())
    }
}
