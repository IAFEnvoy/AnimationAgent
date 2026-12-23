use super::*;
use crate::project::asset_links::FileState;
use std::fs;

#[derive(Debug, PartialEq)]
pub(super) struct Entry {
    pub raw: String,
    pub refs: Vec<String>,
    pub path: Option<PathBuf>,
    pub bytes: u64,
    pub status: &'static str,
}

pub(super) fn inspect(p: &Value, root: &Path) -> Result<Vec<Entry>> {
    let root = root.canonicalize().context("无法打开工程目录")?;
    let mut refs = BTreeMap::<String, Vec<String>>::new();
    links::visit(p, "", &mut |at, raw| {
        refs.entry(raw.into()).or_default().push(at.into())
    });
    Ok(refs
        .into_iter()
        .map(|(raw, refs)| {
            let (path, bytes, status) = match links::file_state(&root, &raw) {
                FileState::Present(path) => {
                    let status = if path.starts_with(&root) {
                        "工程内"
                    } else {
                        "外部"
                    };
                    let len = fs::metadata(&path).map(|m| m.len()).unwrap_or_default();
                    (Some(path), len, status)
                }
                FileState::Missing => (None, 0, "缺失"),
                FileState::Unavailable => (None, 0, "无效或不可读"),
            };
            Entry {
                raw,
                refs,
                path,
                bytes,
                status,
            }
        })
        .collect())
}

pub(super) fn total(rows: &[Entry]) -> u64 {
    let mut seen = BTreeSet::new();
    rows.iter()
        .filter(|r| r.path.as_ref().is_some_and(|p| seen.insert(p)))
        .map(|r| r.bytes)
        .sum()
}

#[derive(Debug, PartialEq)]
struct CopyItem {
    source: PathBuf,
    name: String,
    fingerprint: Value,
}

#[derive(Debug, PartialEq)]
pub(super) struct Change {
    root: PathBuf,
    pub urls: BTreeMap<String, String>,
    pub directory: Option<PathBuf>,
    files: Vec<CopyItem>,
    target: Option<(PathBuf, Value)>,
}

fn media_kind(path: &Path) -> String {
    let extension = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    match extension.as_str() {
        "png" | "jpeg" | "jpg" | "webp" | "gif" => "image/*".into(),
        "wav" | "mp3" | "flac" | "ogg" | "m4a" | "aac" => "audio/*".into(),
        _ => extension,
    }
}

impl Change {
    pub fn single(p: &Value, root: &Path, raw: &str, file: &Path) -> Result<Self> {
        let root = root.canonicalize()?;
        let file = file.canonicalize()?;
        let original = Path::new(raw);
        ensure!(
            original.extension().is_none() || media_kind(original) == media_kind(&file),
            "新文件与原素材类型不匹配"
        );
        let url = package::relative(&root, &file)?;
        ensure!(
            crate::render::resolve(&root, &url)? == file,
            "文件无法作为工程素材读取"
        );
        let rows = inspect(p, &root)?;
        ensure!(rows.iter().any(|r| r.raw == raw), "原引用不存在");
        ensure!(
            !rows.iter().any(|r| r.path.as_ref() == Some(&file)),
            "目标已被工程引用，请选择其他文件"
        );
        let fingerprint = package::fingerprint(&file)?;
        Ok(Self {
            root,
            urls: BTreeMap::from([(raw.into(), url)]),
            directory: None,
            files: vec![],
            target: Some((file, fingerprint)),
        })
    }

    pub fn collect(p: &Value, root: &Path) -> Result<Self> {
        let root = root.canonicalize()?;
        let folder = (1..=9999)
            .map(|i| format!("Collected-{i:04}"))
            .find(|s| {
                matches!(fs::symlink_metadata(root.join(s)), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
            })
            .context("没有可用的收集目录")?;
        let mut urls = BTreeMap::new();
        let mut files = Vec::new();
        let mut names = BTreeMap::<PathBuf, String>::new();
        for row in inspect(p, &root)? {
            let path = row.path.with_context(|| format!("请先修复：{}", row.raw))?;
            let name = if let Some(name) = names.get(&path) {
                name.clone()
            } else {
                let basename = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .context("无效文件名")?;
                let name = format!("{:04}-{basename}", names.len() + 1);
                files.push(CopyItem {
                    source: path.clone(),
                    name: name.clone(),
                    fingerprint: package::fingerprint(&path)?,
                });
                names.insert(path, name.clone());
                name
            };
            let url = format!("{folder}/{name}");
            // Use the package manifest's audio companion rules, including external audio.
            let one = serde_json::json!({"url":row.raw});
            for side in package::refs(&one, Some(&root), &package::Index::new())? {
                if side == row.raw {
                    continue;
                }
                let source = crate::render::resolve(&root, &side)?;
                let name = Path::new(&name)
                    .with_extension("timing.json")
                    .to_string_lossy()
                    .into_owned();
                if let Some(old) = files.iter().find(|f| f.name == name) {
                    ensure!(old.source == source, "同一素材存在不同时间文件");
                } else {
                    files.push(CopyItem {
                        fingerprint: package::fingerprint(&source)?,
                        source,
                        name,
                    });
                }
            }
            urls.insert(row.raw, url);
        }
        ensure!(!urls.is_empty(), "没有可收集的文件");
        Ok(Self {
            directory: Some(root.join(folder)),
            root,
            urls,
            files,
            target: None,
        })
    }

    pub fn copies(&self) -> impl Iterator<Item = (&Path, &str, u64)> {
        self.files.iter().map(|f| {
            (
                f.source.as_path(),
                f.name.as_str(),
                f.fingerprint["size"].as_u64().unwrap_or_default(),
            )
        })
    }

    pub fn apply(&self, p: &mut Value, root: &Path) -> Result<(usize, Option<Created>)> {
        let fresh = if let Some((file, _)) = &self.target {
            Self::single(p, root, self.urls.keys().next().unwrap(), file)?
        } else {
            Self::collect(p, root)?
        };
        ensure!(&fresh == self, "文件或目录已变化，请重新预览");
        let mut created = None;
        if let Some(dir) = &self.directory {
            fs::create_dir(dir)?;
            let mut guard = Created {
                dir: dir.clone(),
                files: vec![],
            };
            for file in &self.files {
                let dest = dir.join(&file.name);
                let mut input = fs::File::open(&file.source)?;
                let mut output = fs::File::create_new(&dest)?;
                guard.files.push(dest.clone());
                std::io::copy(&mut input, &mut output)?;
                output.sync_all()?;
                drop(output);
                ensure!(
                    package::fingerprint(&dest)? == file.fingerprint,
                    "复制校验失败：{}",
                    file.name
                );
            }
            for url in self.urls.values() {
                crate::render::resolve(root, url)?;
            }
            created = Some(guard);
        }
        let mut count = 0;
        package::visit(p, &mut |raw| {
            Ok(if let Some(url) = self.urls.get(raw) {
                count += 1;
                url.clone()
            } else {
                raw.into()
            })
        })?;
        Ok((count, created))
    }
}

// Keep ownership until the UI accepts the result for the original document.
pub(super) struct Created {
    dir: PathBuf,
    files: Vec<PathBuf>,
}
impl Created {
    pub fn keep(mut self) {
        self.files.clear();
        self.dir.clear();
    }
}
impl Drop for Created {
    fn drop(&mut self) {
        for path in &self.files {
            let _ = fs::remove_file(path);
        }
        if !self.dir.as_os_str().is_empty() {
            let _ = fs::remove_dir(&self.dir);
        }
    }
}
