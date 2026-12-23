//! Window-independent WGPU preview. The host owns presentation and input events.
use super::{
    Renderer,
    preview::{Scene, Status, Worker},
};
use crate::{
    editor::version,
    timeline::{Frame, evaluate, n},
};
use anyhow::Result;
use serde_json::Value as V;
use std::{path::Path, time::Duration};

#[derive(Debug, Clone, Copy)]
pub struct Layout {
    pub aspect: f32,
    pub pixels: [u32; 2],
}
impl Layout {
    pub fn for_project(project: &V) -> Self {
        let res = &project["meta"]["resolution"];
        let aspect = (n(res, "w", 1920.) / n(res, "h", 1080.).max(1.)).clamp(0.2, 5.);
        let w = (1280. * aspect.min(1.)) as u32;
        Self {
            aspect,
            pixels: [w, (w as f32 / aspect) as u32],
        }
    }
    /// Coordinates and pan are in the same logical units; no physical DPI conversion.
    pub fn fit(self, center: [f32; 2], area: [f32; 2], pan: [f32; 2], zoom: f32) -> Viewport {
        let width =
            (area[0] - 36.).min((area[1] - 36.) * self.aspect).max(1.) * zoom.clamp(0.25, 6.);
        let size = [width, width / self.aspect];
        Viewport {
            min: std::array::from_fn(|i| center[i] + pan[i] - size[i] * 0.5),
            size,
        }
    }
}
#[derive(Debug, Clone, Copy)]
pub struct Viewport {
    pub min: [f32; 2],
    pub size: [f32; 2],
}
impl Viewport {
    pub fn screen(self, p: [f32; 2]) -> [f32; 2] {
        std::array::from_fn(|i| self.min[i] + p[i] * self.size[i])
    }
    pub fn normalized(self, p: [f32; 2]) -> [f32; 2] {
        std::array::from_fn(|i| (p[i] - self.min[i]) / self.size[i])
    }
}
pub struct Stage {
    gpu: Renderer,
    preview: Option<Worker>,
    adapter: String,
    root: Option<std::path::PathBuf>,
    revision: String,
    render_key: String,
    feedback: bool,
    video: bool,
    visible: bool,
    playback_time: Option<f32>,
}
pub struct Request<'a> {
    pub root: &'a Path,
    pub project: &'a V,
    pub scene: &'a V,
    /// Scene time in milliseconds.
    pub time: f32,
    pub setup: bool,
    pub playing: bool,
}
pub struct Outcome {
    pub pending: bool,
    pub published: bool,
    pub ready: bool,
    pub quick: bool,
    pub busy: bool,
    pub message: String,
    pub error: String,
    pub draw_time: Option<Duration>,
}
impl Stage {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        adapter: String,
        layout: Layout,
    ) -> Self {
        let [w, h] = layout.pixels;
        Self {
            gpu: Renderer::new(device.clone(), queue.clone(), w, h),
            preview: None,
            adapter,
            root: None,
            revision: String::new(),
            render_key: String::new(),
            feedback: false,
            video: false,
            visible: false,
            playback_time: None,
        }
    }
    /// Stable for the lifetime of this stage. Rebind when replacing the stage.
    pub fn texture(&self) -> &wgpu::Texture {
        &self.gpu.target
    }
    pub fn visible(&self) -> bool {
        self.visible
    }
    pub fn warning(&self) -> &str {
        &self.gpu.warning
    }
    pub fn pending(&self) -> bool {
        self.preview.as_ref().is_some_and(|w| w.pending)
    }
    pub fn hits(&self) -> &[super::Hit] {
        if self.visible { &self.gpu.hits } else { &[] }
    }
    pub(crate) fn renderer(&self) -> &Renderer {
        &self.gpu
    }
    pub(crate) fn worker_status(&self) -> Option<Status> {
        self.preview.as_ref().map(Worker::status)
    }
    pub(crate) fn take_node(&mut self) -> Option<Option<super::preview::NodeImage>> {
        let worker = self.preview.as_mut()?;
        std::mem::take(&mut worker.published).then(|| worker.node.take())
    }
    pub(crate) fn reload_plugins(&mut self) {
        self.preview = None;
        self.gpu.reload_plugins();
        self.invalidate()
    }
    pub(crate) fn clear_feedback(&mut self, files: bool) {
        self.invalidate();
        if let Some(w) = &mut self.preview {
            w.clear(files)
        } else if !files {
            self.gpu.drop_checkpoints()
        }
    }
    pub fn invalidate(&mut self) {
        self.playback_time = None;
        self.visible = false;
        self.render_key.clear()
    }
    pub fn clear(&mut self) {
        self.preview = None;
        self.gpu.clear();
        self.invalidate()
    }
    pub fn render(&mut self, request: Request<'_>) -> Result<Outcome> {
        let result = self.render_with(request, None, None)?;
        let _ = self.take_node();
        Ok(result)
    }
    pub(crate) fn render_with(
        &mut self,
        request: Request<'_>,
        draft: Option<(&str, &dyn Fn(&V) -> V)>,
        path: Option<(&str, &dyn Fn(&mut Frame))>,
    ) -> Result<Outcome> {
        let Request {
            root,
            project,
            scene: s,
            time,
            setup,
            playing,
        } = request;
        if self.root.as_deref() != Some(root) {
            if self.root.is_some() {
                self.clear();
            }
            self.root = Some(root.to_owned());
        }
        let view = self;
        let mut draw_time = None;
        let previous = super::transition::previous(project, s);
        let revision = format!(
            "{}-{}-{}-{}-{}-{}-{:?}",
            version(s) + &previous.map(version).unwrap_or_default(),
            version(&project["actors"]),
            version(&project["assets"]),
            version(&project["meta"]),
            version(&project["expressions"]),
            version(&project["backgrounds"]),
            draft.as_ref().map(|v| v.0)
        );
        let changed = view.revision != revision;
        if changed || view.render_key.is_empty() {
            view.video = super::video::project_has_video(project);
            view.feedback = [
                s,
                &project["assets"],
                &project["expressions"],
                &project["backgrounds"],
            ]
            .iter()
            .any(|v| {
                let mut found = false;
                let _ = crate::effects::visit(v, &mut |q| {
                    if q["profile"] == "graph"
                        && crate::effects::snapshot()
                            .resolve(q)
                            .is_ok_and(|fx| fx.graph.plan(&q["nodes"]).is_ok_and(|g| g.feedback))
                    {
                        found = true;
                    }
                    Ok(())
                });
                found
            });
        }

        let key = format!(
            "{:?}-{revision}-{}-{}-{playing}",
            path.as_ref().map(|v| v.0),
            time,
            setup
        );
        let async_display =
            draft.is_some() || (!setup && path.is_none() && (view.feedback || view.video));
        let background = async_display || view.feedback;
        if !background {
            view.preview = None;
        }
        // Never upload a queued result after a seek, edit or mode switch. Playback
        // alone may consume the previous sample while advancing the clock.
        let new_request = key != view.render_key;
        let advancing = playing
            && async_display
            && !changed
            && view.playback_time.is_some_and(|previous| time >= previous);
        if changed {
            view.visible = false;
        }
        let mut status = Status::default();
        let mut published = false;
        if (!new_request || advancing)
            && let Some(worker) = &mut view.preview
        {
            status = worker.poll(&mut view.gpu);
            published = worker.published;
            view.visible |= published;
        }
        let waiting = advancing && view.pending();
        if new_request && !waiting {
            if background {
                if view.preview.is_none() {
                    view.preview = Some(Worker::new(&view.gpu, view.adapter.clone())?);
                }
                let worker = view.preview.as_mut().unwrap();
                worker.request(
                    &revision,
                    || Scene {
                        root: root.to_owned(),
                        project: ["meta", "assets", "expressions", "backgrounds", "actors"]
                            .into_iter()
                            .map(|k| (k.to_owned(), project[k].clone()))
                            .chain(previous.map(|v| ("_transitionPrevious".to_owned(), v.clone())))
                            .collect::<serde_json::Map<_, _>>()
                            .into(),
                        scene: draft.as_ref().map_or_else(|| s.clone(), |d| (d.1)(s)),
                        key: revision.clone(),
                        draft: draft.is_some(),
                        feedback: view.feedback,
                    },
                    async_display.then_some(time),
                    playing,
                );
                status = worker.status();
            }
            if !async_display {
                // The host samples this target directly on its own device.
                let start = std::time::Instant::now();
                if let Some(path) = &path {
                    let mut f = evaluate(root, project, s, time, true);
                    (path.1)(&mut f);
                    view.gpu.draw(root, project, &f);
                } else {
                    view.gpu.draw_scene(root, project, s, time, setup);
                }
                draw_time = Some(start.elapsed());
                view.visible = true;
            }
            view.playback_time = (playing && async_display).then_some(time);
            view.revision = revision;
            view.render_key = key;
        }
        let pending = view.preview.as_ref().is_some_and(|w| w.pending);

        let quick = view.preview.as_ref().is_some_and(|w| w.quick);
        let Status {
            busy,
            message,
            error,
            ..
        } = status;
        Ok(Outcome {
            pending,
            published,
            ready: !pending && view.visible && view.warning().is_empty() && error.is_empty(),
            quick,
            busy,
            message,
            error,
            draw_time,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_target_matches_direct_renderer() -> Result<()> {
        let doc = crate::document::Document::open(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/stage.aaproj"),
        )?;
        let mut direct = Renderer::headless(320, 180)?;
        let mut stage = Stage::new(
            &direct.device,
            &direct.queue,
            String::new(),
            Layout {
                aspect: 16. / 9.,
                pixels: [320, 180],
            },
        );
        let texture = stage.texture().clone();
        for time in [0., 400., 120.] {
            let request = || Request {
                root: doc.root(),
                project: &doc.p,
                scene: doc.scene(),
                time,
                setup: false,
                playing: false,
            };
            direct.draw_scene(doc.root(), &doc.p, doc.scene(), time, false);
            assert!(stage.render(request())?.draw_time.is_some());
            assert_eq!(stage.texture(), &texture);
            assert!(stage.gpu.pixels()? == direct.pixels()?);
            assert!(stage.render(request())?.draw_time.is_none());
            stage.invalidate();
            assert!(stage.render(request())?.draw_time.is_some());
        }
        Ok(())
    }
    #[test]
    fn feedback_seek_switch_and_export_parity() -> Result<()> {
        use std::time::Instant;
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples")
            .canonicalize()?;
        let project = crate::package::read(&root.join("post-feedback.aaproj"))?;
        let scene = &project["episodes"][0]["scenes"][0];
        let mut other = scene.clone();
        other["id"] = "second".into();
        // Odd width forces a padded transfer.
        let mut export = Renderer::headless(97, 55)?;
        let mut stage = Stage::new(
            &export.device,
            &export.queue,
            String::new(),
            Layout {
                aspect: 97. / 55.,
                pixels: [97, 55],
            },
        );
        let texture = stage.texture().clone();
        let request = |scene, time, playing| Request {
            root: &root,
            project: &project,
            scene,
            time,
            playing,
            setup: false,
        };
        stage.render(request(scene, 18000., false))?;
        for i in 0..32 {
            let outcome = stage.render(request(
                if i % 2 == 0 { &other } else { scene },
                (i * 439) as f32,
                false,
            ))?;
            assert!(
                outcome.pending
                    && !outcome.published
                    && !stage.visible()
                    && stage.hits().is_empty()
            );
        }
        for (index, (s, time)) in [(&other, 400.), (&other, 80.), (scene, 240.), (scene, 0.)]
            .into_iter()
            .enumerate()
        {
            let start = Instant::now();
            loop {
                let result = stage.render(request(s, time, true))?;
                assert!(result.error.is_empty(), "{}", result.error);
                if result.ready {
                    assert!(result.published);
                    break;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(30),
                    "{}",
                    result.message
                );
                std::thread::sleep(Duration::from_millis(2));
            }
            assert_eq!(stage.texture(), &texture);
            let cached = stage.render(request(s, time, true))?;
            assert!(cached.ready && !cached.published);
            export.draw_scene(&root, &project, s, time, false);
            let expected = export.pixels()?;
            let actual = stage.gpu.pixels()?;
            assert!(expected == actual, "sample {index}");
            for fit in [
                crate::media::Fit::Pad,
                crate::media::Fit::Crop,
                crate::media::Fit::Blur,
            ] {
                let resize = |pixels| crate::media::fit_frame(pixels, (97, 55), (64, 64), fit);
                assert!(resize(expected.clone())? == resize(actual.clone())?);
            }
        }
        stage.clear_feedback(false);
        assert!(!stage.visible());
        assert!(stage.render(request(scene, 0., false))?.pending);
        stage.clear();
        assert!(!stage.pending() && !stage.visible());
        Ok(())
    }
    #[test]
    fn viewport_roundtrip() {
        for (w, h, pixels) in [
            (1920, 1080, [1280, 720]),
            (1080, 1920, [720, 1280]),
            (1, 1, [1280, 1280]),
        ] {
            let layout =
                Layout::for_project(&serde_json::json!({"meta":{"resolution":{"w":w,"h":h}}}));
            assert_eq!(layout.pixels, pixels);
            for zoom in [0.25, 1., 6.] {
                let v = layout.fit([400., 300.], [800., 600.], [20., -10.], zoom);
                assert_eq!(v.screen([0.5, 0.5]), [420., 290.]);
                for p in [[-0.2, 1.1], [0.3, 0.75], [1., 0.]] {
                    let q = v.normalized(v.screen(p));
                    assert!((q[0] - p[0]).abs() + (q[1] - p[1]).abs() < 0.00001);
                }
            }
        }
    }
}
