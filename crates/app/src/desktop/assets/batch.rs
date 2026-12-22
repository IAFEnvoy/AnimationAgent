use super::*;
use std::{
    fs,
    sync::{Mutex, atomic::AtomicBool},
};

pub(super) const BLENDS: &[(&str, &str)] = &[("normal", "正常"), ("multiply", "正片叠底")];
const AUDIO_EXTS: &[&str] = &["mp3", "wav", "flac", "ogg", "m4a", "aac"];
const AUDIO_KINDS: &[(&str, &str)] = &[("sfx", "音效"), ("bgm", "配乐")];
const LIMIT: usize = 4096;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Prop,
    Background,
    Expression,
    Audio,
}

#[derive(Clone)]
pub(super) struct Row {
    pub(super) files: Vec<PathBuf>,
    pub(super) meta: V,
    checked: bool,
    error: Option<String>,
}

impl Row {
    fn new(name: String, files: Vec<PathBuf>) -> Self {
        Self {
            files,
            meta: json!({"name":name,"type":"sfx"}),
            checked: true,
            error: None,
        }
    }
}

fn name(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
pub(in crate::desktop) fn audio(path: &Path) -> bool {
    AUDIO_EXTS.contains(&pictures::extension(path).as_str())
}

fn directory_entries(dir: &Path) -> Result<Vec<(PathBuf, fs::FileType)>> {
    let mut found = fs::read_dir(dir)?
        .map(|entry| {
            let entry = entry?;
            Ok((entry.path(), entry.file_type()?))
        })
        .collect::<Result<Vec<_>>>()?;
    found.sort_by(|(a, _), (b, _)| a.file_name().cmp(&b.file_name()));
    Ok(found)
}

pub(super) fn scan(dir: &Path, kind: Kind) -> Result<Vec<Row>> {
    let mut count = 0;
    let mut rows = vec![];
    for (path, ty) in directory_entries(dir)? {
        if ty.is_file()
            && if kind == Kind::Audio {
                audio(&path)
            } else {
                pictures::is_image(&path)
            }
        {
            count += 1;
            rows.push(Row::new(name(&path), vec![path]));
        } else if ty.is_dir() {
            let files = directory_entries(&path)?
                .into_iter()
                .filter(|(file, t)| {
                    t.is_file()
                        && if kind == Kind::Audio {
                            audio(file)
                        } else {
                            pictures::is_image(file)
                        }
                })
                .map(|(file, _)| file)
                .collect::<Vec<_>>();
            count += files.len();
            if kind == Kind::Audio {
                rows.extend(files.into_iter().map(|f| Row::new(name(&f), vec![f])));
            } else if !files.is_empty() {
                rows.push(Row::new(
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    files,
                ));
            }
        }
        ensure!(
            count <= LIMIT,
            "目录中支持的文件超过 {LIMIT} 个，请分批导入"
        );
    }
    ensure!(!rows.is_empty(), "目录和一级子目录中没有支持的素材");
    Ok(rows)
}

pub(super) fn duration_ms(path: &Path) -> Result<f64> {
    let mut counts = std::collections::BTreeMap::<u32, usize>::new();
    crate::media::stream_decode(path, &mut |samples, rate| {
        ensure!(rate > 0, "无效的音频采样率");
        *counts.entry(rate).or_default() += samples.len() / 2;
        Ok(())
    })?;
    let seconds: f64 = counts
        .into_iter()
        .map(|(rate, count)| count as f64 / f64::from(rate))
        .sum();
    ensure!(seconds > 0. && seconds.is_finite(), "无音频时长");
    Ok(seconds * 1000.)
}

pub(super) fn audio_type(duration_ms: f64) -> &'static str {
    if duration_ms > 20_000. { "bgm" } else { "sfx" }
}

#[derive(Clone)]
struct Draft {
    kind: Kind,
    rows: Vec<Row>,
    common: V,
    default_frame: usize,
    probe: Option<Probe>,
}

type ProbeResult = Vec<(usize, std::result::Result<f64, String>)>;
type Probe = Arc<Mutex<Option<ProbeResult>>>;

impl Draft {
    fn new(kind: Kind, rows: Vec<Row>, ctx: &e::Context) -> Self {
        let probe: Option<Probe> = if kind == Kind::Audio {
            let paths = rows.iter().map(|r| r.files[0].clone()).collect::<Vec<_>>();
            let ctx = ctx.clone();
            let state: Probe = Arc::default();
            let worker = Arc::downgrade(&state);
            std::thread::spawn(move || {
                let mut results = vec![];
                for (i, path) in paths.iter().enumerate() {
                    if worker.strong_count() == 0 {
                        return;
                    }
                    results.push((i, duration_ms(path).map_err(|e| e.to_string())));
                }
                if let Some(state) = worker.upgrade() {
                    *state.lock().unwrap() = Some(results);
                    ctx.request_repaint();
                }
            });
            Some(state)
        } else {
            None
        };
        Self {
            kind,
            rows,
            common: json!({"gender":"other","blendMode":"normal","tags":[]}),
            default_frame: 1,
            probe,
        }
    }

