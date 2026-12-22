use super::*;
use crate::editor::version;

// The third column is the shader mode. Scene time and audio never overlap.
const MODES: &[(&str, &str, u32)] = &[
    ("none", "无（硬切）", 0),
    ("fadeIn", "淡入", 1),
    ("dissolve", "交叉溶解", 2),
    ("pushLeft", "向左推拉", 3),
    ("pushRight", "向右推拉", 4),
    ("pushUp", "向上推拉", 5),
    ("pushDown", "向下推拉", 6),
    ("flashWhite", "闪白", 7),
    ("flashBlack", "闪黑", 8),
    ("zoomIn", "放大切入", 9),
    ("zoomOut", "缩小切入", 10),
    ("fade", "淡出再淡入", 11),
];
fn mode(s: &V) -> usize {
    let kind = st(&s["aaTransition"], "type");
    MODES.iter().position(|v| v.0 == kind).unwrap_or(0)
}

pub(crate) fn properties(ui: &mut egui::Ui, s: &mut V, index: usize) {
    ui.collapsing("场景转场", |ui| {
        let mut kind = mode(s);
        let old = kind;
        let mut ms = n(&s["aaTransition"], "durationMs", 500.);
        let mut out = n(s, "aaFadeOutMs", 0.);
        egui::ComboBox::from_id_salt("scene-transition")
            .selected_text(MODES[kind].1)
            .show_ui(ui, |ui| {
                for (i, &(_, label, _)) in MODES.iter().enumerate() {
                    ui.selectable_value(&mut kind, i, label);
                }
            });
        let changed = kind != 0
            && ui
                .add(
                    egui::Slider::new(&mut ms, 1.0..=10000.0)
                        .text("入场 ms")
                        .integer(),
                )
                .changed();
        if old != kind || changed {
            if kind == 0 {
                if let Some(obj) = s.as_object_mut() {
                    obj.remove("aaTransition");
                }
            } else {
                s["aaTransition"] = json!({"type":MODES[kind].0,"durationMs":ms});
            }
        }
        if ui
            .add(
                egui::Slider::new(&mut out, 0.0..=10000.0)
                    .text("出场淡出 ms")
                    .integer(),
            )
            .changed()
        {
            s["aaFadeOutMs"] = json!(out);
        }
        if kind > 1 {
            ui.weak(if index == 0 {
                "首场从黑色开始。"
            } else {
                "从上一场末帧过渡，不改变总时长。"
            });
        }
    });
}

pub(super) fn previous<'a>(p: &'a V, s: &V) -> Option<&'a V> {
    if mode(s) < 2 {
        return None;
    }
    if p.get("episodes").is_none() {
        return p.get("_transitionPrevious");
    }
    let id = st(s, "id");
    let scenes = || arr(p, "episodes").iter().map(|ep| arr(ep, "scenes"));
    // Prefer identity: imported episodes may reuse another episode's scene IDs.
    for by_id in [false, true] {
        for list in scenes() {
            if let Some(i) = list.iter().position(|v| {
                if by_id {
                    !id.is_empty() && st(v, "id") == id
                } else {
                    std::ptr::eq(v, s)
                }
            }) {
                return i.checked_sub(1).map(|j| &list[j]);
            }
        }
    }
    None
}

fn sample(s: &V, time: f32) -> Option<[f32; 4]> {
    let kind = MODES[mode(s)].2;
    let out = n(s, "aaFadeOutMs", 0.).max(0.);
    if kind == 0 && out == 0. {
        return None;
    }
    let len = length(s);
    let duration = n(&s["aaTransition"], "durationMs", 500.).clamp(0., len);
    let t = if duration > 0. && kind != 0 {
        (time / duration).clamp(0., 1.)
    } else {
        1.
    };
    let opacity = if out > 0. {
        ((len - time) / out.min(len)).clamp(0., 1.)
    } else {
        1.
    };
    (t < 1. || opacity < 1.).then_some([if t < 1. { kind as f32 } else { 0. }, t, opacity, 0.])
}

