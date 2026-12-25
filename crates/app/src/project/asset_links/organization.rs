//! Project media statistics and conservative cleanup of local library entries.
use super::{FileState, escape, file_state, visit};
use crate::project::package;
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

const CATEGORIES: [(&str, &str); 4] = [
    ("props", "道具"),
    ("backgrounds", "背景"),
    ("sounds", "音效"),
    ("musics", "配乐"),
];

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Key {
    field: &'static str,
    pub id: String,
}

pub(crate) struct Entry {
    pub key: Key,
    pub category: &'static str,
    pub name: String,
    pub references: BTreeSet<String>,
    pub removable: bool,
}

#[derive(Default)]
pub(crate) struct Stats {
    pub pointers: usize,
    pub paths: usize,
    pub internal: usize,
    pub internal_bytes: u64,
    pub external: usize,
    pub external_bytes: u64,
    pub missing: usize,
    pub unavailable: usize,
    pub companions: usize,
}

pub(crate) struct Report {
    pub stats: BTreeMap<&'static str, Stats>,
    pub entries: Vec<Entry>,
}

fn kind(path: &str) -> &'static str {
    if path.to_ascii_lowercase().ends_with(".timing.json") {
        return "时间文件";
    }
    match Path::new(path)
        .extension()
        .and_then(|part| part.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "png" | "jpeg" | "jpg" | "webp" | "gif" | "svg" | "bmp" | "tif" | "tiff" | "avif" => "图片",
        "wav" | "mp3" | "flac" | "ogg" | "m4a" | "aac" | "opus" | "aiff" => "音频",
        "mp4" | "mov" | "webm" | "mkv" | "avi" | "m4v" => "视频",
        _ => "其他",
    }
}

fn normalized(raw: &str) -> String {
    let raw = raw.replace('\\', "/");
    let raw = raw.trim_start_matches("./");
    if cfg!(windows) {
        raw.to_lowercase()
    } else {
        raw.to_owned()
    }
}

fn mentions(value: &Value, at: &str, found: &mut impl FnMut(&str, &str, bool)) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                let next = format!("{at}/{}", escape(key));
                found(key, &next, true);
                mentions(child, &next, found);
            }
        }
        Value::Array(list) => {
            for (index, child) in list.iter().enumerate() {
                mentions(child, &format!("{at}/{index}"), found);
            }
        }
        Value::String(text) => found(text, at, false),
        _ => {}
    }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum MediaKey {
    File(PathBuf),
    Unresolved(String),
}

