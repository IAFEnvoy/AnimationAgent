//! File-based two-process handoff helpers.
//!
//! The editor holds a shared lock for as long as a project is open. A separate
//! process can probe with an exclusive lock without using a port, pipe server
//! or shared UI code.

use anyhow::{Context, Result};
use std::{
    fs::{File, OpenOptions, TryLockError},
    path::{Path, PathBuf},
};

/// Sidecar path used only for open-project detection. It is never a project
/// reference or a package entry.
pub fn project_presence_path(project: &Path) -> PathBuf {
    let mut path = project.as_os_str().to_os_string();
    path.push(".open");
    PathBuf::from(path)
}

fn open_presence_file(project: &Path) -> Result<File> {
    let path = project_presence_path(project);
    OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .open(&path)
        .with_context(|| format!("无法打开工程打开状态文件：{}", path.display()))
}

/// Editor side: hold a shared presence lock until the returned file is dropped.
pub fn hold_project_presence(project: &Path) -> Result<File> {
    let file = open_presence_file(project)?;
    file.lock_shared().context("无法锁定工程打开状态")?;
    Ok(file)
}

/// Workbench side: return true only when another process holds the shared lock.
/// A non-WouldBlock IO error is reported so callers can be conservative.
pub fn project_is_open(project: &Path) -> Result<bool> {
    let file = open_presence_file(project)?;
    match file.try_lock() {
        Ok(()) => Ok(false),
        Err(TryLockError::WouldBlock) => Ok(true),
        Err(TryLockError::Error(error)) => Err(error).context("无法确认工程打开状态"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_presence_lock_is_visible_to_a_second_handle() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let project = dir.path().join("测试 工程.aaproj");
        std::fs::write(&project, b"test")?;
        assert!(!project_is_open(&project)?);
        let held = hold_project_presence(&project)?;
        assert!(project_is_open(&project)?);
        drop(held);
        assert!(!project_is_open(&project)?);
        assert_eq!(
            project_presence_path(&project),
            dir.path().join("测试 工程.aaproj.open")
        );
        Ok(())
    }
}
