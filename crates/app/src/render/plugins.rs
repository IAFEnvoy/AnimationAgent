use super::*;
use crate::effects::{Plugin, Registry};
use std::sync::Arc;

pub(super) struct EffectPass {
    pub pipeline: g::RenderPipeline,
    pub vertices: u32,
    pub group: g::BindGroup,
}
pub(super) struct Stage<'a> {
    pub sources: &'a [g::Texture],
    pub plan: Option<&'a crate::effects::Plan>,
    pub key: &'a str,
    pub size: [u32; 2],
}
pub(super) struct Filters {
    pub objects: HashMap<crate::effects::ObjectInput, g::Texture>,
    pub history: HashMap<String, g::Texture>,
    blank: g::Texture,
    pub registry: Arc<Registry>,
    pictures: HashMap<(String, usize), g::Texture>,
    sampler: g::Sampler,
    pipelines: HashMap<String, Result<g::RenderPipeline, String>>,
}
impl Filters {
    pub fn new(device: &g::Device) -> Self {
        Self {
            registry: crate::effects::snapshot(),
            objects: HashMap::new(),
            history: HashMap::new(),
            blank: texture(device, 1, 1),
            sampler: device.create_sampler(&g::SamplerDescriptor {
                mag_filter: g::FilterMode::Linear,
                min_filter: g::FilterMode::Linear,
                ..Default::default()
            }),
            pictures: HashMap::new(),
            pipelines: HashMap::new(),
        }
    }
    pub fn prepare(
        &mut self,
        (device, queue): (&g::Device, &g::Queue),
        effect: &V,
        stage: Stage<'_>,
        logical: [f32; 2],
        pass: usize,
    ) -> Result<EffectPass> {
        let fx = self.registry.resolve(&effect["_effectParams"])?;
        let pipeline = self
            .pipelines
            .entry(fx.digest.clone())
            .or_insert_with(|| compile(device, fx))
            .as_ref()
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let sources = stage.sources;
        let src = &sources[0];
        let mut views = vec![];
        if fx.profile == "graph" {
            use crate::effects::Input;
            let plan = stage.plan.context("无效渲染图")?;
            for input in &plan.nodes[pass] {
                let tex = match *input {
                    Input::Source => src,
                    Input::Previous => self.history.get(stage.key).unwrap_or(&self.blank),
                    Input::Object(ref id) => self.objects.get(id).unwrap_or(&self.blank),
                    Input::Node(i) => &sources[i + 1],
                    Input::Picture(i) => self
                        .pictures
                        .entry((fx.digest.clone(), i))
                        .or_insert_with(|| {
                            let img = &fx.graph.pictures[i].pixels;
                            let t = texture(device, img.width(), img.height());
                            queue.write_texture(
                                t.as_image_copy(),
                                img,
                                g::TexelCopyBufferLayout {
                                    offset: 0,
                                    bytes_per_row: Some(img.width() * 4),
                                    rows_per_image: None,
                                },
                                t.size(),
                            );
                            t
                        }),
                };
                views.push(tex.create_view(&Default::default()));
            }
            views.resize(4, views[0].clone());
        } else {
            views.push(src.create_view(&Default::default()));
        }
        let mut context = fx.context(effect, [src.width(), src.height()], logical, pass);
        if let Some(plan) = stage.plan {
            let settings = &plan.settings[pass];
            context[21] = plan.nodes.len() as f32;
            context[0] = stage.size[0] as f32;
            context[1] = stage.size[1] as f32;
            if fx.graph.editable {
                context[24] = settings.op as f32;
                context[25] = settings.amount;
            }
        }
        let params = device.create_buffer_init(&g::util::BufferInitDescriptor {
            label: Some(&fx.name),
            contents: bytemuck::cast_slice(&context[..if fx.profile == "basic" { 20 } else { 28 }]),
            usage: g::BufferUsages::UNIFORM,
        });
        let mut entries = vec![g::BindGroupEntry {
            binding: 1,
            resource: params.as_entire_binding(),
        }];
        if fx.profile != "basic" {
            entries.push(g::BindGroupEntry {
                binding: 2,
                resource: g::BindingResource::Sampler(&self.sampler),
            });
        }
        for (binding, view) in [0, 3, 4, 5].into_iter().zip(&views) {
            entries.push(g::BindGroupEntry {
                binding,
                resource: g::BindingResource::TextureView(view),
            });
        }
        let group = device.create_bind_group(&g::BindGroupDescriptor {
            label: Some(&fx.id),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        Ok(EffectPass {
            vertices: if fx.kind == "mesh" {
                6 * context[24] as u32 * context[25] as u32
            } else {
                3
            },
            pipeline: pipeline.clone(),
            group,
        })
    }
}
fn compile(device: &g::Device, fx: &Plugin) -> Result<g::RenderPipeline, String> {
    let scope = device.push_error_scope(g::ErrorFilter::Validation);
    let shader = device.create_shader_module(g::ShaderModuleDescriptor {
        label: Some(&fx.id),
        source: g::ShaderSource::Wgsl(fx.shader().into()),
    });
    let pipeline = device.create_render_pipeline(&g::RenderPipelineDescriptor {
        label: Some(&fx.name),
        layout: None,
        vertex: g::VertexState {
            module: &shader,
            entry_point: Some("aa_vertex"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(g::FragmentState {
            module: &shader,
            entry_point: Some("aa_fragment"),
            compilation_options: Default::default(),
            targets: &[Some(g::ColorTargetState {
                format: FORMAT,
                blend: (fx.kind == "mesh").then_some(g::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: g::ColorWrites::ALL,
            })],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    });
    match pollster::block_on(scope.pop()) {
        Some(e) => Err(format!("{} · {e}", fx.id)),
        None => Ok(pipeline),
    }
}
impl Renderer {
    #[cfg(test)]
    pub fn set_test_registry(&mut self, registry: Registry) {
        self.filters.registry = Arc::new(registry);
    }
    pub fn reload_plugins(&mut self) {
        self.playback = Default::default();
        self.filters = Filters::new(&self.device);
    }
    pub fn registry(&self) -> &Registry {
        &self.filters.registry
    }
    pub fn check_plugins(&self, ep: &V) -> Result<()> {
        self.filters.registry.check(ep)
    }
}