pub(crate) fn scan(project: &Value, root: &Path, index: &package::Index) -> Result<Report> {
    let root = if root.as_os_str().is_empty() {
        Path::new(".")
    } else {
        root
    };
    let root = root.canonicalize().context("无法读取工程素材根目录")?;
    let mut raw_paths = BTreeMap::<String, usize>::new();
    visit(project, "", &mut |_, raw| {
        *raw_paths.entry(raw.to_owned()).or_default() += 1;
    });
    let companions: BTreeSet<_> = raw_paths
        .keys()
        .filter_map(|raw| package::side(raw))
        .filter(|side| !raw_paths.contains_key(side))
        .filter(|side| {
            index.contains_key(side) || matches!(file_state(&root, side), FileState::Present(_))
        })
        .collect();
    raw_paths.extend(companions.into_iter().map(|path| (path, 0)));

    let mut stats = BTreeMap::<_, Stats>::new();
    let mut seen = BTreeSet::new();
    let mut file_keys = BTreeMap::new();
    let mut aliases = BTreeMap::<_, BTreeSet<_>>::new();
    for (raw, pointers) in raw_paths {
        let state = file_state(&root, &raw);
        let category = match &state {
            FileState::Present(path) => kind(&path.to_string_lossy()),
            _ => kind(&raw),
        };
        let row = stats.entry(category).or_default();
        row.paths += 1;
        row.pointers += pointers;
        if pointers == 0 {
            row.companions += 1;
        }
        let normalized = normalized(&raw);
        let key = match state {
            FileState::Present(path) => match fs::metadata(&path) {
                Ok(meta) if meta.is_file() => {
                    if seen.insert(path.clone()) {
                        if path.starts_with(&root) {
                            row.internal += 1;
                            row.internal_bytes = row.internal_bytes.saturating_add(meta.len());
                        } else {
                            row.external += 1;
                            row.external_bytes = row.external_bytes.saturating_add(meta.len());
                        }
                    }
                    MediaKey::File(path)
                }
                _ => {
                    row.unavailable += 1;
                    MediaKey::Unresolved(normalized.clone())
                }
            },
            FileState::Missing => {
                row.missing += 1;
                MediaKey::Unresolved(normalized.clone())
            }
            FileState::Unavailable => {
                row.unavailable += 1;
                MediaKey::Unresolved(normalized.clone())
            }
        };
        aliases.entry(normalized).or_default().insert(key.clone());
        file_keys.insert(raw, key);
    }

    let mut ids = BTreeMap::<_, Vec<String>>::new();
    let mut entries = Vec::new();
    for (field, category) in CATEGORIES {
        let Some(items) = project["assets"][field].as_array() else {
            continue;
        };
        for (i, item) in items.iter().enumerate() {
            let id = item["id"].as_str().unwrap_or_default();
            let owner = format!("/assets/{field}/{i}");
            let mut files = BTreeSet::new();
            visit(item, &owner, &mut |_, raw| {
                files.insert(&file_keys[raw]);
            });
            if !id.trim().is_empty() {
                ids.entry(id).or_default();
            }
            entries.push((
                Entry {
                    key: Key {
                        field,
                        id: id.to_owned(),
                    },
                    category,
                    name: item["name"].as_str().unwrap_or_default().to_owned(),
                    references: BTreeSet::new(),
                    removable: !id.trim().is_empty(),
                },
                owner,
                files,
            ));
        }
    }

    let mut file_mentions = BTreeMap::<&MediaKey, Vec<String>>::new();
    mentions(project, "", &mut |text, at, is_key| {
        if let Some(hits) = ids.get_mut(text) {
            hits.push(at.to_owned());
        }
        if !is_key
            && !text.starts_with("data:")
            && let Some(keys) = aliases.get(&normalized(text))
        {
            for key in keys {
                file_mentions.entry(key).or_default().push(at.to_owned());
            }
        }
    });
    let entries = entries
        .into_iter()
        .map(|(mut row, owner, files)| {
            let own_id = format!("{owner}/id");
            let inside = format!("{owner}/");
            let id_hits = ids.get(row.key.id.as_str()).into_iter().flatten();
            let file_hits = files.into_iter().flat_map(|key| {
                let inside = &inside;
                file_mentions
                    .get(key)
                    .into_iter()
                    .flatten()
                    .filter(move |at| !at.starts_with(inside))
            });
            // A bounded preview is sufficient to prove an entry is in use.
            row.references.extend(
                id_hits
                    .filter(|at| *at != &own_id)
                    .chain(file_hits)
                    .take(16)
                    .cloned(),
            );
            row.removable &= row.references.is_empty();
            row
        })
        .collect();
    Ok(Report { stats, entries })
}

