use crate::document::{Aascript, EXTENSION, sha256_file};
use crate::lock::ScriptLock;
use crate::package;
use anyhow::{Context, Result, bail, ensure};
use std::path::{Path, PathBuf};

enum Access {
    Writable {
        #[allow(dead_code)]
        lock: Option<ScriptLock>,
        disk_hash: Option<String>,
    },
    ReadOnly(String),
}

/// One open screenplay document with its save state and single-writer guard.
pub struct ScriptSession {
    path: Option<PathBuf>,
    document: Aascript,
    access: Access,
}

impl ScriptSession {
    pub fn new(document: Aascript) -> Self {
        Self {
            path: None,
            document,
            access: Access::Writable {
                lock: None,
                disk_hash: None,
            },
        }
    }

    pub fn open(path: &Path) -> Result<Self> {
        ensure!(
            package::is_script_path(path),
            "不能将 {} 当作 .aascript 剧本打开",
            path.display()
        );
        ensure!(
            path.is_file(),
            "剧本文件不存在或不是文件：{}",
            path.display()
        );
        let path = path
            .canonicalize()
            .with_context(|| format!("无法定位剧本文件：{}", path.display()))?;
        let (lock, read_only_reason) = match ScriptLock::try_acquire(&path) {
            Ok(Some(lock)) => (Some(lock), None),
            Ok(None) => (
                None,
                Some("只读：另一个窗口正在编辑此文档".to_owned()),
            ),
            Err(error) => (
                None,
                Some(format!("只读：无法建立写入锁（{error:#}）")),
            ),
        };
        let disk_hash = sha256_file(&path)?;
        let document = package::read(&path)?;
        let access = if let Some(lock) = lock {
            Access::Writable {
                lock: Some(lock),
                disk_hash: Some(disk_hash),
            }
        } else {
            Access::ReadOnly(read_only_reason.unwrap_or_else(|| "只读".into()))
        };
        Ok(Self {
            path: Some(path),
            document,
            access,
        })
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn document(&self) -> &Aascript {
        &self.document
    }

    pub fn document_mut(&mut self) -> &mut Aascript {
        &mut self.document
    }

    pub fn is_read_only(&self) -> bool {
        matches!(self.access, Access::ReadOnly(_))
    }

    pub fn read_only_reason(&self) -> Option<&str> {
        match &self.access {
            Access::ReadOnly(reason) => Some(reason),
            Access::Writable { .. } => None,
        }
    }

    pub fn save(&mut self) -> Result<()> {
        let path = self
            .path
            .clone()
            .context("文档尚未保存，请使用另存为")?;
        match &self.access {
            Access::ReadOnly(reason) => bail!("{reason}"),
            Access::Writable {
                disk_hash: Some(expected),
                ..
            } => {
                let current = sha256_file(&path)
                    .context("无法读取原文档；它可能已被外部移动或删除，请另存为")?;
                ensure!(
                    &current == expected,
                    "文档已在外部修改，请重新打开或另存为"
                );
            }
            Access::Writable {
                disk_hash: None, ..
            } => {}
        }
        let mut next = self.document.clone();
        next.sync_script_index();
        next.normalize_reference_paths(self.path.as_deref(), &path)?;
        next.validate()?;
        let hash = package::write(&path, &next, true)?;
        self.document = next;
        if let Access::Writable { disk_hash, .. } = &mut self.access {
            *disk_hash = Some(hash);
        }
        Ok(())
    }

    /// Commit an already-built workflow transaction. Unlike `save`, this never
    /// re-normalizes or mutates the prepared document: the engine's version
    /// token was computed for that exact transaction. The existing file is
    /// checked against the last committed hash before the atomic replacement,
    /// and `self` changes only after the write succeeds.
    pub fn commit_prepared(&mut self, document: Aascript) -> Result<()> {
        let path = self
            .path
            .clone()
            .context("文档尚未保存，请先另存为")?;
        match &self.access {
            Access::ReadOnly(reason) => bail!("{reason}"),
            Access::Writable {
                disk_hash: Some(expected),
                ..
            } => {
                let current = sha256_file(&path)
                    .context("无法读取原文档；它可能已被外部移动或删除，请另存为")?;
                ensure!(&current == expected, "文档已在外部修改，请重新打开或另存为");
            }
            Access::Writable {
                disk_hash: None, ..
            } => {}
        }
        ensure!(
            document.header().id == self.document.header().id,
            "不能把另一个文档提交到当前会话"
        );
        document.validate()?;
        let hash = package::write(&path, &document, true)?;
        self.document = document;
        if let Access::Writable { disk_hash, .. } = &mut self.access {
            *disk_hash = Some(hash);
        }
        Ok(())
    }

    pub fn save_as(&mut self, path: &Path) -> Result<()> {
        ensure!(
            package::is_script_path(path),
            "剧本必须保存为 .aascript 文件：{}",
            path.display()
        );
        let target = absolute_target(path)?;
        if let Some(current) = &self.path
            && same_path(current, &target)
        {
            return match &self.access {
                Access::ReadOnly(_) => {
                    bail!("当前文档是只读的，不能覆盖保存；请选择另一个文件名")
                }
                Access::Writable { .. } => self.save(),
            };
        }
        let lock = ScriptLock::try_acquire(&target)?
            .context("目标文档正在被另一个窗口编辑，无法另存为")?;
        let mut next = self.document.clone();
        next.sync_script_index();
        next.normalize_reference_paths(self.path.as_deref(), &target)?;
        next.validate()?;
        let hash = package::write(&target, &next, true)?;
        self.path = Some(target);
        self.document = next;
        self.access = Access::Writable {
            lock: Some(lock),
            disk_hash: Some(hash),
        };
        Ok(())
    }
}

fn absolute_target(path: &Path) -> Result<PathBuf> {
    if let Ok(canonical) = path.canonicalize() {
        ensure!(canonical.is_file(), "目标不是文件：{}", path.display());
        return Ok(canonical);
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = parent
        .canonicalize()
        .with_context(|| format!("保存目录不存在：{}", parent.display()))?;
    let name = path.file_name().context("剧本路径缺少文件名")?;
    let target = parent.join(name);
    ensure!(
        target.extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case(EXTENSION)),
        "剧本必须保存为 .aascript 文件：{}",
        target.display()
    );
    Ok(target)
}

fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}
