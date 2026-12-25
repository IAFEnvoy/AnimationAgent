use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Pending,
    Saved,
    Before,
    Takeover,
    Manual,
}
impl Kind {
    pub(super) fn automatic_history(self) -> bool {
        matches!(self, Self::Saved | Self::Before)
    }

    pub(super) fn extension(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Saved => "saved",
            Self::Before => "before",
            Self::Takeover => "takeover",
            Self::Manual => "manual",
        }
    }
    pub(super) fn parse(path: &Path) -> Option<Self> {
        [
            Self::Pending,
            Self::Saved,
            Self::Before,
            Self::Takeover,
            Self::Manual,
        ]
        .into_iter()
        .find(|k| path.extension().is_some_and(|ext| ext == k.extension()))
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Pending => "待恢复",
            Self::Saved => "保存时",
            Self::Before => "自动 · 保存前",
            Self::Takeover => "MCP 完全接管前",
            Self::Manual => "手动",
        }
    }
    pub(super) fn limit(self) -> usize {
        match self {
            Self::Pending => usize::MAX,
            Self::Saved => 5,
            Self::Before => 20,
            Self::Takeover => 5,
            Self::Manual => 10,
        }
    }
}

// Never let rapid autosaves evict explicit snapshots or unresolved crash records.
pub(super) fn trim(new: &Path, source: &Path, kind: Kind) -> Result<()> {
    let dir = new.parent().context("缺少快照目录")?;
    for row in scan(dir)?
        .into_iter()
        .filter(|r| r.kind == kind && r.source.as_deref() == Some(source) && r.file != new)
        .skip(kind.limit() - 1)
    {
        fs::remove_file(&row.file)?;
    }
    Ok(())
}

