//! Read-only filesystem observations. No persistent baseline or cleanup actions.
use super::*;
use std::fs::{self, Metadata};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Kind {
    #[default]
    All,
    Image,
    Audio,
    Video,
    Timing,
    Other,
}

impl Kind {
    pub const FILTERS: [Self; 6] = [
        Self::All,
        Self::Image,
        Self::Audio,
        Self::Video,
        Self::Timing,
        Self::Other,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "全部类型",
            Self::Image => "图片",
            Self::Audio => "音频",
            Self::Video => "视频",
            Self::Timing => "时间文件",
            Self::Other => "其他",
        }
    }
    pub fn of(path: &Path) -> Self {
        if path.file_name().is_some_and(|s| {
            s.to_string_lossy()
                .to_ascii_lowercase()
                .ends_with(".timing.json")
        }) {
            return Self::Timing;
        }
        match path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase()
            .as_str()
        {
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "tif" | "tiff" | "avif" => {
                Self::Image
            }
            "wav" | "mp3" | "flac" | "ogg" | "m4a" | "aac" | "opus" | "aiff" => Self::Audio,
            "mp4" | "mov" | "webm" | "mkv" | "avi" | "m4v" => Self::Video,
            _ => Self::Other,
        }
    }
    pub fn matches(self, path: &Path) -> bool {
        self == Self::All || self == Self::of(path)
    }
}

#[derive(PartialEq, Eq)]
pub(super) enum Observation {
    Readable { path: PathBuf, sha: Value },
    Missing,
    Unavailable,
}
pub(super) type Observations = BTreeMap<String, Observation>;

#[derive(Default)]
pub(super) struct Audit {
    pub observations: Observations,
    pub unused: Vec<Entry>,
    pub warning: Option<String>,
}

pub(super) fn changes(
    previous: Option<&Observations>,
    next: &Observations,
) -> BTreeMap<String, &'static str> {
    next.iter()
        .filter_map(|(raw, new)| {
            let old = previous?.get(raw)?;
            let status = match (old, new) {
                (
                    Observation::Readable { path: a, sha: x },
                    Observation::Readable { path: b, sha: y },
                ) if a != b || x != y => "磁盘文件已变化（路径或内容）",
                (Observation::Readable { .. }, Observation::Missing) => "磁盘文件已缺失",
                (Observation::Readable { .. }, Observation::Unavailable) => {
                    "磁盘文件已不可读或无法校验"
                }
                (Observation::Missing | Observation::Unavailable, Observation::Readable { .. }) => {
                    "磁盘文件恢复可读"
                }
                _ => return None,
            };
            Some((raw.clone(), status))
        })
        .collect()
}

pub(super) fn scan(p: &Value, root: &Path, rows: &[Entry]) -> Result<Audit> {
    let root = root.canonicalize()?;
    let mut audit = Audit::default();
    let mut used = BTreeSet::new();
    let mut hashes = BTreeMap::new();
    for row in rows {
        let observation = match &row.path {
            Some(path) => match hashes
                .entry(path.clone())
                .or_insert_with(|| package::fingerprint(path).ok())
            {
                Some(sha) => Observation::Readable {
                    path: path.clone(),
                    sha: sha.clone(),
                },
                None => Observation::Unavailable,
            },
            None if row.status == "缺失" => Observation::Missing,
            None => Observation::Unavailable,
        };
        audit.observations.insert(row.raw.clone(), observation);
    }
    // Manifest rules include implicit audio companions. Resolve aliases to the same file.
    for raw in package::refs(p, Some(&root), &package::Index::new())? {
        if let Ok(path) = crate::render::resolve(&root, &raw) {
            used.insert(path);
        }
        // Also protect the lexical path when opening/canonicalizing a referenced file fails.
        used.insert(root.join(raw));
    }
    if let Err(e) = unused(&root, &used, &mut audit.unused) {
        audit.warning = Some(format!("未引用清单不完整：{e:#}"));
    }
    audit.unused.sort_by(|a, b| a.raw.cmp(&b.raw));
    Ok(audit)
}

fn reparse(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

const LIMIT: usize = 30_000;
fn unused(root: &Path, used: &BTreeSet<PathBuf>, out: &mut Vec<Entry>) -> Result<()> {
    let mut dirs = Vec::new();
    let mut remaining = LIMIT;
    for entry in fs::read_dir(root)? {
        remaining = remaining.checked_sub(1).context("目录项超过 30000")?;
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name != "assets"
            && !name
                .strip_prefix("Collected-")
                .is_some_and(|x| x.len() == 4 && x.bytes().all(|b| b.is_ascii_digit()))
        {
            continue;
        }
        let meta = fs::symlink_metadata(entry.path())?;
        if meta.is_dir() && !reparse(&meta) {
            dirs.push(entry.path());
        }
    }
    while let Some(dir) = dirs.pop() {
        let dir = dir.canonicalize()?;
        ensure!(dir.starts_with(root), "素材目录已移出工程");
        for entry in fs::read_dir(&dir)? {
            remaining = remaining.checked_sub(1).context("目录项超过 30000")?;
            let entry = entry?;
            let meta = fs::symlink_metadata(entry.path())?;
            if reparse(&meta) {
                continue;
            }
            if meta.is_dir() {
                dirs.push(entry.path());
            } else if meta.is_file() {
                let path = entry.path().canonicalize()?;
                ensure!(path.starts_with(root), "素材文件已移出工程");
                if used.contains(&path) || used.contains(&entry.path()) {
                    continue;
                }
                let raw = path
                    .strip_prefix(root)?
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push(Entry {
                    raw,
                    refs: vec![],
                    path: Some(path),
                    bytes: meta.len(),
                    status: "未发现引用",
                });
            }
        }
    }
    Ok(())
}
