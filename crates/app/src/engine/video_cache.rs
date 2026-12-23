//! Management of the preview decoder's disposable video-rgba-v1 files only.
use std::{fs, io, path::Path, time::SystemTime};

use std::sync::atomic::{AtomicU64, Ordering};
static HITS: AtomicU64 = AtomicU64::new(0);
static MISSES: AtomicU64 = AtomicU64::new(0);
pub(crate) fn record(hit: bool) {
    (if hit { &HITS } else { &MISSES }).fetch_add(1, Ordering::Relaxed);
}
pub(crate) fn accesses() -> (u64, u64) {
    (HITS.load(Ordering::Relaxed), MISSES.load(Ordering::Relaxed))
}
pub(crate) const BUDGET: u64 = 512 << 20;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Operation {
    Scan,
    Trim,
    Clear,
}

#[derive(Default, Debug)]
pub(crate) struct Report {
    pub files: usize,
    pub bytes: u64,
    pub removed: usize,
    pub freed: u64,
    pub errors: usize,
}

// Match the writer's full key, not just an extension. Do not traverse folders,
// links, staging files or unknown versions, even on explicit clear.
pub(crate) fn owned(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".aavp") else {
        return false;
    };
    let mut fields = stem.split('-');
    let (Some(hash), Some(index), Some(size), None) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    else {
        return false;
    };
    let Some((w, h)) = size.split_once('x') else {
        return false;
    };
    let number = |v: &str| v.parse::<u64>().ok().filter(|n| n.to_string() == v);
    hash.len() == 64
        && hash
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        && number(index).is_some()
        && [w, h].iter().all(|v| matches!(number(v), Some(1..=960)))
}

pub(crate) fn linked(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.is_symlink()
    }
}

pub(crate) fn run(op: Operation) -> io::Result<Report> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("本地缓存目录不可用"))?;
    manage(&base, op, BUDGET)
}
fn manage(base: &Path, op: Operation, budget: u64) -> io::Result<Report> {
    let mut report = Report::default();
    let mut dir = base.to_owned();
    for part in ["AnimationAgent", "cache", "video-rgba-v1"] {
        dir.push(part);
        match fs::symlink_metadata(&dir) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(report),
            Err(e) => return Err(e),
            Ok(m) if linked(&m) || !m.is_dir() => {
                return Err(io::Error::other("缓存目录不是普通目录"));
            }
            Ok(_) => {}
        }
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let Ok(entry) = entry else {
            report.errors += 1;
            continue;
        };
        if !entry.file_name().to_str().is_some_and(owned) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            report.errors += 1;
            continue;
        };
        if !meta.is_file() || linked(&meta) {
            continue;
        }
        report.files += 1;
        report.bytes = report.bytes.saturating_add(meta.len());
        if op != Operation::Scan {
            files.push((
                meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                entry.path(),
                meta.len(),
            ));
        }
    }
    files.sort_unstable();
    for (stamp, path, len) in files {
        if op == Operation::Trim && report.bytes <= budget {
            break;
        }
        // A preview worker can atomically replace an entry during a scan.
        let unchanged = fs::symlink_metadata(&path).is_ok_and(|m| {
            m.is_file() && !linked(&m) && m.len() == len && m.modified().ok() == Some(stamp)
        });
        if !unchanged || fs::remove_file(path).is_err() {
            report.errors += 1;
            continue;
        }
        report.files -= 1;
        report.bytes = report.bytes.saturating_sub(len);
        report.removed += 1;
        report.freed = report.freed.saturating_add(len);
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn performance_proxy_scope_and_trim() -> io::Result<()> {
        let base = tempfile::tempdir()?;
        let dir = base.path().join("AnimationAgent/cache/video-rgba-v1");
        assert_eq!(manage(base.path(), Operation::Scan, 0)?.files, 0);
        assert!(!dir.exists());
        fs::create_dir_all(&dir)?;
        let name = |i| format!("{}-{i}-960x540.aavp", "a".repeat(64));
        for i in 0..3 {
            let path = dir.join(name(i));
            fs::write(&path, [0; 100])?;
            fs::File::options().write(true).open(path)?.set_modified(
                SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000 + i),
            )?;
        }
        fs::create_dir(dir.join(name(4)))?;
        for file in ["source.mov", "user.aavp", "unfinished.tmp"] {
            fs::write(dir.join(file), b"keep")?;
        }
        let scan = manage(base.path(), Operation::Scan, 0)?;
        assert_eq!((scan.files, scan.bytes, scan.removed), (3, 300, 0));
        let trimmed = manage(base.path(), Operation::Trim, 200)?;
        assert_eq!((trimmed.files, trimmed.freed, trimmed.errors), (2, 100, 0));
        assert!(!dir.join(name(0)).exists());
        let cleared = manage(base.path(), Operation::Clear, 0)?;
        assert_eq!((cleared.files, cleared.removed, cleared.bytes), (0, 2, 0));
        assert_eq!(fs::read_dir(dir)?.count(), 4);
        Ok(())
    }
    #[test]
    fn performance_proxy_rejects_unrelated_names() {
        for suffix in [
            "-0-0x10.aavp",
            "-4-961x540.aavp",
            "-bad-1x1.aavp",
            "-0-1x1.aavp.bak",
            "-1-2x2-3.aavp",
        ] {
            assert!(!owned(&format!("{}{suffix}", "a".repeat(64))));
        }
    }
}