pub(super) fn record(dir: &Path, source: &Path, data: &V, kind: Kind, title: &str) -> Result<()> {
    ensure!(
        source.is_absolute() && data["episodes"].is_array(),
        "请先打开有效工程"
    );
    let _lock = policy::lock_history(dir)?;
    let file = persist(dir, None, source, data, kind, title)?;
    trim(&file, source, kind)?;
    if kind.automatic_history() {
        policy::trim_history(dir, Policy::load(dir)?.history_bytes(), Some(&file))?;
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Timeline {
    last: Option<(PathBuf, Instant)>,
    pub(super) current: PathBuf,
    pub(super) only_current: bool,
    pub(super) title: String,
    pub(super) replace: bool,
    pub(super) request: Option<PathBuf>,
    pub(super) confirm: Option<PathBuf>,
}
impl Center {
    // doc.p already contains the edits. Capture the disk version before the
    // first overwrite, then space out baselines during continuous editing.
    pub(super) fn before_save(&mut self, doc: &Document) -> Result<()> {
        let seconds = self.backup_policy().before_save_secs;
        if seconds == 0
            || !doc.dirty()
            || doc.import_only
            || !doc.path.is_absolute()
            || self.timeline.last.as_ref().is_some_and(|(path, t)| {
                path == &doc.path && t.elapsed() < Duration::from_secs(seconds)
            })
        {
            return Ok(());
        }
        self.capture_before(&directory()?, doc)
    }
    fn capture_before(&mut self, dir: &Path, doc: &Document) -> Result<()> {
        record_disk(dir, doc, "")?;
        self.timeline.last = Some((doc.path.clone(), Instant::now()));
        Ok(())
    }

    // show() runs before guarded_work(). Bind requests to the displayed path
    // and consume before processing any editor actions for this frame.
    pub(super) fn handle_manual(&mut self, doc: &Document) {
        let request = self.timeline.request.take();
        if self.timeline.current != doc.path {
            self.timeline.current.clone_from(&doc.path);
            self.timeline.title.clear();
            self.timeline.replace = false;
            self.timeline.confirm = None;
            self.timeline.only_current = false;
        }
        let Some(path) = request else { return };
        if path != doc.path || !self.open {
            self.message = "工程已切换，未创建快照".into();
            return;
        }
        self.message = match directory().and_then(|dir| {
            validate_project_structure(&doc.p)?;
            if !self.timeline.replace {
                let count = scan(&dir)?
                    .into_iter()
                    .filter(|r| r.kind == Kind::Manual && r.source.as_ref() == Some(&path))
                    .count();
                ensure!(count < Kind::Manual.limit(), "手动快照已满，请重新确认");
            }
            record(
                &dir,
                &path,
                &doc.p,
                Kind::Manual,
                self.timeline.title.trim(),
            )
        }) {
            Ok(()) => {
                self.timeline.title.clear();
                self.timeline.only_current = true;
                "已保存当前编辑状态，不会写回工程".into()
            }
            Err(e) => format!("手动快照失败：{e:#}"),
        };
        self.refresh();
    }
}

pub(super) fn timestamp(stamp: Duration) -> String {
    let Ok(t) = ::time::OffsetDateTime::from_unix_timestamp(stamp.as_secs() as i64) else {
        return "时间未知".into();
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC",
        t.year(),
        t.month() as u8,
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_header_and_body_are_checked_before_restore() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        let source = dir.join("原工程.aaproj");
        record(
            &dir,
            &source,
            &json!({"meta":{"version":"1.0.0"},"episodes":[]}),
            Kind::Manual,
            "draft-A",
        )?;
        let row = scan(&dir)?.pop().unwrap();
        assert_eq!(row.title, "draft-A");
        assert_eq!(read_snapshot(&row.file)?.0, source);
        let bytes = fs::read(&row.file)?;
        let mut changed = bytes.clone();
        let start = changed.windows(7).position(|s| s == b"draft-A").unwrap();
        changed[start + 6] = b'B';
        fs::write(&row.file, changed)?;
        assert!(restore(&row.file).is_err());
        fs::write(&row.file, &bytes[..bytes.len() - 1])?;
        assert!(restore(&row.file).is_err());
        let files = fs::read_dir(&dir)?
            .map(|entry| entry.map(|item| item.path()))
            .collect::<std::io::Result<std::collections::BTreeSet<_>>>()?;
        assert_eq!(files, [row.file, dir.join("history.lock")].into());
        Ok(())
    }

    #[test]
    fn separate_quotas_keep_pending_and_other_projects() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        let a = dir.join("a.aaproj");
        let b = dir.join("b.aaproj");
        let data = json!({"episodes":[]});
        let pending = write_snapshot(&dir, None, &a, &data)?;
        record(&dir, &b, &data, Kind::Manual, "other")?;
        for kind in [Kind::Manual, Kind::Before] {
            for i in 0..=kind.limit() {
                record(&dir, &a, &json!({"episodes":[],"n":i}), kind, "version")?;
            }
        }
        let rows = scan(&dir)?;
        assert_eq!(rows[0].file, pending);
        assert_eq!(rows.len(), 32);
        assert!(rows.iter().any(|r| r.source.as_ref() == Some(&b)));
        for kind in [Kind::Manual, Kind::Before] {
            let versions: Vec<_> = rows
                .iter()
                .filter(|r| r.kind == kind && r.source.as_ref() == Some(&a))
                .collect();
            assert_eq!(versions.len(), kind.limit());
            assert!(
                versions
                    .iter()
                    .any(|r| read_snapshot(&r.file).unwrap().1["n"] == json!(kind.limit()))
            );
        }
        Ok(())
    }

    #[test]
    fn external_boundaries_use_disk_and_keep_labels() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        let source = dir.join("agent.aaproj");
        create(&source)?;
        let mut doc = Document::open(&source)?;
        let disk = crate::editor::load(&source)?;
        record_disk(&dir, &doc, "Agent")?;
        doc.p["meta"]["name"] = json!("仅内存");
        record_disk(&dir, &doc, "MCP")?;
        let rows = scan(&dir)?;
        assert_eq!(rows.len(), 2);
        for label in ["Agent", "MCP"] {
            let row = rows.iter().find(|r| r.title == label).unwrap();
            assert!(row.kind == Kind::Before);
            assert_eq!(read_snapshot(&row.file)?.1, disk);
        }
        Ok(())
    }

    #[test]
    fn disk_baseline_and_unsaved_manual_restore_to_distinct_copies() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        let source = dir.join("original.aaproj");
        create(&source)?;
        let original = fs::read(&source)?;
        let mut doc = Document::open(&source)?;
        let old = doc.p["meta"]["name"].clone();
        doc.p["meta"]["name"] = json!("未保存版本");
        let mut center = Center::default();
        center.capture_before(&dir, &doc)?;
        assert_eq!(center.timeline.last.as_ref().unwrap().0, doc.path);
        record(&dir, &source, &doc.p, Kind::Manual, "修改后")?;
        let rows = scan(&dir)?;
        let copy = |kind| restore(&rows.iter().find(|r| r.kind == kind).unwrap().file);
        let before = copy(Kind::Before)?;
        let manual = copy(Kind::Manual)?;
        let again = copy(Kind::Manual)?;
        assert_ne!(before, manual);
        assert_ne!(manual, again);
        assert_eq!(Document::open(&before)?.p["meta"]["name"], old);
        assert_eq!(Document::open(&manual)?.p["meta"]["name"], "未保存版本");
        assert_eq!(fs::read(source)?, original);
        Ok(())
    }

    #[test]
    fn pre_save_policy_can_disable_periodic_baseline() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("original.aaproj");
        create(&source)?;
        let mut doc = Document::open(&source)?;
        doc.p["meta"]["name"] = json!("dirty");
        assert!(doc.dirty());
        let mut center = Center {
            policy: Some(Policy {
                before_save_secs: 0,
                ..Policy::default()
            }),
            ..Center::default()
        };
        center.before_save(&doc)?;
        assert!(center.timeline.last.is_none());
        record_disk(temp.path(), &doc, "Agent")?;
        assert_eq!(scan(temp.path())?[0].title, "Agent");
        Ok(())
    }
}
