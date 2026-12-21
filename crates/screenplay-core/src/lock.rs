use anyhow::{Context, Result};
use std::collections::HashSet;
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

fn registry() -> &'static Mutex<HashSet<PathBuf>> {
    static REGISTRY: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    REGISTRY.get_or_init(Default::default)
}

fn key(path: &Path) -> Result<PathBuf> {
    if let Ok(canonical) = path.canonicalize() {
        return Ok(canonical);
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = parent
        .canonicalize()
        .with_context(|| format!("无法定位目录：{}", parent.display()))?;
    let name = path
        .file_name()
        .context("剧本路径缺少文件名")?;
    Ok(parent.join(name))
}

fn lock_path(path: &Path) -> PathBuf {
    path.with_extension("aascript.lock")
}

/// A process-local guard plus an OS advisory file lock on a sibling
/// `.aascript.lock` file. The lock spans the document session, not a model call.
pub struct ScriptLock {
    file: File,
    key: PathBuf,
}

impl std::fmt::Debug for ScriptLock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScriptLock").field("path", &self.key).finish()
    }
}

impl ScriptLock {
    pub fn try_acquire(path: &Path) -> Result<Option<Self>> {
        let key = key(path)?;
        {
            let mut registry = registry().lock().expect("lock registry poisoned");
            if registry.contains(&key) {
                return Ok(None);
            }
            registry.insert(key.clone());
        }
        let path = lock_path(&key);
        let owned_key = key.clone();
        let result = (|| -> Result<Option<Self>> {
            let file = File::options()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(&path)
                .with_context(|| format!("无法创建剧本写入锁：{}", path.display()))?;
            match file.try_lock() {
                Ok(()) => Ok(Some(Self {
                    file,
                    key: owned_key.clone(),
                })),
                Err(TryLockError::WouldBlock) => Ok(None),
                Err(TryLockError::Error(error)) => {
                    Err(error).with_context(|| format!("无法获取剧本写入锁：{}", path.display()))
                }
            }
        })();
        if matches!(result, Ok(None)) || result.is_err() {
            registry()
                .lock()
                .expect("lock registry poisoned")
                .remove(&key);
        }
        result
    }
}

impl Drop for ScriptLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
        registry()
            .lock()
            .expect("lock registry poisoned")
            .remove(&self.key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_handle_cannot_acquire_same_document() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("锁测试.aascript");
        std::fs::write(&path, b"x")?;
        let first = ScriptLock::try_acquire(&path)?.expect("first writer");
        assert!(ScriptLock::try_acquire(&path)?.is_none());
        drop(first);
        assert!(ScriptLock::try_acquire(&path)?.is_some());
        Ok(())
    }
}