    fn poll(&mut self) {
        let result = self.probe.as_ref().and_then(|p| p.lock().unwrap().take());
        if let Some(results) = result {
            self.probe = None;
            for (i, result) in results {
                match result {
                    Ok(ms) => {
                        self.rows[i].meta["durationMs"] = json!(ms);
                        self.rows[i].meta["type"] = json!(audio_type(ms));
                    }
                    Err(e) => self.rows[i].error = Some(format!("时长无法识别，可手动分类：{e}")),
                }
            }
        }
    }
}

pub(super) fn import_row(
    doc: &mut Document,
    kind: Kind,
    row: &Row,
    common: &V,
    frame: usize,
) -> Result<()> {
    ensure!(!row.files.is_empty(), "没有可导入的文件");
    let project = doc.asset_path();
    let id = uid();
    let mut item = json!({"id":id,"name":row.meta["name"],"createdAt":now(),"tags":common["tags"]});
    if kind == Kind::Audio {
        let f = &row.files[0];
        let field = if row.meta["type"] == "bgm" {
            "musics"
        } else {
            "sounds"
        };
        item["url"] = json!(crate::media::write_asset(
            &project,
            &fs::read(f)?,
            &pictures::extension(f)
        )?);
        item["type"] = row.meta["type"].clone();
        if row.meta["durationMs"].is_number() {
            item["durationMs"] = row.meta["durationMs"].clone();
        }
        push(&mut doc.p["assets"], field, item);
        return Ok(());
    }
    let mut frames = Vec::with_capacity(row.files.len());
    let default = frame.saturating_sub(1).min(row.files.len() - 1);
    let mut urls = Vec::new();
    let staged = (|| -> Result<()> {
        for (i, file) in row.files.iter().enumerate() {
            let (url, size) = pictures::store_image(&project, file)
                .with_context(|| file.display().to_string())?;
            if i == default {
                item["aaSize"] = json!(size);
            }
            urls.push(url.clone());
            frames.push(json!({"id":uid(),"url":url}));
        }
        Ok(())
    })();
    if let Err(e) = staged {
        for url in urls {
            let _ = fs::remove_file(doc.root().join(url));
        }
        return Err(e);
    }
    let url = st(&frames[default], "url").to_owned();
    let sequence = frames.len() > 1;
    let expression = kind == Kind::Expression;
    if sequence {
        pictures::set_still(&mut item, expression, Some(default), &url);
    }
    if expression {
        item["gender"] = common["gender"].clone();
        item["blendMode"] = common["blendMode"].clone();
        item["defaultFrame"] = frames[default].clone();
        item["speakingFrames"] = if sequence { json!(frames) } else { json!([]) };
        item["speakingFps"] = json!(12);
        item["speakingLoop"] = json!(true);
        item["anchor"] = json!({"x":0.5,"y":0.5});
        doc.p["expressions"][&id] = item;
    } else {
        item["url"] = json!(url);
        item["type"] = json!(if sequence { "animation" } else { "static" });
        item["frames"] = if sequence { json!(frames) } else { json!([]) };
        item["fps"] = json!(25);
        item["loop"] = json!(true);
        push(
            &mut doc.p["assets"],
            if kind == Kind::Prop {
                "props"
            } else {
                "backgrounds"
            },
            item,
        );
    }
    Ok(())
}

pub(super) fn controls(ui: &mut Ui, scope: e::Id, source: usize, status: &mut String) {
    let id = scope.with("import-draft");
    let mut draft = None;
    ui.horizontal_wrapped(|ui| {
        for (label, kind) in [
            (
                "从目录导入图像",
                [Kind::Prop, Kind::Background, Kind::Expression][source.min(2)],
            ),
            ("从目录导入音频", Kind::Audio),
        ] {
            if ui.button(label).clicked()
                && let Some(path) = rfd::FileDialog::new().pick_folder()
            {
                match scan(&path, kind) {
                    Ok(rows) => draft = Some(Draft::new(kind, rows, ui.ctx())),
                    Err(e) => *status = e.to_string(),
                }
            }
        }
        if ui.button("选择音频并分类").clicked()
            && let Some(files) = rfd::FileDialog::new()
                .add_filter("音频", AUDIO_EXTS)
                .pick_files()
        {
            match audio_draft(files, ui.ctx()) {
                Ok(audio) => draft = Some(audio),
                Err(err) => *status = err.to_string(),
            }
        }
    });
    if let Some(draft) = draft {
        ui.data_mut(|d| d.insert_temp(id, draft));
        ui.close();
    }
}
pub(in crate::desktop) fn dropped(ui: &Ui, scope: e::Id, files: Vec<PathBuf>) -> Result<()> {
    let id = scope.with("import-draft");
    ensure!(
        ui.data(|d| d.get_temp::<Draft>(id)).is_none(),
        "请先完成当前批量导入"
    );
    let draft = audio_draft(files, ui.ctx())?;
    ui.data_mut(|d| d.insert_temp(id, draft));
    Ok(())
}

