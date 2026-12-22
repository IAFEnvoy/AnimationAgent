use super::*;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::Mutex,
};

const FIELDS: [&str; 5] = ["meta", "assets", "expressions", "backgrounds", "actors"];
const LIMIT: usize = 64;
const ROW: f32 = 72.;

fn revision(path: &Path, p: &V) -> u64 {
    let mut h = DefaultHasher::new();
    path.hash(&mut h);
    for k in FIELDS {
        p[k].hash(&mut h);
    }
    h.finish()
}
fn key(base: u64, s: &V) -> u64 {
    let mut h = DefaultHasher::new();
    base.hash(&mut h);
    s.hash(&mut h);
    h.finish()
}
fn dimensions(p: &V) -> [u32; 2] {
    let aspect = Layout::for_project(p).aspect;
    let w = 224f32.min(144. * aspect);
    [w.round() as u32, (w / aspect).round() as u32]
}

struct Job {
    key: u64,
    root: PathBuf,
    project: Arc<V>,
    scene: V,
}
type Reply = (u64, Result<e::ColorImage>);
struct Worker {
    send: mpsc::Sender<Job>,
    recv: mpsc::Receiver<Reply>,
}
impl Worker {
    fn start() -> Result<Self> {
        let (send, jobs) = mpsc::channel::<Job>();
        let (results, recv) = mpsc::channel();
        std::thread::Builder::new()
            .name("scene-posters".into())
            .spawn(move || {
                let mut renderer = None;
                while let Ok(job) = jobs.recv_timeout(Duration::from_secs(15)) {
                    let image = render(&mut renderer, &job);
                    if results.send((job.key, image)).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self { send, recv })
    }
}
fn render(renderer: &mut Option<Renderer>, job: &Job) -> Result<e::ColorImage> {
    let [w, h] = dimensions(&job.project);
    if renderer
        .as_ref()
        .is_none_or(|r| r.target.width() != w || r.target.height() != h)
    {
        *renderer = Some(Renderer::headless(w, h)?);
    }
    let gpu = renderer.as_mut().unwrap();
    // A scene's own first frame, never the previous scene's outgoing transition.
    let frame = evaluate(&job.root, &job.project, &job.scene, 0., false);
    gpu.draw(&job.root, &job.project, &frame);
    Ok(e::ColorImage::from_rgba_unmultiplied(
        [w as usize, h as usize],
        &gpu.pixels()?,
    ))
}

// One in-flight request, no backlog of scenes that have scrolled out of view.
#[derive(Default)]
struct Cache {
    worker: Option<Worker>,
    pending: Option<u64>,
    snapshot: Option<(u64, Arc<V>)>,
    cards: Vec<(u64, Result<e::TextureHandle, String>)>,
}
impl Cache {
    fn put(&mut self, k: u64, card: Result<e::TextureHandle, String>) {
        self.cards.retain(|(id, _)| *id != k);
        if self.cards.len() >= LIMIT {
            let _ = self.cards.remove(0);
        }
        self.cards.push((k, card));
    }
    fn poll(&mut self, ctx: &e::Context) {
        let Some(k) = self.pending else { return };
        let card = match self.worker.as_ref().unwrap().recv.try_recv() {
            Ok((id, result)) => {
                debug_assert_eq!(id, k);
                result
                    .map(|img| {
                        ctx.load_texture(format!("scene-{k:x}"), img, e::TextureOptions::LINEAR)
                    })
                    .map_err(|e| e.to_string())
            }
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.worker = None;
                Err("缩略图渲染中断".into())
            }
        };
        self.pending = None;
        self.put(k, card);
    }
    fn request(&mut self, doc: &Document, base: u64, s: &V, k: u64) -> Result<()> {
        if self.snapshot.as_ref().is_none_or(|(id, _)| *id != base) {
            let project = FIELDS
                .into_iter()
                .map(|f| (f.to_owned(), doc.p[f].clone()))
                .collect::<serde_json::Map<_, _>>();
            self.snapshot = Some((base, Arc::new(project.into())));
        }
        let mut job = Job {
            key: k,
            root: doc.root().to_owned(),
            project: self.snapshot.as_ref().unwrap().1.clone(),
            scene: s.clone(),
        };
        if let Some(worker) = &self.worker {
            match worker.send.send(job) {
                Ok(()) => {
                    self.pending = Some(k);
                    return Ok(());
                }
                Err(err) => job = err.0, // idle timeout
            }
        }
        let worker = Worker::start()?;
        worker
            .send
            .send(job)
            .map_err(|_| anyhow::anyhow!("无法启动缩略图渲染"))?;
        self.worker = Some(worker);
        self.pending = Some(k);
        Ok(())
    }
    fn poster(&mut self, ui: &Ui, doc: &Document, base: u64, s: &V, rect: Rect) {
        let k = key(base, s);
        let painter = ui.painter();
        painter.rect_filled(rect, 4., INK);
        let label = if let Some(i) = self.cards.iter().position(|(id, _)| *id == k) {
            let entry = self.cards.remove(i);
            self.cards.push(entry);
            match &self.cards.last().unwrap().1 {
                Ok(tex) => {
                    let size = tex.resolution_vec2();
                    let scale = (rect.width() / size.x).min(rect.height() / size.y);
                    painter.image(
                        tex.id(),
                        Rect::from_center_size(rect.center(), size * scale),
                        Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                        C::WHITE,
                    );
                    return;
                }
                Err(_) => "不可用",
            }
        } else {
            if self.pending.is_none()
                && let Err(err) = self.request(doc, base, s, k)
            {
                self.put(k, Err(err.to_string()));
            }
            "加载中…"
        };
        painter.text(
            rect.center(),
            e::Align2::CENTER_CENTER,
            label,
            e::FontId::proportional(11.),
            C::GRAY,
        );
    }
}

#[derive(Clone, PartialEq)]
struct Drag {
    path: PathBuf,
    episode: String,
    scene: String,
}
impl Drag {
    fn new(doc: &Document, s: &V) -> Self {
        Self {
            path: doc.path.clone(),
            episode: st(&doc.p["episodes"][doc.ep], "id").into(),
            scene: st(s, "id").into(),
        }
    }
}
pub(super) struct DropAt {
    source: Drag,
    target: String,
    after: bool,
}
impl DropAt {
    pub(super) fn apply(self, doc: &mut Document) -> bool {
        let ep = &mut doc.p["episodes"][doc.ep];
        if self.source.path != doc.path || self.source.episode != st(ep, "id") {
            return false;
        }
        let Some(scenes) = ep["scenes"].as_array_mut() else {
            return false;
        };
        let locate = |id: &str| {
            let mut ids = scenes
                .iter()
                .enumerate()
                .filter(|(_, s)| !id.is_empty() && s["id"] == id);
            let (i, _) = ids.next()?;
            ids.next().is_none().then_some(i)
        };
        let (Some(from), Some(to)) = (locate(&self.source.scene), locate(&self.target)) else {
            return false;
        };
        if from == to {
            return false;
        }
        let next = to + usize::from(self.after) - usize::from(from < to);
        move_scene(scenes, &mut doc.sc, from, next)
    }
}
pub(super) fn move_scene(scenes: &mut Vec<V>, current: &mut usize, from: usize, to: usize) -> bool {
    if from == to || from >= scenes.len() || to >= scenes.len() {
        return false;
    }
    let scene = scenes.remove(from);
    scenes.insert(to, scene);
    if *current == from {
        *current = to;
    } else if from < *current && *current <= to {
        *current -= 1;
    } else if to <= *current && *current < from {
        *current += 1;
    }
    true
}

pub(super) fn show(
    ui: &mut Ui,
    doc: &Document,
    targets: &mut BTreeSet<String>,
    choose: &mut Option<(usize, usize)>,
) -> Option<DropAt> {
    let ep = &doc.p["episodes"][doc.ep];
    let scenes = arr(ep, "scenes");
    if scenes.is_empty() {
        return None;
    }
    let id = e::Id::unique("episode-storyboard");
    let state = ui.data_mut(|d| {
        if let Some(c) = d.get_temp::<Arc<Mutex<Cache>>>(id) {
            c
        } else {
            let c = Arc::new(Mutex::new(Cache::default()));
            d.insert_temp(id, c.clone());
            c
        }
    });
    let mut cache = state.lock().unwrap();
    let mut locate = false;
    ui.horizontal_wrapped(|ui| {
        locate = ui.small_button("定位当前场").clicked();
        if ui
            .add_enabled(
                cache.pending.is_none(),
                e::Button::new("刷新缩略图").small(),
            )
            .on_hover_text("素材文件更新后重新生成首帧")
            .clicked()
        {
            *cache = Cache::default();
        }
    });
    cache.poll(ui.ctx());
    let mut action = None;
    let mut base = None;
    let mut area = e::ScrollArea::vertical()
        .id_salt(("storyboard", &doc.path, st(ep, "id")))
        .max_height(340.)
        .auto_shrink([false, true]);
    if locate {
        area = area.vertical_scroll_offset(
            (doc.sc as f32 * (ROW + ui.spacing().item_spacing.y) - 120.).max(0.),
        );
    }
    area.show_rows(ui, ROW, scenes.len(), |ui, rows| {
        for j in rows {
            let s = &scenes[j];
            let scene_id = st(s, "id");
            ui.push_id(scene_id, |ui| {
                ui.horizontal(|ui| {
                    let mut included = targets.contains(scene_id);
                    if ui
                        .checkbox(&mut included, "")
                        .on_hover_text("加入 Agent 批次")
                        .changed()
                    {
                        if included {
                            targets.insert(scene_id.to_owned());
                        } else {
                            targets.remove(scene_id);
                        }
                    }
                    let (rect, response) = ui.allocate_exact_size(
                        vec2(ui.available_width().max(1.), ROW),
                        Sense::click_and_drag(),
                    );
                    if !ui.is_rect_visible(rect) {
                        return;
                    }
                    let selected = doc.sc == j;
                    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
                    painter.rect_filled(
                        rect,
                        5.,
                        if selected {
                            MINT.gamma_multiply(0.16)
                        } else if response.hovered() {
                            ui.visuals().widgets.hovered.bg_fill
                        } else {
                            ui.visuals().faint_bg_color
                        },
                    );
                    let poster = Rect::from_min_size(
                        rect.min + vec2(4., 4.),
                        vec2((rect.width() * 0.48).clamp(1., 114.), ROW - 8.),
                    );
                    cache.poster(
                        ui,
                        doc,
                        *base.get_or_insert_with(|| revision(&doc.path, &doc.p)),
                        s,
                        poster,
                    );
                    let x = poster.right() + 7.;
                    let accent = if selected {
                        MINT
                    } else {
                        ui.visuals().weak_text_color()
                    };
                    painter.text(
                        pos2(x, rect.top() + 10.),
                        e::Align2::LEFT_TOP,
                        format!("{:02}  ·  {} 层", j + 1, arr(&s["setup"], "objects").len()),
                        e::FontId::proportional(11.),
                        accent,
                    );
                    painter.text(
                        pos2(x, rect.top() + 35.),
                        e::Align2::LEFT_TOP,
                        st(s, "title"),
                        e::FontId::proportional(14.),
                        ui.visuals().text_color(),
                    );
                    if selected {
                        painter.rect_stroke(rect, 5., Stroke::new(1., MINT), e::StrokeKind::Inside);
                    }
                    if response.clicked() && !selected {
                        *choose = Some((doc.ep, j));
                    }
                    if response.drag_started() {
                        response.dnd_set_drag_payload(Drag::new(doc, s));
                    }
                    if response.dnd_hover_payload::<Drag>().is_some()
                        && let Some(pos) = ui.input(|i| i.pointer.latest_pos())
                    {
                        let after = pos.y > rect.center().y;
                        let y = if after {
                            rect.bottom() - 1.
                        } else {
                            rect.top() + 1.
                        };
                        painter.line_segment(
                            [pos2(rect.left(), y), pos2(rect.right(), y)],
                            Stroke::new(2., MINT),
                        );
                        let clip = ui.clip_rect();
                        if pos.y < clip.top() + 18. {
                            ui.scroll_with_delta(vec2(0., 8.));
                        } else if pos.y > clip.bottom() - 18. {
                            ui.scroll_with_delta(vec2(0., -8.));
                        }
                        if let Some(source) = response.dnd_release_payload::<Drag>() {
                            action = Some(DropAt {
                                source: (*source).clone(),
                                target: scene_id.to_owned(),
                                after,
                            });
                        }
                    }
                    response.on_hover_text(format!(
                        "{}\n单击跳转 · 拖到场景上半部或下半部插入",
                        st(s, "title")
                    ));
                });
            });
        }
    });
    if cache.pending.is_some() {
        ui.ctx().request_repaint_after(Duration::from_millis(50));
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Document {
        let mut doc = Document::default();
        doc.path = PathBuf::from("project/demo.aaproj");
        doc.p = json!({"episodes":[{"id":"ep","scenes":[
            {"id":"a","title":"same","setup":{"objects":[{"id":"actor","refId":"asset"}]},"script":[{"target":"actor"}]},
            {"id":"b","title":"same","aaTransition":{"type":"fade"}},
            {"id":"c","title":"end"}
        ]}],"assets":{"props":[{"id":"asset","url":"a.png"}]}});
        doc
    }
    #[test]
    fn drop_keeps_current_scene_and_all_references() {
        for current in 0..3 {
            for from in 0..3 {
                for to in 0..3 {
                    for after in [false, true] {
                        let mut doc = fixture();
                        doc.sc = current;
                        doc.object = "actor".into();
                        doc.block = 3;
                        let original = doc.p["episodes"][0]["scenes"].clone();
                        let action = DropAt {
                            source: Drag::new(&doc, &original[from]),
                            target: st(&original[to], "id").into(),
                            after,
                        };
                        action.apply(&mut doc);
                        assert_eq!(doc.scene(), &original[current]);
                        assert_eq!(doc.object, "actor");
                        assert_eq!(doc.block, 3);
                        let scenes = arr(&doc.p["episodes"][0], "scenes");
                        assert_eq!(scenes.len(), 3);
                        for value in original.as_array().unwrap() {
                            assert!(scenes.contains(value));
                        }
                        if from != to {
                            let a = scenes.iter().position(|v| v == &original[from]).unwrap();
                            let b = scenes.iter().position(|v| v == &original[to]).unwrap();
                            assert_eq!(a.abs_diff(b), 1);
                            assert_eq!(a > b, after);
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn jump_resets_playhead_but_keeps_batch_ids() {
        let mut app = Studio::default();
        app.doc = fixture();
        app.time = 300.;
        app.doc.block = 2;
        app.doc.object = "actor".into();
        app.targets.insert("a".into());
        select(&mut app, 0, 1);
        assert_eq!(app.doc.scene()["id"], "b");
        assert_eq!(app.time, 0.);
        assert_eq!(app.doc.block, 0);
        assert!(app.doc.object.is_empty());
        assert!(app.targets.contains("a"));
    }
    #[test]
    fn stale_drag_cannot_move_a_different_scene() {
        let mut doc = fixture();
        let source = Drag::new(&doc, doc.scene());
        for field in ["path", "episode", "missing", "duplicate"] {
            doc = fixture();
            match field {
                "path" => doc.path = "other.aaproj".into(),
                "episode" => doc.p["episodes"][0]["id"] = json!("other"),
                "missing" => doc.scene_mut()["id"] = json!("gone"),
                _ => doc.p["episodes"][0]["scenes"][1]["id"] = json!("a"),
            }
            let before = doc.p.clone();
            assert!(
                !DropAt {
                    source: source.clone(),
                    target: "c".into(),
                    after: true
                }
                .apply(&mut doc)
            );
            assert_eq!(before, doc.p);
        }
    }
    #[test]
    fn poster_key_tracks_content_not_order_and_cache_is_bounded() {
        let mut doc = fixture();
        let fingerprint = |d: &Document| key(revision(&d.path, &d.p), d.scene());
        let first = fingerprint(&doc);
        move_scene(
            doc.p["episodes"][0]["scenes"].as_array_mut().unwrap(),
            &mut doc.sc,
            0,
            2,
        );
        assert_eq!(first, fingerprint(&doc));
        doc.scene_mut()["setup"]["objects"][0]["x"] = json!(23);
        let edited = fingerprint(&doc);
        assert_ne!(first, edited);
        doc.p["assets"]["props"][0]["url"] = json!("b.png");
        assert_ne!(edited, fingerprint(&doc));
        let mut cache = Cache::default();
        for k in 0..=LIMIT {
            cache.put(k as u64, Err("test".into()));
        }
        assert_eq!(cache.cards.len(), LIMIT);
        assert_eq!(cache.cards[0].0, 1);
        cache.put(1, Err("retry".into()));
        assert_eq!(cache.cards.len(), LIMIT);
        assert_eq!(cache.cards.last().unwrap().0, 1);
    }
    #[test]
    fn only_one_visible_poster_is_queued_without_cloning_the_episode() {
        let mut doc = fixture();
        doc.p["episodes"][0]["scenes"] =
            V::Array((0..1000).map(|i| json!({"id":i.to_string()})).collect());
        let ctx = e::Context::default();
        let (send, jobs) = mpsc::channel();
        let (_result, recv) = mpsc::channel();
        let cache = Arc::new(Mutex::new(Cache {
            worker: Some(Worker { send, recv }),
            ..Default::default()
        }));
        ctx.data_mut(|d| d.insert_temp(e::Id::unique("episode-storyboard"), cache.clone()));
        let _ = ctx.run_ui(
            e::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300., 240.))),
                ..Default::default()
            },
            |ui| {
                show(ui, &doc, &mut BTreeSet::new(), &mut None);
            },
        );
        let job = jobs.try_recv().unwrap();
        assert_eq!(job.scene["id"], "0");
        assert!(job.project["episodes"].is_null());
        assert!(jobs.try_recv().is_err());
    }
    #[test]
    fn gpu_poster_uses_scene_first_frame_and_project_aspect() -> Result<()> {
        let project = json!({"meta":{"resolution":{"w":900,"h":1600}}});
        let scene = json!({"setup":{"camera":{"x":50,"y":50,"width":100,"height":100},"objects":[{"id":"bg","type":"prop","x":50,"y":50,"width":100,"height":100,"color":"#ff0000"}]}});
        let img = render(
            &mut None,
            &Job {
                key: 1,
                project: Arc::new(project),
                root: PathBuf::from("."),
                scene,
            },
        )?;
        assert_eq!(img.resolution(), [81, 144]);
        assert_eq!(img[(40, 72)], C::RED);
        Ok(())
    }
}
