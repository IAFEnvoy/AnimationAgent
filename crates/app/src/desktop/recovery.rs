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
    rows: Vec<Row>,
    pending: Option<(PathBuf, PathBuf, Instant)>,
    message: String,
    pub fault: Option<String>,
}
struct Row {
    file: PathBuf,
    source: Option<PathBuf>,
    pending: bool,
    stamp: std::time::Duration,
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
        let pending = match file.extension().and_then(|s| s.to_str()) {
            Some("pending") => true,
            Some("saved") => false,
            _ => continue,
        };
        if !entry.file_type()?.is_file() {
            continue;
        }
        let source = fs::File::open(&file)
            .ok()
            .and_then(|f| BufReader::new(f).lines().next()?.ok())
            .and_then(|line| serde_json::from_str(&line).ok());
        let stamp = entry
            .metadata()?
            .modified()?
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        rows.push(Row {
            file,
            source,
            pending,
            stamp,
        });
    }
    rows.sort_by(|a, b| (b.pending, b.stamp, &b.file).cmp(&(a.pending, a.stamp, &a.file)));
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
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    let header = serde_json::to_vec(source)?;
    tmp.write_all(&header)?;
    tmp.write_all(b"\n")?;
    let bytes = serde_json::to_vec(data)?;
    writeln!(tmp, "{}", checksum(&header, &bytes))?;
    tmp.write_all(&bytes)?;
    tmp.as_file().sync_all()?;
    let path = previous
        .map(Path::to_owned)
        .unwrap_or_else(|| dir.join(format!("{}-{}.pending", now(), uid())));
    if previous.is_some() {
        tmp.persist(&path)?;
    } else {
        tmp.persist_noclobber(&path)?;
    }
    Ok(path)
}
fn read_snapshot(file: &Path) -> Result<(PathBuf, V)> {
    let bytes = fs::read(file)?;
    let mut parts = bytes.splitn(3, |b| *b == b'\n');
    let header = parts.next().context("缺少工程路径")?;
    let source: PathBuf = serde_json::from_slice(header)?;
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
fn finish(file: &Path, source: &Path) -> Result<()> {
    fs::rename(file, file.with_extension("saved"))?;
    for row in scan(file.parent().context("缺少快照目录")?)?
        .into_iter()
        .filter(|r| !r.pending && r.source.as_deref() == Some(source))
        .skip(5)
    {
        fs::remove_file(row.file)?;
    }
    Ok(())
}
impl Center {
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
            finish(&file, &source)?;
            if self.open {
                self.refresh();
            }
        }
        Ok(())
    }
    pub fn present(&mut self) {
        self.open = true;
        self.message.clear();
        self.refresh();
    }
    fn refresh(&mut self) {
        match directory().and_then(|path| scan(&path)) {
            Ok(rows) => self.rows = rows,
            Err(e) => self.message = format!("读取失败：{e:#}"),
        }
    }
    pub fn show(&mut self, ctx: &e::Context) {
        if !self.checked {
            self.checked = true;
            self.refresh();
            self.open |= self.rows.iter().any(|r| r.pending);
        }
        if !self.open {
            return;
        }
        let mut open = true;
        let mut discard = None;
        e::Window::new("自动保存与崩溃恢复中心")
            .open(&mut open)
            .default_width(500.)
            .show(ctx, |ui| self.contents(ui, &mut discard));
        if let Some(file) = discard {
            if let Err(e) = fs::rename(&file, file.with_extension("saved")) {
                self.message = format!("归档失败：{e}");
            }
            self.refresh();
        }
        self.open = open;
    }
    fn contents(&mut self, ui: &mut Ui, discard: &mut Option<PathBuf>) {
        let ctx = ui.ctx().clone();
        ui.weak("待恢复可能来自异常退出、保存失败或其他运行中的窗口。每个工程保留最近 5 次自动保存。仅恢复工程数据，素材仍需原文件。副本写入原目录，不覆盖原件。");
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
        if self.rows.is_empty() {
            ui.weak("暂无恢复点");
        }
        e::ScrollArea::vertical().max_height(380.).show(ui, |ui| {
            for row in &self.rows {
                ui.separator();
                ui.label(
                    row.source
                        .as_ref()
                        .unwrap_or(&row.file)
                        .display()
                        .to_string(),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!(
                        "{} · {} 秒前",
                        if row.pending {
                            "待恢复"
                        } else {
                            "已保存"
                        },
                        (now() / 1000).saturating_sub(row.stamp.as_secs())
                    ));
                    if ui.button("生成恢复副本").clicked() {
                        self.message = match restore(&row.file) {
                            Ok(p) => format!("请用文件菜单打开：{}", p.display()),
                            Err(e) => format!("恢复失败：{e:#}"),
                        };
                    }
                    if row.pending
                        && self
                            .pending
                            .as_ref()
                            .is_none_or(|(_, file, _)| file != &row.file)
                        && ui.button("标为已处理").clicked()
                    {
                        *discard = Some(row.file.clone());
                    }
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
        finish(&write_snapshot(dir.path(), None, &b, &json!(1))?, &b)?;
        for i in 0..7 {
            finish(&write_snapshot(dir.path(), None, &a, &json!(i))?, &a)?;
        }
        let rows = scan(dir.path())?;
        assert_eq!(rows.len(), 7);
        assert_eq!(rows[0].file, pending);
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
        self.checkpoint(true);
        self.doc
            .save()
            .context("工程保存失败，请检查文件权限或在恢复中心生成副本")?;
        if let Err(e) = self.recovery.saved() {
            self.notices.error(&format!("归档恢复点失败：{e:#}"));
        }
        Ok(())
    }
    pub(super) fn guarded_work(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) -> Result<()> {
        if self.smoke {
            return self.work(ui, frame);
        }
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.work(ui, frame))) {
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