pub(crate) fn clean(project: &mut Value, root: &Path, selected: &BTreeSet<Key>) -> Result<usize> {
    ensure!(!selected.is_empty(), "请先选择条目");
    let allowed: BTreeSet<_> = scan(project, root, &package::Index::new())?
        .entries
        .into_iter()
        .filter(|entry| entry.removable)
        .map(|entry| entry.key)
        .collect();
    ensure!(
        selected.is_subset(&allowed),
        "所选条目已变更或存在引用，请重新检查"
    );
    let assets = project.get_mut("assets").context("工程没有素材库")?;
    for (field, _) in CATEGORIES {
        let ids: BTreeSet<_> = selected
            .iter()
            .filter(|key| key.field == field)
            .map(|key| key.id.as_str())
            .collect();
        if !ids.is_empty()
            && let Some(items) = assets.get_mut(field).and_then(Value::as_array_mut)
        {
            items.retain(|item| !item["id"].as_str().is_some_and(|id| ids.contains(id)));
        }
    }
    Ok(selected.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn statistics_count_pointers_and_deduplicate_resolved_files() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        fs::create_dir(&root)?;
        fs::write(root.join("img.png"), b"123")?;
        fs::write(root.join("speech.wav"), b"12")?;
        fs::write(root.join("speech.timing.json"), b"1")?;
        fs::write(temp.path().join("external.png"), b"1234")?;
        let p = json!({"files":[
            {"url":"img.png"},{"url":"./img.png"},{"url":"img.png"},
            {"url":"../external.png"},{"url":"missing.png"},
            {"url":"https://example.invalid/a.png"},
            {"url":"data:image/png;base64,AA=="},
            {"audioPath":"speech.wav"},{"audioPath":"lost.wav"}
        ]});
        let index = package::Index::from([("lost.timing.json".into(), Value::Null)]);
        let report = scan(&p, &root, &index)?;
        let images = &report.stats["图片"];
        assert_eq!((images.paths, images.pointers), (5, 6));
        assert_eq!((images.internal, images.internal_bytes), (1, 3));
        assert_eq!((images.external, images.external_bytes), (1, 4));
        assert_eq!((images.missing, images.unavailable), (1, 1));
        let timing = &report.stats["时间文件"];
        assert_eq!(
            (
                timing.companions,
                timing.pointers,
                timing.internal,
                timing.missing
            ),
            (2, 0, 1, 1)
        );
        Ok(())
    }

    #[test]
    fn cleanup_protects_nested_paths_refs_extension_keys_and_duplicate_ids() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        fs::write(root.join("face.png"), b"frame")?;
        fs::write(root.join("free.png"), b"keep this file")?;
        let mut p = json!({
            "assets": {
                "props": [{"id":"nested","frames":[{"url":"face.png"}]},
                    {"id":"free","url":"free.png"},{"id":"duplicate"},{"id":"duplicate"}],
                "backgrounds":[{"id":"dynamic"}], "musics":[{"id":"score"}]
            },
            "sceneTemplates":[{"objects":[{"url":"./face.png"}]}],
            "plugin":{"dynamic":true},
            "episodes":[{"bgmTracks":[{"assetId":"score"}]}]
        });
        let report = scan(&p, root, &Default::default())?;
        assert!(
            report
                .entries
                .iter()
                .any(|row| row.references.contains("/sceneTemplates/0/objects/0/url"))
        );
        let selected: BTreeSet<_> = report
            .entries
            .iter()
            .filter(|entry| entry.removable)
            .map(|entry| entry.key.clone())
            .collect();
        assert_eq!(
            selected
                .iter()
                .map(|key| key.id.as_str())
                .collect::<Vec<_>>(),
            ["free"]
        );
        assert_eq!(clean(&mut p, root, &selected)?, 1);
        assert_eq!(p["assets"]["props"].as_array().unwrap().len(), 3);
        assert!(p["assets"].get("sounds").is_none());
        assert_eq!(fs::read(root.join("free.png"))?, b"keep this file");
        Ok(())
    }

    #[test]
    fn cleanup_rejects_an_entire_stale_selection() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let mut p = json!({"assets":{"props":[{"id":"one"}],"sounds":[{"id":"two"}]}});
        let report = scan(&p, root, &Default::default())?;
        let selected = report.entries.into_iter().map(|entry| entry.key).collect();
        p["sceneTemplates"] = json!([{"objects":[{"refId":"two"}]}]);
        let before = p.clone();
        assert!(clean(&mut p, root, &selected).is_err());
        assert_eq!(p, before);
        Ok(())
    }
}
