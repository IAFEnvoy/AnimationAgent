use super::*;
use media::{Fit, Settings};
use std::fs;
#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct Saved {
    name: String,
    base: Option<String>,
    settings: Settings,
}
impl Saved {
    fn restore(&self) -> Result<Settings> {
        let mut cfg = self.settings;
        ensure!(Encoder::ALL.contains(&cfg.choice), "无效的编码器");
        if let Some(id) = &self.base {
            cfg.preset = Some(
                media::Preset::ALL
                    .iter()
                    .find(|p| p.id == id)
                    .context("未知预设")?,
            );
        }
        ensure!(Settings::AUDIO.contains(&cfg.audio), "音频码率无效");
        match cfg.quality {
            Quality::Custom(k) => ensure!((100..=160000).contains(&k), "视频码率无效"),
            Quality::Cq(q) => ensure!((1..=51).contains(&q), "CQ 无效"),
            _ => {}
        }
        Ok(cfg)
    }
}
fn path() -> Result<PathBuf> {
    Ok(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("找不到用户目录")?)
            .join("AnimationAgent/export-presets.json"),
    )
}
fn read(path: &Path) -> Result<Vec<Saved>> {
    if !path.try_exists()? {
        return Ok(vec![]);
    }
    let items: Vec<Saved> = serde_json::from_slice(&fs::read(path)?)?;
    for item in &items {
        item.restore()?;
    }
    Ok(items)
}
fn write(path: &Path, items: &[Saved]) -> Result<()> {
    fs::create_dir_all(path.parent().context("无效路径")?)?;
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&temp, serde_json::to_vec_pretty(items)?)?;
    fs::rename(temp, path)?;
    Ok(())
}
pub(super) struct Job {
    ep: usize,
    cfg: Settings,
}
#[derive(Default)]
pub(super) struct Tools {
    saved: Vec<Saved>,
    name: String,
    message: String,
    locked: bool,
    source: Option<image::RgbaImage>,
    thumb: Option<(u32, u32, Fit, e::TextureHandle)>,
    pub(super) jobs: Vec<Job>,
    pub(super) events: Option<mpsc::Receiver<String>>,
}
impl Tools {
    pub(super) fn open(&mut self, gpu: Option<&Renderer>, (w, h): (u32, u32)) {
        self.jobs.clear();
        self.message.clear();
        self.thumb = None;
        self.locked = false;
        self.source = gpu
            .and_then(|g| g.pixels().ok())
            .and_then(|v| image::RgbaImage::from_raw(w, h, v))
            .map(|img| {
                let ratio = 540. / w.max(h) as f32;
                image::imageops::thumbnail(
                    &img,
                    ((w as f32 * ratio).round() as u32).max(1),
                    ((h as f32 * ratio).round() as u32).max(1),
                )
            });
        match path().and_then(|p| read(&p)) {
            Ok(items) => self.saved = items,
            Err(err) => {
                self.saved.clear();
                self.locked = true;
                self.message = format!("预设读取失败：{err}");
            }
        }
    }
    fn preview(&mut self, ui: &mut Ui, format: (u32, u32, f32), fit: Fit) {
        let (w, h, _) = format;
        let (area, _) = ui.allocate_exact_size(vec2(278., 150.), e::Sense::hover());
        ui.painter().rect_filled(area, 4., C::from_gray(22));
        let Some(src) = &self.source else {
            ui.painter().text(
                area.center(),
                e::Align2::CENTER_CENTER,
                "当前帧不可用",
                e::FontId::proportional(13.),
                appearance::MUTED,
            );
            return;
        };
        if w == 0 || h == 0 {
            return;
        }
        let scale = (270. / w as f32).min(142. / h as f32);
        let size = vec2(w as f32, h as f32) * scale;
        if !self
            .thumb
            .as_ref()
            .is_some_and(|t| (t.0, t.1, t.2) == (w, h, fit))
        {
            let out = (
                ((size.x * 2.).round() as u32).max(1),
                ((size.y * 2.).round() as u32).max(1),
            );
            if let Ok(data) = media::fit_frame(src.as_raw().clone(), src.dimensions(), out, fit) {
                let img =
                    e::ColorImage::from_rgba_unmultiplied([out.0 as usize, out.1 as usize], &data);
                self.thumb = Some((
                    w,
                    h,
                    fit,
                    ui.ctx()
                        .load_texture("output-frame", img, e::TextureOptions::LINEAR),
                ));
            }
        }
        if let Some((_, _, _, tex)) = &self.thumb {
            ui.painter().image(
                tex.id(),
                Rect::from_center_size(area.center(), size),
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                C::WHITE,
            );
        }
    }
    fn save(&mut self, items: Vec<Saved>) {
        match path().and_then(|p| write(&p, &items)) {
            Ok(()) => {
                self.saved = items;
                self.message.clear();
            }
            Err(err) => self.message = err.to_string(),
        }
    }
    pub(super) fn ui(
        &mut self,
        ui: &mut Ui,
        cfg: &mut Settings,
        format: (u32, u32, f32),
        detected: Option<Encoder>,
        ready: bool,
        ep: usize,
        count: usize,
    ) -> bool {
        ui.strong("画幅预览 · 当前舞台帧");
        self.preview(ui, format, cfg.fit);
        ui.horizontal(|ui| {
            for (v, label) in [
                (Fit::Pad, "等比补黑"),
                (Fit::Crop, "居中裁切"),
                (Fit::Blur, "模糊背景"),
            ] {
                ui.selectable_value(&mut cfg.fit, v, label);
            }
        });
        ui.separator();
        ui.strong("我的预设");
        let mut loaded = false;
        ui.add_enabled_ui(!self.locked, |ui| {
            ui.horizontal(|ui| {
                ui.add(
                    e::TextEdit::singleline(&mut self.name)
                        .desired_width(156.)
                        .char_limit(24)
                        .hint_text("输入预设名称"),
                );
                let name = self.name.trim().to_owned();
                let mut items = self.saved.clone();
                let exists = items.iter().any(|x| x.name == name);
                if ui
                    .add_enabled(
                        !name.is_empty(),
                        e::Button::new(if exists { "更新" } else { "保存" }),
                    )
                    .clicked()
                {
                    items.retain(|x| x.name != name);
                    items.push(Saved {
                        name,
                        settings: *cfg,
                        base: cfg.preset.map(|p| p.id.into()),
                    });
                    self.save(items);
                }
            });
            let mut remove = None;
            for (idx, item) in self.saved.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.small_button("×").on_hover_text("删除预设").clicked() {
                        remove = Some(idx);
                    }
                    if ui.link(&item.name).clicked()
                        && let Ok(c) = item.restore()
                    {
                        *cfg = c;
                        self.name = item.name.clone();
                        loaded = true;
                        ui.ctx().request_repaint();
                    }
                });
            }
            if let Some(i) = remove {
                let mut items = self.saved.clone();
                items.remove(i);
                self.save(items);
            }
        });
        if !self.message.is_empty() {
            ui.colored_label(C::LIGHT_RED, &self.message);
        }
        ui.separator();
        ui.strong(format!("批量导出 · {} 项", self.jobs.len()));
        ui.add_enabled_ui(ready && !loaded, |ui| {
            ui.horizontal(|ui| {
                let settings = Settings { detected, ..*cfg };
                if ui.button("加入本集").clicked() {
                    self.jobs.push(Job { ep, cfg: settings });
                }
                if ui.button("加入全部分集").clicked() {
                    self.jobs
                        .extend((0..count).map(|ep| Job { ep, cfg: settings }));
                }
            });
        });
        if self.jobs.is_empty() {
            ui.weak("可切换预设，将同一集加入多次。");
            return false;
        }
        let mut remove = None;
        for (i, item) in self.jobs.iter().enumerate() {
            ui.horizontal(|ui| {
                if ui.small_button("×").clicked() {
                    remove = Some(i);
                }
                ui.label(format!(
                    "{:02} · 第 {} 集 · {}",
                    i + 1,
                    item.ep + 1,
                    item.cfg.preset.map_or("跟随工程", |p| p.name)
                ))
                .on_hover_text(format!(
                    "{:?} · {:?} · {:?} · {} kbps",
                    item.cfg.fit, item.cfg.quality, item.cfg.speed, item.cfg.audio
                ));
            });
        }
        if let Some(i) = remove {
            self.jobs.remove(i);
        }
        ui.add_enabled(!self.jobs.is_empty(), e::Button::new("选择目录并开始队列…"))
            .clicked()
    }
}
pub(super) fn run(
    jobs: Vec<Job>,
    dir: &Path,
    root: &Path,
    p: &V,
    progress: Arc<AtomicU32>,
    tx: mpsc::Sender<String>,
    current: Arc<AtomicU32>,
) -> String {
    let total = jobs.len();
    let mut errors = vec![];
    for (i, job) in jobs.into_iter().enumerate() {
        let name = format!(
            "{:03}-第{:02}集-{}.{}",
            i + 1,
            job.ep + 1,
            job.cfg.preset.map_or("project", |p| p.id),
            job.cfg.extension()
        );
        let dest = dir.join(&name);
        progress.store(0, Ordering::Relaxed);
        current.store(i as u32, Ordering::Release);
        let _ = tx.send(format!("队列 {}/{} · {name}", i + 1, total));
        if let Err(err) = media::export(
            root,
            p,
            &p["episodes"][job.ep],
            &dest,
            progress.clone(),
            job.cfg,
        ) {
            errors.push(format!("{name}: {err:#}"));
        }
    }
    format!(
        "批量导出 · 成功 {} / {} · {} {}",
        total - errors.len(),
        total,
        dir.display(),
        errors.join("；")
    )
}
#[test]
fn custom_roundtrip() -> Result<()> {
    let file = std::env::temp_dir().join(format!("export-{}.json", crate::editor::uid()));
    let mut cfg = Settings::parse(&["auto".into(), "douyin".into()])?;
    cfg.fit = Fit::Crop;
    cfg.detected = Some(Encoder::Qsv);
    let item = Saved {
        name: "竖屏".into(),
        base: Some("douyin".into()),
        settings: cfg,
    };
    write(&file, &[item])?;
    let loaded = read(&file)?[0].restore()?;
    assert_eq!(loaded.fit, Fit::Crop);
    assert_eq!(loaded.preset.unwrap().id, "douyin");
    assert!(loaded.detected.is_none());
    write(&file, &[])?;
    assert!(read(&file)?.is_empty());
    fs::remove_file(file)?;
    Ok(())
}
#[test]
fn queue_continues_after_existing_file() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("batch-{}", crate::editor::uid()));
    fs::create_dir(&dir)?;
    let existing = dir.join("001-第01集-project.mp4");
    fs::write(&existing, b"keep")?;
    let (tx, rx) = mpsc::channel();
    let jobs = (0..2)
        .map(|ep| Job {
            ep,
            cfg: Settings::default(),
        })
        .collect();
    let report = run(
        jobs,
        &dir,
        &dir,
        &json!({"episodes":[{},{}]}),
        Default::default(),
        tx,
        Default::default(),
    );
    assert_eq!(rx.try_iter().count(), 2);
    assert!(report.contains("没有场景"));
    assert_eq!(fs::read(&existing)?, b"keep");
    fs::remove_file(existing)?;
    fs::remove_dir(dir)?;
    Ok(())
}
#[test]
fn mixed_container_queue() -> Result<()> {
    let Some(path) = std::env::var_os("AA_TEST_EXPORT_PROJECT") else {
        return Ok(());
    };
    let doc = Document::open(Path::new(&path))?;
    let dir = std::env::current_dir()?
        .join("../../target")
        .join(format!("mixed-{}", crate::editor::uid()));
    fs::create_dir(&dir)?;
    let (tx, _rx) = mpsc::channel();
    let mut jobs = vec![];
    for (id, fit) in [
        ("prores422hq", Fit::Pad),
        ("h265_10bit", Fit::Pad),
        ("weibo", Fit::Blur),
        ("weibo", Fit::Crop),
    ] {
        let mut cfg = Settings::parse(&["cpu".into(), id.into()])?;
        cfg.fit = fit;
        jobs.push(Job { ep: 0, cfg });
    }
    let report = run(
        jobs,
        &dir,
        doc.root(),
        &doc.p,
        Default::default(),
        tx,
        Default::default(),
    );
    println!("{report}");
    assert!(report.contains("成功 4 / 4"));
    Ok(())
}