pub(super) struct Pass {
    pipeline: g::RenderPipeline,
    current: g::Texture,
    frozen: Option<(String, g::Texture)>,
    // A feedback seek to the same tick reuses the target. Keep the unblended input.
    pub(super) composed: bool,
}
impl Pass {
    fn new(d: &g::Device, w: u32, h: u32) -> Self {
        let shader = d.create_shader_module(g::ShaderModuleDescriptor {
            label: Some("Scene transition"),
            source: g::ShaderSource::Wgsl(include_str!("transition.wgsl").into()),
        });
        let pipeline = d.create_render_pipeline(&g::RenderPipelineDescriptor {
            label: Some("Scene transition"),
            layout: None,
            vertex: g::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(g::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(g::ColorTargetState {
                    format: FORMAT,
                    blend: None,
                    write_mask: g::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            current: texture(d, w, h),
            frozen: None,
            composed: false,
        }
    }
}
impl Renderer {
    pub(super) fn compose_transition(&mut self, root: &Path, p: &V, s: &V, time: f32) {
        let params = sample(s, time);
        if params.is_none() && !self.transition.as_ref().is_some_and(|pass| pass.composed) {
            return;
        }
        let d = &self.device;
        let (w, h) = (self.target.width(), self.target.height());
        let pass = self.transition.get_or_insert_with(|| Pass::new(d, w, h));
        let mut enc = d.create_command_encoder(&Default::default());
        let Some(mut params) = params else {
            enc.copy_texture_to_texture(
                pass.current.as_image_copy(),
                self.target.as_image_copy(),
                self.target.size(),
            );
            self.queue.submit([enc.finish()]);
            pass.composed = false;
            return;
        };
        if params[0] >= 2.
            && let Some(prev) = previous(p, s)
        {
            // Ignore unrelated episodes and the incoming scene when caching the hold frame.
            let mut key = format!(
                "{root:?}:{}:{}:{}",
                version(prev),
                self.deferred_subtitle.is_some(),
                self.transparent_output
            );
            for field in ["meta", "actors", "assets", "expressions", "backgrounds"] {
                key.push_str(&version(&p[field]));
            }
            if pass.frozen.as_ref().is_none_or(|v| v.0 != key) {
                // Isolate feedback history, hits, video decoders and subtitles from the live scene.
                let mut r = Renderer::new(d.clone(), self.queue.clone(), w, h);
                r.filters.registry = self.filters.registry.clone();
                r.transparent_output = self.transparent_output;
                r.deferred_subtitle = self
                    .deferred_subtitle
                    .as_ref()
                    .map(|_| (String::new(), V::Null));
                let fps = n(&p["meta"], "fps", 25.).clamp(1., 240.);
                let last = ((length(prev) * fps / 1000.).ceil() - 1.).max(0.) * 1000. / fps;
                let mut budget = u64::MAX;
                if let Err(e) =
                    r.draw_scene_checked(root, p, prev, last, false, &mut budget, |_| Ok(()))
                {
                    self.warning = e.to_string();
                    return;
                }
                if !r.warning.is_empty() {
                    self.warning = r.warning;
                    return;
                }
                pass.frozen = Some((key, r.target.clone()));
            }
            params[3] = 1.;
        }
        if !pass.composed {
            enc.copy_texture_to_texture(
                self.target.as_image_copy(),
                pass.current.as_image_copy(),
                self.target.size(),
            );
        }
        let current = pass.current.create_view(&Default::default());
        let frozen = pass
            .frozen
            .as_ref()
            .map_or(&pass.current, |v| &v.1)
            .create_view(&Default::default());
        let uniform = d.create_buffer_init(&g::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&params),
            usage: g::BufferUsages::UNIFORM,
        });
        let group = d.create_bind_group(&g::BindGroupDescriptor {
            label: None,
            layout: &pass.pipeline.get_bind_group_layout(0),
            entries: &[
                g::BindGroupEntry {
                    binding: 0,
                    resource: g::BindingResource::TextureView(&current),
                },
                g::BindGroupEntry {
                    binding: 1,
                    resource: g::BindingResource::TextureView(&frozen),
                },
                g::BindGroupEntry {
                    binding: 2,
                    resource: g::BindingResource::Sampler(&self.sampler),
                },
                g::BindGroupEntry {
                    binding: 3,
                    resource: uniform.as_entire_binding(),
                },
            ],
        });
        {
            let mut draw = enc.begin_render_pass(&g::RenderPassDescriptor {
                color_attachments: &[Some(g::RenderPassColorAttachment {
                    view: &self.target.create_view(&Default::default()),
                    depth_slice: None,
                    resolve_target: None,
                    ops: g::Operations {
                        load: g::LoadOp::Clear(g::Color::BLACK),
                        store: g::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            draw.set_pipeline(&pass.pipeline);
            draw.set_bind_group(0, &group, &[]);
            draw.draw(0..3, 0..1);
        }
        self.queue.submit([enc.finish()]);
        pass.composed = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(id: &str, color: &str) -> V {
        let mut s = crate::editor::blank(id, id);
        s["setup"]["camera"] = json!({"x":8,"y":8,"width":16,"height":16,"zoom":1});
        s["setup"]["objects"] =
            json!([{"id":"bg","type":"prop","x":8,"y":8,"width":32,"height":32,"color":color}]);
        s["script"] = json!([{"type":"action","duration":1000,"actions":[]}]);
        s
    }

    #[test]
    fn timing_clamps_without_changing_scene_duration() {
        let mut s = solid("b", "#0000ff");
        assert_eq!(sample(&s, 0.), None);
        s["aaTransition"] = json!({"type":"unknown"});
        assert_eq!(sample(&s, 0.), None);
        s["aaTransition"] = json!({"type":"fadeIn","durationMs":2000});
        assert_eq!(sample(&s, 500.), Some([1., 0.5, 1., 0.]));
        s["aaTransition"]["durationMs"] = json!(0);
        s["aaFadeOutMs"] = json!(200);
        assert_eq!(sample(&s, 800.), None);
        assert_eq!(sample(&s, 900.), Some([0., 1., 0.5, 0.]));
        assert_eq!(length(&s), 1000.);
    }

    #[test]
    fn previous_never_crosses_episodes() {
        let s = json!({"id":"b","aaTransition":{"type":"dissolve"}});
        let p = json!({"episodes":[{"scenes":[{"id":"a"},s]},{"scenes":[s]}]});
        assert_eq!(previous(&p, &p["episodes"][1]["scenes"][0]), None);
        assert_eq!(
            previous(&p, &p["episodes"][0]["scenes"][1]),
            Some(&json!({"id":"a"}))
        );
    }

    #[test]
    fn gpu_transitions_match_worker_and_export_after_seek() -> Result<()> {
        let root = Path::new(".");
        let a = solid("a", "#ff0000");
        let mut b = solid("b", "#0000ff");
        let mut gpu = Renderer::headless(16, 16)?;
        let worker = json!({"_transitionPrevious":a});
        for &(kind, _, _) in &MODES[1..] {
            b["aaTransition"] = json!({"type":kind,"durationMs":400});
            let p = json!({"episodes":[{"scenes":[a,b]}]});
            gpu.draw_scene(root, &p, &b, 200., false);
            let pixels = gpu.pixels()?;
            let rgb = |x: usize| &pixels[(8 * 16 + x) * 4..(8 * 16 + x) * 4 + 3];
            match kind {
                "flashWhite" => assert_eq!(rgb(8), [255, 255, 255]),
                "flashBlack" | "fade" => assert_eq!(rgb(8), [0, 0, 0]),
                "pushLeft" => {
                    assert_eq!(rgb(3), [255, 0, 0]);
                    assert_eq!(rgb(12), [0, 0, 255]);
                }
                "pushRight" => {
                    assert_eq!(rgb(3), [0, 0, 255]);
                    assert_eq!(rgb(12), [255, 0, 0]);
                }
                "dissolve" => assert!(rgb(8)[0].abs_diff(128) <= 1 && rgb(8)[2].abs_diff(128) <= 1),
                _ => (),
            }
            gpu.draw_scene(root, &p, &b, 400., false);
            assert_eq!(&gpu.pixels()?[544..547], [0, 0, 255]);
            gpu.draw(root, &worker, &evaluate(root, &worker, &b, 200., false));
            gpu.compose_transition(root, &worker, &b, 200.);
            gpu.compose_transition(root, &worker, &b, 200.);
            assert_eq!(gpu.pixels()?, pixels, "{kind}");
        }
        gpu.draw_scene(root, &worker, &b, 0., true);
        assert_eq!(&gpu.pixels()?[544..547], [0, 0, 255]);
        Ok(())
    }
}
