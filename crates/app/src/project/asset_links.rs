//! Explicit media references and read-only relocation planning.
pub(crate) mod organization;

use anyhow::{Context, Result, ensure};
use serde_json::Value as V;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::SystemTime,
};

// Keep in step with package::visit. JSON pointers let a confirmation verify the exact
// references it showed, without touching IDs, arbitrary text, or the files themselves.
pub(crate) fn visit(value: &V, base: &str, f: &mut impl FnMut(&str, &str)) {
    match value {
        V::Object(map) => {
            for (key, value) in map {
                let at = format!("{base}/{}", escape(key));
                if matches!(
                    key.as_str(),
                    "url"
                        | "audioPath"
                        | "thumbnailPath"
                        | "stillFrameCustomUrl"
                        | "timingAudioPath"
                        | "thumbnail"
                        | "backgroundImage"
                        | "path"
                ) && let Some(raw) = value.as_str()
                {
                    if !raw.is_empty() && !raw.starts_with("data:") {
                        f(&at, raw);
                    }
                } else {
                    visit(value, &at, f);
                }
            }
        }
        V::Array(list) => {
            for (i, value) in list.iter().enumerate() {
                visit(value, &format!("{base}/{i}"), f);
            }
        }
        _ => {}
    }
}

pub(crate) fn escape(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

pub(crate) enum FileState {
    Present(PathBuf),
    Missing,
    Unavailable,
}

pub(crate) fn file_state(root: &Path, raw: &str) -> FileState {
    match crate::render::resolve(root, raw) {
        Ok(path) if fs::File::open(&path).is_ok() => FileState::Present(path),
        Err(err)
            if err
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == ErrorKind::NotFound) =>
        {
            FileState::Missing
        }
        _ => FileState::Unavailable,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Problem {
    pub(crate) raw: String,
    pub(crate) locations: Vec<String>,
    pub(crate) missing: bool,
}

fn inventory(project: &V, root: &Path) -> (Vec<Problem>, BTreeSet<PathBuf>) {
    let mut refs = BTreeMap::<String, Vec<String>>::new();
    visit(project, "", &mut |location, raw| {
        refs.entry(raw.into()).or_default().push(location.into());
    });
    let mut problems = Vec::new();
    let mut occupied = BTreeSet::new();
    for (raw, locations) in refs {
        if let Some(sidecar) = super::package::side(&raw)
            && let FileState::Present(path) = file_state(root, &sidecar)
        {
            occupied.insert(path);
        }
        let missing = match file_state(root, &raw) {
            FileState::Present(path) => {
                occupied.insert(path);
                continue;
            }
            FileState::Missing => true,
            FileState::Unavailable => false,
        };
        problems.push(Problem {
            raw,
            locations,
            missing,
        });
    }
    (problems, occupied)
}

pub(crate) fn inspect(project: &V, root: &Path) -> Result<Vec<Problem>> {
    let root = root.canonicalize().context("无法读取工程素材根目录")?;
    Ok(inventory(project, &root).0)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Candidate {
    pub(crate) url: String,
    path: PathBuf,
    size: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
}

impl Candidate {
    fn new(root: &Path, path: &Path) -> Result<Self> {
        let url = super::package::relative(root, path)?;
        let FileState::Present(resolved) = file_state(root, &url) else {
            anyhow::bail!("候选文件无法按工程路径读取：{}", path.display());
        };
        ensure!(resolved == path, "候选文件解析不一致");
        let meta = fs::metadata(path)?;
        Ok(Self {
            url,
            path: resolved,
            size: meta.len(),
            modified: meta.modified()?,
            created: meta.created().ok(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Match {
    Ready(Candidate),
    NoMatch,
    Ambiguous(Vec<PathBuf>),
    Conflict(PathBuf),
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) problem: Problem,
    pub(crate) matched: Match,
}

#[derive(Debug)]
pub(crate) struct Plan {
    root: PathBuf,
    pub(crate) directory: PathBuf,
    pub(crate) rows: Vec<Row>,
}

const ENTRY_LIMIT: usize = 30_000;

fn is_reparse_point(meta: &fs::Metadata) -> bool {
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

fn indexed_files(
    directory: &Path,
    names: &BTreeSet<String>,
) -> Result<BTreeMap<String, Vec<PathBuf>>> {
    let mut found = BTreeMap::<String, Vec<PathBuf>>::new();
    let mut dirs = vec![directory.to_owned()];
    let mut count = 0;
    while let Some(dir) = dirs.pop() {
        let meta = fs::symlink_metadata(&dir)?;
        ensure!(meta.is_dir() && !is_reparse_point(&meta), "扫描目录已变更");
        let dir = dir.canonicalize()?;
        ensure!(dir.starts_with(directory), "子目录已移出所选扫描目录");
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            count += 1;
            ensure!(
                count <= ENTRY_LIMIT,
                "目录项超过 {ENTRY_LIMIT} 个，请选更小的目录"
            );
            let ty = entry.file_type()?;
            if ty.is_dir() {
                if !is_reparse_point(&fs::symlink_metadata(entry.path())?) {
                    dirs.push(entry.path());
                }
            } else if ty.is_file()
                && let Some(name) = entry.file_name().to_str().map(str::to_lowercase)
                && names.contains(&name)
                && !is_reparse_point(&fs::symlink_metadata(entry.path())?)
            {
                let path = entry.path().canonicalize()?;
                ensure!(path.starts_with(directory), "候选文件已移出所选扫描目录");
                found.entry(name).or_default().push(path);
            }
        }
    }
    for paths in found.values_mut() {
        paths.sort();
        paths.dedup();
    }
    Ok(found)
}

fn path_tail(path: &str) -> impl Iterator<Item = String> + '_ {
    path.rsplit(['/', '\\'])
        .filter(|part| !part.is_empty() && *part != ".")
        .take_while(|part| *part != ".." && !part.ends_with(':'))
        .map(str::to_lowercase)
}

fn suffix_score(raw: &str, candidate: &Path) -> usize {
    path_tail(raw)
        .zip(path_tail(&candidate.to_string_lossy()))
        .take_while(|(a, b)| a == b)
        .count()
}

impl Plan {
    pub(crate) fn build(project: &V, root: &Path, directory: &Path) -> Result<Self> {
        let root = root.canonicalize().context("无法读取工程素材根目录")?;
        let directory = directory.canonicalize().context("无法定位扫描目录")?;
        ensure!(directory.is_dir(), "请选择素材目录");
        let (problems, occupied) = inventory(project, &root);
        let names: BTreeSet<_> = problems
            .iter()
            .filter(|p| p.missing)
            .filter_map(|p| path_tail(&p.raw).next())
            .collect();
        let files = if names.is_empty() {
            BTreeMap::new()
        } else {
            indexed_files(&directory, &names)?
        };
        let mut claims = BTreeMap::<PathBuf, usize>::new();
        let ranked: Vec<_> = problems
            .into_iter()
            .map(|problem| {
                let mut best = Vec::new();
                let mut score = 0;
                if problem.missing
                    && let Some(paths) = path_tail(&problem.raw).next().and_then(|n| files.get(&n))
                {
                    for path in paths {
                        let current = suffix_score(&problem.raw, path);
                        if current < score {
                            continue;
                        }
                        if current > score {
                            best.clear();
                            score = current;
                        }
                        best.push(path.clone());
                    }
                }
                for path in &best {
                    *claims.entry(path.clone()).or_default() += 1;
                }
                (problem, best)
            })
            .collect();
        let rows = ranked
            .into_iter()
            .map(|(problem, best)| {
                let matched = match best.as_slice() {
                    [] if !problem.missing => Match::Unavailable,
                    [] => Match::NoMatch,
                    [path] if occupied.contains(path) || claims[path] > 1 => {
                        Match::Conflict(path.clone())
                    }
                    [path] => match Candidate::new(&root, path) {
                        Ok(file) => Match::Ready(file),
                        Err(_) => Match::Unavailable,
                    },
                    _ => Match::Ambiguous(best),
                };
                Row { problem, matched }
            })
            .collect();
        Ok(Self {
            root,
            directory,
            rows,
        })
    }

    /// All selected rows are validated again before the first replacement. No file is
    /// copied, renamed or overwritten. The caller owns normal document save/undo.
    pub(crate) fn apply(
        &self,
        project: &mut V,
        root: &Path,
        selected: &BTreeSet<String>,
    ) -> Result<usize> {
        ensure!(!selected.is_empty(), "没有选中可重新定位的素材");
        let fresh = Self::build(project, root, &self.directory)?;
        ensure!(fresh.root == self.root, "工程素材根目录已变更，请重新预览");
        let mut updates = Vec::new();
        for raw in selected {
            let find = |rows: &[Row]| rows.binary_search_by(|r| r.problem.raw.cmp(raw)).ok();
            let row = find(&self.rows)
                .map(|i| &self.rows[i])
                .context("引用不在预览内")?;
            let Match::Ready(file) = &row.matched else {
                anyhow::bail!("不能应用冲突或无匹配的引用：{raw}");
            };
            ensure!(
                find(&fresh.rows).is_some_and(|i| &fresh.rows[i] == row),
                "引用、候选文件或匹配结果已变更：{raw}，请重新预览"
            );
            for location in &row.problem.locations {
                ensure!(
                    project.pointer(location).and_then(V::as_str) == Some(raw),
                    "素材引用已变更，请重新预览"
                );
                updates.push((location, &file.url));
            }
        }
        for (location, url) in &updates {
            *project.pointer_mut(location).expect("checked above") = V::String((*url).clone());
        }
        Ok(updates.len())
    }
}

#[cfg(test)]
mod tests;