fn audio_draft(mut files: Vec<PathBuf>, ctx: &e::Context) -> Result<Draft> {
    files.sort();
    files.dedup();
    files.retain(|p| audio(p));
    ensure!(
        !files.is_empty() && files.len() <= LIMIT,
        "请选择 1–{LIMIT} 个支持的音频文件"
    );
    Ok(Draft::new(
        Kind::Audio,
        files
            .into_iter()
            .map(|p| Row::new(name(&p), vec![p]))
            .collect(),
        ctx,
    ))
}

pub(in crate::desktop) fn preview(
    ui: &mut Ui,
    scope: e::Id,
    doc: &mut Document,
    status: &mut String,
) {
    let id = scope.with("import-draft");
    let draft = ui.data(|d| d.get_temp::<Draft>(id));
    let Some(mut draft) = draft else {
        return;
    };
    draft.poll();
    let recommendations = parse_tags(
        FIELDS
            .iter()
            .flat_map(|(field, _, _)| entries(&doc.p, field))
            .flat_map(|v| arr(v, "tags").iter().filter_map(V::as_str)),
    );
    let mut open = true;
    let mut close = false;
    e::Window::new("批量导入预览")
        .id(id)
        .open(&mut open)
        .default_width(540.)
        .show(ui.ctx(), |ui| {
            ui.weak("仅导入勾选的素材到工程库，不放入场景。子目录按文件名顺序读取，不递归。");
            tag_ui(ui, &mut draft.common, &recommendations);
            if draft.kind == Kind::Expression {
                inspector::choice(ui, &mut draft.common, "gender", "统一性别", GENDERS);
                inspector::choice(ui, &mut draft.common, "blendMode", "统一混合", BLENDS);
                let max = draft.rows.iter().map(|r| r.files.len()).max().unwrap_or(1);
                ui.add(
                    e::DragValue::new(&mut draft.default_frame)
                        .range(1..=max)
                        .prefix("统一默认帧 #"),
                );
                ui.weak("短序列使用最后一帧作为上限。");
            }
            let pending = draft.probe.is_some();
            if pending {
                ui.label("正在识别时长…");
            }
            ui.horizontal(|ui| {
                if ui.small_button("全选").clicked() {
                    for row in &mut draft.rows {
                        row.checked = true;
                    }
                }
                if ui.small_button("反选").clicked() {
                    for row in &mut draft.rows {
                        row.checked = !row.checked;
                    }
                }
            });
            e::ScrollArea::vertical().max_height(350.).show(ui, |ui| {
                for (i, row) in draft.rows.iter_mut().enumerate() {
                    ui.push_id(i, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.checkbox(&mut row.checked, "");
                            inspector::text(ui, &mut row.meta, "name", "名称", false);
                            if draft.kind == Kind::Audio {
                                if let Some(ms) = row.meta["durationMs"].as_f64() {
                                    ui.label(format!("{:.2} 秒", ms / 1000.));
                                }
                                if !pending {
                                    inspector::choice(
                                        ui,
                                        &mut row.meta,
                                        "type",
                                        "分类",
                                        AUDIO_KINDS,
                                    );
                                }
                            } else {
                                let idx = if draft.kind == Kind::Expression {
                                    draft.default_frame - 1
                                } else {
                                    0
                                };
                                pictures::file_thumbnail(
                                    ui,
                                    &row.files[idx.min(row.files.len() - 1)],
                                    72.,
                                );
                                ui.label(format!("{} 帧", row.files.len()));
                            }
                        });
                        if let Some(err) = &row.error {
                            ui.weak(err);
                        }
                    });
                }
            });
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        !pending && draft.rows.iter().any(|row| row.checked),
                        e::Button::new("确认导入"),
                    )
                    .clicked()
                {
                    let mut imported = 0;
                    let mut failed = 0;
                    draft.rows.retain_mut(|row| {
                        if !row.checked {
                            return true;
                        }
                        match import_row(doc, draft.kind, row, &draft.common, draft.default_frame) {
                            Ok(()) => {
                                imported += 1;
                                false
                            }
                            Err(e) => {
                                failed += 1;
                                row.error = Some(format!("导入失败：{e:#}"));
                                true
                            }
                        }
                    });
                    *status = format!("已导入 {imported} 项，失败 {failed} 项");
                    close = failed == 0;
                }
                close |= ui.button("取消").clicked();
            });
        });
    ui.data_mut(|d| {
        if open && !close {
            d.insert_temp(id, draft);
        } else {
            d.remove::<Draft>(id);
        }
    });
}

