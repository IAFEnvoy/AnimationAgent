mod timeline;
use self::timeline::{Kind, Timeline};
use super::*;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
};

#[derive(Default)]
pub(super) struct Center {
    pub open: bool,
    checked: bool,
    saved_limit: Option<usize>,
    timeline: Timeline,
    rows: Vec<Row>,
    pending: Option<(PathBuf, PathBuf, Instant)>,
    message: String,
    pub fault: Option<String>,
}
struct Row {
    file: PathBuf,
    source: Option<PathBuf>,
    kind: Kind,
    title: String,
    stamp: std::time::Duration,
}
/// Call immediately before external writes, even for a clean editor. Do not
/// debounce these boundaries or substitute the unsaved in-memory document.
pub(super) fn before_agent(doc: &Document, label: &str) -> Result<()> {
    record_disk(&directory()?, doc, label.trim()).context("写入前工程快照失败")
}

pub(super) fn before_takeover(doc: &Document) -> Result<()> {
    ensure!(!doc.import_only, "只读工程不能接管");
    takeover_snapshot(&directory()?, doc)
}
fn takeover_snapshot(dir: &Path, doc: &Document) -> Result<()> {
    ensure!(
        doc.path.is_absolute() && doc.p["episodes"].is_array(),
        "请先打开有效工程"
    );
    let file = persist(dir, None, &doc.path, &doc.p, Kind::Takeover, "")?;
    let (source, data) = read_snapshot(&file)?;
    ensure!(source == doc.path && data == doc.p, "接管前快照复核失败");
    timeline::trim(&file, &doc.path, Kind::Takeover)
}
#[test]
fn takeover_snapshot_keeps_unsaved_state_and_fails_closed() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("sample.aaproj");
    std::fs::write(&path, include_bytes!("../../../../examples/stage.aaproj"))?;
    let mut doc = Document::open(&path)?;
    doc.p["name"] = json!("未保存");
    assert!(takeover_snapshot(&path, &doc).is_err());
    let dir = temp.path().join("snapshots");
    takeover_snapshot(&dir, &doc)?;
    let rows = scan(&dir)?;
    assert!(rows.len() == 1 && rows[0].kind == Kind::Takeover);
    assert_eq!(read_snapshot(&rows[0].file)?.1, doc.p);
    assert_ne!(crate::editor::load(&path)?["name"], doc.p["name"]);
    Ok(())
}

fn record_disk(dir: &Path, doc: &Document, label: &str) -> Result<()> {
    ensure!(doc.path.is_absolute(), "请先打开工程");
    let disk = crate::editor::load(&doc.path)?;
    timeline::record(dir, &doc.path, &disk, Kind::Before, label)
}

