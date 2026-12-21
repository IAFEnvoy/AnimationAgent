//! Native-window smoke test driven through the regular egui timeline hit target.
use super::*;

pub(super) fn enabled() -> bool {
    std::env::var("ANIMATION_AGENT_SMOKE").as_deref() == Ok("stage-stress")
}
#[derive(Default, Clone)]
struct Probe {
    ruler: Option<(Pos2, f32)>,
    drags: usize,
    widths: Vec<u32>,
    warm_resize: bool,
}
fn id() -> e::Id {
    e::Id::unique("stage-stress-probe")
}
pub(super) fn ruler(ctx: &e::Context, origin: Pos2, width: f32, dragged: bool) {
    let window = ctx.content_rect().width().round() as u32;
    ctx.data_mut(|m| {
        let p = m.get_temp_mut_or_default::<Probe>(id());
        p.ruler = Some((origin, width));
        p.drags += usize::from(dragged);
        if !p.widths.contains(&window) {
            p.widths.push(window);
        }
    });
}
pub(super) fn inject(ctx: &e::Context, input: &mut e::RawInput) {
    let frame = ctx.cumulative_frame_nr();
    if !(12..96).contains(&frame) {
        return;
    }
    let Some((start, width)) = ctx
        .data(|m| m.get_temp::<Probe>(id()))
        .and_then(|p| p.ruler)
    else {
        return;
    };
    let pos = start + vec2(width * (0.1 + (frame * 37 % 80) as f32 / 100.), 0.);
    input.events.push(e::Event::PointerMoved(pos));
    if matches!(frame % 12, 2 | 10) {
        input.events.push(e::Event::PointerButton {
            pos,
            button: e::PointerButton::Primary,
            pressed: frame % 12 == 2,
            modifiers: Default::default(),
        });
    }
}
impl Studio {
    pub(super) fn stress_stage(&mut self, ctx: &e::Context, frame: u64) -> bool {
        assert!(arr(&self.doc.p["episodes"][0], "scenes").len() >= 2);
        if frame < 96 {
            if frame % 12 == 0 {
                self.doc.select(0, (frame / 12 % 2) as usize);
                self.reset();
                let size = if self.doc.sc == 0 {
                    vec2(1120., 720.)
                } else {
                    vec2(1360., 850.)
                };
                ctx.send_viewport_cmd(e::ViewportCommand::InnerSize(size));
            }
            self.setup = false;
            self.zoom = [0.25, 1., 2., 6.][frame as usize % 4];
            return false;
        }
        if frame == 96 {
            self.zoom = 1.;
            self.time = 5200.;
            return false;
        }
        let ready = self.view.as_ref().is_some_and(|v| {
            v.stage.worker_status().is_some_and(|status| {
                assert!(status.error.is_empty(), "{}", status.error);
                if status.busy && status.message.starts_with("后台预热") && frame % 6 == 0 {
                    ctx.data_mut(|m| m.get_temp_mut_or_default::<Probe>(id()).warm_resize = true);
                    let size = if frame % 12 == 0 {
                        vec2(1220., 760.)
                    } else {
                        vec2(1300., 810.)
                    };
                    ctx.send_viewport_cmd(e::ViewportCommand::InnerSize(size));
                }
                !status.busy
                    && !v.stage.pending()
                    && v.stage.visible()
                    && status.stats.0 > 0
                    && v.stage.warning().is_empty()
            })
        });
        assert!(ready || frame < 5400, "stage stress timed out");
        if ready {
            let p = ctx.data(|m| m.get_temp::<Probe>(id())).unwrap();
            let summary = format!(
                "stage-stress drags={} widths={:?} frames={frame} final_ms={}",
                p.drags, p.widths, self.time
            );
            if let Some(path) = std::env::var_os("ANIMATION_AGENT_GPU_LOG") {
                use std::io::Write;
                let mut log = std::fs::OpenOptions::new().append(true).open(path).unwrap();
                writeln!(log, "{summary} warm_resize={}", p.warm_resize).unwrap();
            }
            assert!(p.drags >= 20 && p.widths.len() >= 2 && self.time == 5200. && p.warm_resize);
        }
        ready
    }
}
