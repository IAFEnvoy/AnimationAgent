use super::*;

pub(super) const MIB: u64 = 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub(in crate::desktop) struct Policy {
    pub checkpoint_secs: u64,
    pub before_save_secs: u64,
    pub history_mib: u64,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            checkpoint_secs: 5,
            before_save_secs: 180,
            history_mib: 1024,
        }
    }
}

impl Policy {
    pub(super) fn load(dir: &Path) -> Result<Self> {
        let bytes = match fs::read(dir.join("backup-policy.json")) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.into()),
        };
        let mut policy: Self = serde_json::from_slice(&bytes)?;
        policy.checkpoint_secs = policy.checkpoint_secs.clamp(1, 60);
        if policy.before_save_secs != 0 {
            policy.before_save_secs = policy.before_save_secs.clamp(30, 3600);
        }
        policy.history_mib = policy.history_mib.clamp(64, 16384);
        Ok(policy)
    }

    pub(super) fn save(self, dir: &Path) -> Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut file, &self)?;
        file.as_file().sync_all()?;
        file.persist(dir.join("backup-policy.json"))?;
        Ok(())
    }

    pub(super) fn history_bytes(self) -> u64 {
        self.history_mib * MIB
    }
}

// All automatic history publishers and the settings cleanup share this lock.
// Pending checkpoints have distinct filenames and are never cleanup candidates.
pub(super) fn lock_history(dir: &Path) -> Result<fs::File> {
    fs::create_dir_all(dir)?;
    let file = fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("history.lock"))?;
    file.lock()?;
    Ok(file)
}

pub(super) fn trim_history(dir: &Path, max_bytes: u64, newest: Option<&Path>) -> Result<()> {
    let mut rows = scan_rows(dir, true)?;
    let mut bytes = rows
        .iter()
        .map(|row| row.bytes)
        .fold(0_u64, u64::saturating_add);
    // scan orders newest first. Protect a just-published pre-write checkpoint
    // even when filesystem timestamps tie or the system clock changes.
    rows.reverse();
    for row in rows {
        if bytes <= max_bytes {
            break;
        }
        if newest == Some(row.file.as_path()) {
            continue;
        }
        match fs::remove_file(row.file) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        bytes = bytes.saturating_sub(row.bytes);
    }
    ensure!(bytes <= max_bytes, "自动快照空间不足");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_policy_defaults_migrates_and_round_trips() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let defaults = Policy::default();
        assert!(Policy::load(dir)? == defaults);
        fs::write(
            dir.join("backup-policy.json"),
            r#"{"checkpoint_secs":0,"history_mib":99999}"#,
        )?;
        let old = Policy::load(dir)?;
        assert_eq!(old.checkpoint_secs, 1);
        assert_eq!(old.before_save_secs, defaults.before_save_secs);
        assert_eq!(old.history_mib, 16384);
        let changed = Policy {
            checkpoint_secs: 15,
            before_save_secs: 0,
            history_mib: 512,
        };
        changed.save(dir)?;
        assert!(Policy::load(dir)? == changed);
        Ok(())
    }

    #[test]
    fn byte_budget_spans_projects_and_preserves_pending_and_explicit_snapshots() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let data = json!({"episodes":[]});
        let source = |name: &str| dir.join(name);
        let pending = write_snapshot(dir, None, &source("a"), &data)?;
        let manual = persist(dir, None, &source("a"), &data, Kind::Manual, "keep")?;
        let takeover = persist(dir, None, &source("b"), &data, Kind::Takeover, "")?;
        let prior = persist(dir, None, &source("a"), &data, Kind::Saved, "")?;
        let newest = persist(dir, None, &source("b"), &data, Kind::Before, "")?;
        let prior_bytes = fs::metadata(&prior)?.len();
        let newest_bytes = fs::metadata(&newest)?.len();
        trim_history(dir, prior_bytes + newest_bytes, Some(&newest))?;
        assert!(prior.exists());
        trim_history(dir, newest_bytes, Some(&newest))?;
        assert!(!prior.exists());
        assert!(newest.exists());
        trim_history(dir, 0, None)?;
        assert!(!newest.exists());
        for file in [pending, manual, takeover] {
            assert_eq!(read_snapshot(&file)?.1, data);
        }
        Ok(())
    }
}