fn directory() -> Result<PathBuf> {
    Ok(PathBuf::from(
        std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("HOME"))
            .context("找不到本地用户目录")?,
    )
    .join("AnimationAgent/recovery-v1"))
}
fn scan(dir: &Path) -> Result<Vec<Row>> {
    if !dir.try_exists()? {
        return Ok(vec![]);
    }
    let mut rows = vec![];
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let file = entry.path();
        let Some(kind) = Kind::parse(&file) else {
            continue;
        };
        if !entry.file_type()?.is_file() {
            continue;
        }
        let (source, title) = fs::File::open(&file)
            .ok()
            .and_then(|f| BufReader::new(f).lines().next()?.ok())
            .and_then(|line| decode_header(line.as_bytes(), kind).ok())
            .map(|(p, t)| (Some(p), t))
            .unwrap_or_default();
        let stamp = entry
            .metadata()?
            .modified()?
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        rows.push(Row {
            file,
            source,
            kind,
            title,
            stamp,
        });
    }
    rows.sort_by(|a, b| {
        (b.kind == Kind::Pending, b.stamp, &b.file).cmp(&(
            a.kind == Kind::Pending,
            a.stamp,
            &a.file,
        ))
    });
    Ok(rows)
}
fn checksum(header: &[u8], data: &[u8]) -> String {
    format!(
        "{:x}",
        Sha256::new()
            .chain_update(header)
            .chain_update(b"\n")
            .chain_update(data)
            .finalize()
    )
}
fn write_snapshot(dir: &Path, previous: Option<&Path>, source: &Path, data: &V) -> Result<PathBuf> {
    persist(dir, previous, source, data, Kind::Pending, "")
}
fn decode_header(bytes: &[u8], kind: Kind) -> Result<(PathBuf, String)> {
    if kind == Kind::Manual || (kind == Kind::Before && bytes.first() == Some(&b'[')) {
        Ok(serde_json::from_slice(bytes)?)
    } else {
        Ok((serde_json::from_slice(bytes)?, String::new()))
    }
}
fn persist(
    dir: &Path,
    previous: Option<&Path>,
    source: &Path,
    data: &V,
    kind: Kind,
    title: &str,
) -> Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    let header = if kind == Kind::Manual || (kind == Kind::Before && !title.is_empty()) {
        serde_json::to_vec(&(source, title))?
    } else {
        serde_json::to_vec(source)?
    };
    tmp.write_all(&header)?;
    tmp.write_all(b"\n")?;
    let bytes = serde_json::to_vec(data)?;
    writeln!(tmp, "{}", checksum(&header, &bytes))?;
    tmp.write_all(&bytes)?;
    tmp.as_file().sync_all()?;
    let path = previous
        .map(Path::to_owned)
        .unwrap_or_else(|| dir.join(format!("{}-{}.{}", now(), uid(), kind.extension())));
    if previous.is_some() {
        tmp.persist(&path)?;
    } else {
        tmp.persist_noclobber(&path)?;
    }
    Ok(path)
}
fn read_snapshot(file: &Path) -> Result<(PathBuf, V)> {
    ensure!(fs::symlink_metadata(file)?.is_file(), "快照不是普通文件");
    let bytes = fs::read(file)?;
    let mut parts = bytes.splitn(3, |b| *b == b'\n');
    let header = parts.next().context("缺少工程路径")?;
    let (source, _) = decode_header(header, Kind::parse(file).context("未知快照类型")?)?;
    let digest = parts.next().context("缺少校验码")?;
    let data = parts.next().context("缺少工程数据")?;
    ensure!(digest == checksum(header, data).as_bytes(), "快照校验失败");
    ensure!(source.is_absolute(), "无效工程路径");
    Ok((source, serde_json::from_slice(data)?))
}
fn restore(file: &Path) -> Result<PathBuf> {
    let (source, mut data) = read_snapshot(file)?;
    let root = source.parent().context("缺少工程目录")?;
    let dest = root.join(format!("recovered-{}.aaproj", uid()));
    ensure!(data["episodes"].is_array(), "缺少分集");
    sync_legacy(&mut data)?;
    crate::package::write(&dest, &data, Some(root), false)?;
    Ok(dest)
}
fn finish(file: &Path, source: &Path, limit: usize) -> Result<()> {
    ensure!((1..=50).contains(&limit), "无效的归档保留数");
    let saved = file.with_extension("saved");
    ensure!(!saved.try_exists()?, "归档已存在");
    fs::rename(file, &saved)?;
    // Always retain the newly archived file, even when its timestamp predates other versions.
    for row in scan(saved.parent().context("缺少快照目录")?)?
        .into_iter()
        .filter(|row| {
            row.kind == Kind::Saved && row.source.as_deref() == Some(source) && row.file != saved
        })
        .skip(limit - 1)
    {
        fs::remove_file(row.file)?;
    }
    Ok(())
}
impl Center {
    pub(super) fn set_saved_limit(&mut self, limit: usize) {
        self.saved_limit = Some(limit.clamp(1, 50));
    }
    fn saved_limit(&self) -> usize {
        self.saved_limit.unwrap_or_else(|| Kind::Saved.limit())
    }
    pub fn checkpoint(&mut self, doc: &Document, force: bool) -> Result<()> {
        if doc.path.as_os_str().is_empty() || !doc.dirty() {
            return Ok(());
        }
        let old = self
            .pending
            .as_ref()
            .filter(|(path, _, _)| path == &doc.path);
        if !force && old.is_some_and(|(_, _, t)| t.elapsed() < Duration::from_secs(5)) {
            return Ok(());
        }
        let file = write_snapshot(
            &directory()?,
            old.map(|(_, file, _)| file.as_path()),
            &doc.path,
            &doc.p,
        )?;
        self.pending = Some((doc.path.clone(), file, Instant::now()));
        Ok(())
    }
    pub fn saved(&mut self) -> Result<()> {
        if let Some((source, file, _)) = self.pending.take() {
            finish(&file, &source, self.saved_limit())?;
            if self.open {
                self.refresh();
            }
        }
        Ok(())
    }
    pub fn present(&mut self) {
        self.timeline.replace = false;
        self.timeline.confirm = None;
        self.timeline.only_current = false;
        self.open = true;
        self.message.clear();
        self.refresh();
    }
    fn refresh(&mut self) {
        self.timeline.replace = false;
        self.timeline.confirm = None;
        match directory().and_then(|path| scan(&path)) {
            Ok(rows) => self.rows = rows,
            Err(e) => self.message = format!("读取失败：{e:#}"),
        }
    }
    pub fn show(&mut self, ctx: &e::Context) {
        if !self.checked {
            self.checked = true;
            self.refresh();
            self.open |= self.rows.iter().any(|r| r.kind == Kind::Pending);
        }
        if !self.open {
            return;
        }
        let mut open = true;
        let mut discard = None;
        e::Window::new("版本时间线与崩溃恢复中心")
            .open(&mut open)
            .default_width(580.)
            .show(ctx, |ui| self.contents(ui, &mut discard));
        if let Some(file) = discard {
            if let Err(e) = read_snapshot(&file)
                .and_then(|(source, _)| finish(&file, &source, self.saved_limit()))
            {
                self.message = format!("归档失败：{e}");
            }
            self.refresh();
        }
        self.open = open;
    }
    fn contents(&mut self, ui: &mut Ui, discard: &mut Option<PathBuf>) {
        let ctx = ui.ctx().clone();
        ui.weak(format!("每工程保留保存前 20 份（首次及每隔至少 3 分钟）、保存时 {} 份、手动 10 份，各自淘汰最旧版本。待恢复不自动清理，可能来自其他窗口。仅含工程数据，需保留原素材。恢复只在原目录新建副本。",self.saved_limit()));
        if self.fault.is_none() && self.timeline.current.is_absolute() {
            let full = self
                .rows
                .iter()
                .filter(|r| {
                    r.kind == Kind::Manual && r.source.as_ref() == Some(&self.timeline.current)
                })
                .count()
                >= Kind::Manual.limit();
            ui.label(format!("当前：{}", self.timeline.current.display()));
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    e::TextEdit::singleline(&mut self.timeline.title)
                        .char_limit(48)
                        .hint_text("快照说明（可选）"),
                );
                if full && !self.timeline.replace {
                    if ui.button("手动快照已满…").clicked() {
                        self.timeline.replace = true;
                    }
                } else if ui
                    .button(if full {
                        "确认新建并淘汰最旧手动快照"
                    } else {
                        "创建手动快照"
                    })
                    .clicked()
                {
                    self.timeline.request = Some(self.timeline.current.clone());
                    ctx.request_repaint();
                }
                if self.timeline.replace && ui.button("取消").clicked() {
                    self.timeline.replace = false;
                }
                ui.checkbox(&mut self.timeline.only_current, "仅当前工程");
            });
        }
        if ui.button("刷新列表").clicked() {
            self.message.clear();
            self.refresh();
        }
        if !self.message.is_empty() {
            ui.label(&self.message);
            if ui.button("复制结果").clicked() {
                ctx.copy_text(self.message.clone());
            }
        }
        let mut visible = self
            .rows
            .iter()
            .filter(|row| {
                self.fault.is_some()
                    || !self.timeline.only_current
                    || row.source.as_ref() == Some(&self.timeline.current)
            })
            .peekable();
        if visible.peek().is_none() {
            ui.weak("暂无恢复点");
        }
        e::ScrollArea::vertical().max_height(380.).show(ui, |ui| {
            for row in visible {
                ui.push_id(&row.file, |ui| {
                    ui.separator();
                    ui.label(
                        row.source
                            .as_ref()
                            .unwrap_or(&row.file)
                            .display()
                            .to_string(),
                    );
                    if !row.title.is_empty() {
                        ui.strong(&row.title);
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label(format!(
                            "{} · {}",
                            row.kind.label(),
                            timeline::timestamp(row.stamp)
                        ));
                        if ui.button("校验快照").clicked() {
                            self.message = match read_snapshot(&row.file) {
                                Ok((source, v)) => format!(
                                    "摘要校验通过 · {} 集 · {}",
                                    arr(&v, "episodes").len(),
                                    if source.exists() {
                                        "原工程存在"
                                    } else {
                                        "原工程缺失，请核对素材"
                                    }
                                ),
                                Err(e) => format!("无法恢复：{e:#}"),
                            };
                        }
                        if ui.button("生成恢复副本").clicked() {
                            self.message = match restore(&row.file) {
                                Ok(p) => format!("请用文件菜单打开：{}", p.display()),
                                Err(e) => format!("恢复失败：{e:#}"),
                            };
                        }
                        if row.kind == Kind::Pending
                            && self
                                .pending
                                .as_ref()
                                .is_none_or(|(_, file, _)| file != &row.file)
                        {
                            if self.timeline.confirm.as_ref() == Some(&row.file) {
                                if ui.button("确认归档到最近 5 份").clicked() {
                                    *discard = Some(row.file.clone());
                                }
                                if ui.button("取消").clicked() {
                                    self.timeline.confirm = None;
                                }
                            } else if ui.button("标为已处理").clicked() {
                                self.timeline.confirm = Some(row.file.clone());
                            }
                        }
                    });
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn atomic_refresh_and_corruption_detection() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let src = dir.path().canonicalize()?.join("测试.aaproj");
        let f = write_snapshot(dir.path(), None, &src, &json!(1))?;
        write_snapshot(dir.path(), Some(&f), &src, &json!(2))?;
        assert_eq!(read_snapshot(&f)?, (src, json!(2)));
        assert_eq!(scan(dir.path())?.len(), 1);
        fs::OpenOptions::new()
            .append(true)
            .open(&f)?
            .write_all(b"3")?;
        assert!(read_snapshot(&f).is_err());
        Ok(())
    }
    #[test]
    fn restore_writes_a_separate_project() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("original.aaproj");
        create(&path)?;
        let original = fs::read(&path)?;
        let mut doc = Document::open(&path)?;
        doc.p["meta"]["name"] = json!("未保存的修改");
        let snapshot = write_snapshot(dir.path(), None, &path, &doc.p)?;
        let copy = restore(&snapshot)?;
        assert_ne!(path, copy);
        assert_eq!(fs::read(path)?, original);
        assert_eq!(Document::open(&copy)?.p["meta"]["name"], "未保存的修改");
        Ok(())
    }
    #[test]
    fn retention_preserves_pending_and_other_projects() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        let pending = write_snapshot(dir.path(), None, &a, &json!(0))?;
        finish(&write_snapshot(dir.path(), None, &b, &json!(1))?, &b, 5)?;
        for i in 0..7 {
            finish(&write_snapshot(dir.path(), None, &a, &json!(i))?, &a, 5)?;
        }
        let rows = scan(dir.path())?;
        assert_eq!(rows.len(), 7);
        assert_eq!(rows[0].file, pending);
        for limit in [10, 3, 1] {
            for i in 0..12 {
                finish(&write_snapshot(dir.path(), None, &a, &json!(i))?, &a, limit)?;
            }
            let versions = scan(dir.path())?;
            assert_eq!(versions.len(), limit + 2);
            assert_eq!(versions[0].file, pending);
            assert!(versions.iter().any(|r| r.source.as_ref() == Some(&b)));
        }
        assert!(rows.iter().any(|r| r.source.as_ref() == Some(&b)));
        Ok(())
    }
}
impl Studio {
    pub(super) fn checkpoint(&mut self, force: bool) {
        if !self.smoke
            && let Err(e) = self.recovery.checkpoint(&self.doc, force)
        {
            self.notices.error(&format!("创建恢复点失败：{e:#}"));
        }
    }
    pub(super) fn save_with_recovery(&mut self) -> Result<()> {
        if !self.smoke
            && let Err(e) = self.recovery.before_save(&self.doc)
        {
            self.notices.error(&format!("保存前版本创建失败：{e:#}"));
        }
        let archive = !self.smoke
            && self.doc.dirty()
            && self.doc.path.is_absolute()
            && match self.recovery.checkpoint(&self.doc, true) {
                Ok(()) => true,
                Err(e) => {
                    self.notices.error(&format!("创建恢复点失败：{e:#}"));
                    false
                }
            };
        self.doc
            .save()
            .context("工程保存失败，请检查文件权限或在恢复中心生成副本")?;
        if archive && let Err(e) = self.recovery.saved() {
            self.notices.error(&format!("归档恢复点失败：{e:#}"));
        }
        Ok(())
    }
    pub(super) fn guarded_work(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) -> Result<()> {
        if self.smoke {
            return self.work(ui, frame);
        }
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.recovery.handle_manual(&self.doc);
            self.work(ui, frame)
        })) {
            Ok(result) => result,
            Err(payload) => {
                let reason = payload
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| payload.downcast_ref::<&str>().copied())
                    .unwrap_or("未知 panic");
                let mut error = format!("{}\n{reason}", self.doc.path.display());
                // Keep the last pre-fault snapshot intact, even if the new state is incomplete.
                self.recovery.pending = None;
                if let Err(e) = self.recovery.checkpoint(&self.doc, true) {
                    error.push_str(&format!("\n恢复点创建失败：{e:#}"));
                }
                self.recovery.present();
                self.recovery.fault = Some(error.clone());
                anyhow::bail!("{error}")
            }
        }
    }
}
