//! A live stdio server holds an exclusive lock until EOF. A stale file never counts.
use super::*;
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};
fn directory(path: &Path) -> Result<PathBuf> {
    let path = path.canonicalize()?;
    let key = Sha256::digest(path.as_os_str().as_encoded_bytes());
    Ok(std::env::temp_dir()
        .join("animation-agent-mcp")
        .join(format!("{key:x}")))
}
pub(super) fn register(path: &Path, mode: &str) -> Result<tempfile::NamedTempFile> {
    let dir = directory(path)?;
    fs::create_dir_all(&dir)?;
    let file = tempfile::Builder::new()
        .prefix(&format!("{mode}-"))
        .tempfile_in(dir)?;
    file.as_file().lock()?;
    Ok(file)
}
pub(crate) fn counts(path: &Path) -> Result<[usize; 3]> {
    let mut counts = [0; 3];
    let dir = directory(path)?;
    if !dir.try_exists()? {
        return Ok(counts);
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(index) = ENDPOINTS
            .iter()
            .position(|mode| name.to_string_lossy().starts_with(&format!("{mode}-")))
        else {
            continue;
        };
        if !entry.file_type()?.is_file() {
            continue;
        }
        if let Ok(file) = fs::File::open(entry.path())
            && matches!(file.try_lock_shared(), Err(fs::TryLockError::WouldBlock))
        {
            counts[index] += 1;
        }
    }
    Ok(counts)
}
#[test]
fn presence_lifetime_and_scope() -> Result<()> {
    let a = tempfile::NamedTempFile::new()?;
    let b = tempfile::NamedTempFile::new()?;
    let handle = register(a.path(), "mcp-editor")?;
    assert_eq!(counts(a.path())?, [1, 0, 0]);
    assert_eq!(counts(b.path())?, [0; 3]);
    drop(handle);
    assert_eq!(counts(a.path())?, [0; 3]);
    Ok(())
}