#[derive(Clone, Default)]
struct Audition {
    cancel: Arc<AtomicBool>,
    result: Arc<Mutex<Option<std::result::Result<f64, String>>>>,
}

fn audition_id(project: &Path) -> e::Id {
    e::Id::unique(("asset-audition", project))
}

pub(super) fn audio_editor(ui: &mut Ui, project: &Path, root: &Path, item: &mut V) {
    inspector::text(ui, item, "description", "备注", true);
    let file = crate::render::resolve(root, st(item, "url"));
    if let Some(ms) = item["durationMs"].as_f64() {
        ui.label(format!("时长 {:.2} 秒", ms / 1000.));
    }
    ui.weak(st(item, "url"));
    let id = audition_id(project);
    ui.horizontal_wrapped(|ui| {
        if ui.button("读取时长").clicked() {
            match file.as_ref().map_err(|e| anyhow::anyhow!("{e}")).and_then(|p| duration_ms(p)) {
                Ok(ms) => item["durationMs"] = json!(ms),
                Err(e) => { ui.data_mut(|d| { d.insert_temp(id.with("feedback"), e.to_string()); }); }
            }
        }
        if ui.button("试听").clicked() {
            if let Some(old) = ui.data(|d| d.get_temp::<Audition>(id)) { old.cancel.store(true, Ordering::Relaxed); }
            let play = Audition::default();
            let worker = play.clone();
            let root = root.to_owned();
            let item = item.clone();
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let result = (|| -> Result<f64> {
                    let ms = duration_ms(&file?)?;
                    if worker.cancel.load(Ordering::Relaxed) { return Ok(ms); }
                    let p = json!({"assets":{"sounds":[item]}});
                    let scene = json!({"setup":{"objects":[{"id":"asset-preview","type":"audio","refId":item["id"],"playbackState":"play"}]},"script":[{"type":"action","duration":ms}]});
                    let mix = Mix::episode(&root, &p, &json!({"scenes":[scene]}))?;
                    if worker.cancel.load(Ordering::Relaxed) { return Ok(ms); }
                    let _stream = mix.play(0., 1., Arc::new(AtomicU32::new(1.0_f32.to_bits())), None)?;
                    let start = Instant::now();
                    while !worker.cancel.load(Ordering::Relaxed) && start.elapsed().as_secs_f64() * 1000. < ms {
                        std::thread::sleep(Duration::from_millis(30));
                    }
                    Ok(ms)
                })();
                *worker.result.lock().unwrap() = Some(result.map_err(|e| e.to_string()));
                ctx.request_repaint();
            });
            ui.data_mut(|d| { d.insert_temp(id, play); d.insert_temp(id.with("feedback"), "正在试听…".to_owned()); });
        }
        if ui.button("停止试听").clicked() {
            ui.data_mut(|d| {
                if let Some(old) = d.remove_temp::<Audition>(id) { old.cancel.store(true, Ordering::Relaxed); }
                d.insert_temp(id.with("feedback"), "已停止试听".to_owned());
            });
        }
    });
    if let Some(feedback) = ui.data(|d| d.get_temp::<String>(id.with("feedback"))) {
        ui.weak(feedback);
    }
}

pub(super) fn poll_audio(ui: &mut Ui, project: &Path, status: &mut String) {
    let id = audition_id(project);
    let current = ui.data(|d| d.get_temp::<Audition>(id));
    if let Some(result) = current.and_then(|clip| clip.result.lock().unwrap().take()) {
        let feedback = match result {
            Ok(ms) => format!("试听结束（{:.2} 秒）", ms / 1000.),
            Err(e) => format!("试听失败：{e}"),
        };
        *status = feedback.clone();
        ui.data_mut(|d| {
            d.remove::<Audition>(id);
            d.insert_temp(id.with("feedback"), feedback);
        });
    }
}

#[test]
fn dropped_audio_and_picker_share_the_same_draft() -> Result<()> {
    let path = PathBuf::from("cue.MP3");
    let ctx = e::Context::default();
    let draft = audio_draft(vec![path.clone(), path.clone(), PathBuf::from("skip.jpg")], &ctx)?;
    assert!(draft.kind == Kind::Audio);
    assert_eq!(draft.rows.len(), 1);
    assert_eq!(draft.rows[0].files, vec![path]);
    assert!(audio_draft(vec![], &ctx).is_err());
    Ok(())
}
