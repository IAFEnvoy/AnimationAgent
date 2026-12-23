//! ZIP/XML project storage. Media remains on disk.
#[path = "geometry.rs"]
mod geometry;
use crate::render::resolve;
use anyhow::{Context, Result, ensure};
use serde_json::{Value as V, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

const PROJECT_FORMAT: u32 = 1;
const MAX_XML: u64 = 128 << 20;
pub(super) const MAX_TOTAL: u64 = 32 << 30;
pub fn native(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("aaproj"))
}
pub(super) fn safe(s: &str) -> Result<()> {
    ensure!(
        s.split('/').all(|part| {
            let name = part.split('.').next().unwrap_or("").to_uppercase();
            !part.is_empty()
                && !part.ends_with(['.', ' '])
                && !part.contains(['\\', ':', '\0', '*', '?', '"', '<', '>', '|'])
                && !matches!(name.as_str(), "CON" | "NUL" | "AUX" | "PRN")
                && !(name.len() == 4
                    && (name.starts_with("COM") || name.starts_with("LPT"))
                    && name.as_bytes()[3].is_ascii_digit())
        }),
        "不安全的工程路径 {s}"
    );
    Ok(())
}

use super::xml;
use rayon::prelude::*;
use sha2::{Digest, Sha256};
pub type Index = BTreeMap<String, V>;
pub fn parent(path: &Path) -> Result<PathBuf> {
    Ok(path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()?)
}
pub fn relative(root: &Path, file: &Path) -> Result<String> {
    let root = root.canonicalize()?;
    let file = file.canonicalize()?;
    let common = root
        .components()
        .zip(file.components())
        .take_while(|(a, b)| a == b)
        .count();
    let up = root.components().count() - common;
    let path = if common >= 2 && up <= 3 {
        let mut p = PathBuf::new();
        for _ in 0..up {
            p.push("..")
        }
        p.extend(file.components().skip(common));
        p
    } else {
        file
    };
    Ok(path
        .to_str()
        .context("素材路径非 UTF-8")?
        .trim_start_matches(r"\\?\")
        .replace('\\', "/"))
}
pub fn visit(v: &mut V, f: &mut impl FnMut(&str) -> Result<String>) -> Result<()> {
    match v {
        V::Object(m) => {
            for (k, c) in m {
                if matches!(
                    k.as_str(),
                    "url"
                        | "audioPath"
                        | "thumbnailPath"
                        | "stillFrameCustomUrl"
                        | "timingAudioPath"
                        | "thumbnail"
                        | "backgroundImage"
                        | "path"
                ) && let Some(s) = c.as_str()
                    && !s.is_empty()
                    && !s.starts_with("data:")
                {
                    *c = V::String(f(s)?);
                } else {
                    visit(c, f)?
                }
            }
        }
        V::Array(a) => {
            for c in a {
                visit(c, f)?
            }
        }
        _ => {}
    }
    Ok(())
}
pub(super) fn side(name: &str) -> Option<String> {
    let p = Path::new(name);
    matches!(
        p.extension()?.to_str()?.to_ascii_lowercase().as_str(),
        "wav" | "mp3" | "flac" | "ogg" | "m4a" | "aac"
    )
    .then(|| {
        p.with_extension("timing.json")
            .to_string_lossy()
            .into_owned()
    })
}
pub fn refs(p: &V, root: Option<&Path>, old: &Index) -> Result<BTreeSet<String>> {
    let mut set = BTreeSet::new();
    visit(&mut p.clone(), &mut |s| {
        set.insert(s.to_owned());
        if let Some(t) = side(s)
            && (old.contains_key(&t) || root.is_some_and(|r| r.join(&t).is_file()))
        {
            set.insert(t);
        }
        Ok(s.to_owned())
    })?;
    Ok(set)
}
pub fn fingerprint(file: &Path) -> Result<V> {
    let mut input = File::open(file)?;
    ensure!(input.metadata()?.is_file(), "无效素材");
    let mut h = Sha256::new();
    let size = io::copy(&mut input, &mut h)?;
    Ok(json!({"size":size,"sha256":format!("{:x}",h.finalize())}))
}
pub fn check(root: &Path, index: &Index) -> Vec<String> {
    index
        .par_iter()
        .filter_map(
            |(s, expected)| match resolve(root, s).and_then(|p| fingerprint(&p)) {
                Ok(actual) if actual == *expected => None,
                Ok(_) => Some(format!("内容已更改 {s}")),
                Err(_) => Some(format!("缺失或无法读取 {s}")),
            },
        )
        .collect()
}
fn entry(zip: &mut ZipArchive<File>, name: &str, budget: &mut u64) -> Result<V> {
    let mut f = zip.by_name(name)?;
    let n = f.size();
    ensure!(n <= *budget, "工程 XML 超限");
    *budget -= n;
    let mut s = String::new();
    (&mut f).take(n + 1).read_to_string(&mut s)?;
    ensure!(s.len() as u64 == n, "XML 长度错误");
    xml::decode(&s)
}
pub fn index(path: &Path) -> Result<Index> {
    crate::bridge::request("project", 1, &path)
}
pub(crate) fn index_local(path: &Path) -> Result<Index> {
    let mut z = ZipArchive::new(File::open(path)?)?;
    let v = entry(&mut z, "references.xml", &mut { MAX_XML })?;
    Ok(serde_json::from_value(v)?)
}
fn scene_name(s: &V) -> Result<String> {
    Ok(format!(
        "scenes/{:x}.xml",
        Sha256::digest(crate::editor::id(s)?.as_bytes())
    ))
}
#[cfg(test)]
pub fn read(path: &Path) -> Result<V> {
    crate::bridge::request("project", 2, &path)
}
pub(crate) fn read_local(path: &Path) -> Result<V> {
    let mut zip = ZipArchive::new(File::open(path)?)?;
    let mut budget = MAX_XML;
    let mut geometry_budget = MAX_XML;
    let mut m = entry(&mut zip, "project.xml", &mut budget)?;
    ensure!(
        m["format"] == "AnimationAgent" && m["version"] == PROJECT_FORMAT,
        "不支持的工程版本"
    );
    let mut p = m["project"].take();
    for ep in p["episodes"].as_array_mut().context("缺少分集")? {
        for s in ep["scenes"].as_array_mut().context("缺少场景")? {
            let mut obj = entry(&mut zip, &scene_name(s)?, &mut budget)?;
            if s["vectorTable"] == true {
                let table = entry(&mut zip, &geometry::name(s)?, &mut budget)?;
                geometry::restore(&mut obj, table, &mut geometry_budget)?;
            }
            ensure!(obj["id"] == s["id"], "场景索引错误");
            *s = obj;
        }
    }
    crate::editor::sync_legacy(&mut p)?;
    Ok(p)
}
pub fn encode<W: Write + io::Seek>(
    out: W,
    p: &V,
    index: &Index,
    mut old: Option<&mut ZipArchive<File>>,
) -> Result<W> {
    let mut zip = ZipWriter::new(out);
    let mut budget = MAX_XML;
    let mut geometry_budget = MAX_XML;
    let mut seen = HashSet::new();
    let mut add = |name: &str, s: String| -> Result<()> {
        ensure!(seen.insert(name.to_owned()), "重复场景");

        budget = budget
            .checked_sub(s.len() as u64)
            .context("工程 XML 超限")?;
        if let Some(z) = old.as_mut()
            && z.index_for_name(name).is_some()
        {
            let mut previous = Vec::new();
            let mut entry = z.by_name(name)?;
            if entry.size() == s.len() as u64 {
                (&mut entry)
                    .take(s.len() as u64 + 1)
                    .read_to_end(&mut previous)?;
            }
            drop(entry);
            if previous == s.as_bytes() {
                zip.raw_copy_file(z.by_name(name)?)?;
                return Ok(());
            }
        }
        zip.start_file(
            name,
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )?;
        zip.write_all(s.as_bytes())?;
        Ok(())
    };
    let mut data = p.clone();
    let mut episodes = data["episodes"].take();
    for e in episodes.as_array_mut().context("缺少分集")? {
        let key = crate::editor::id(e)?.to_owned();
        if data["screenplays"][&key]["scenes"].is_array() {
            data["screenplays"][&key]["scenes"] = json!([]);
        }
        // Encode independent scenes in bounded batches. ZIP publication stays ordered.
        for batch in e["scenes"]
            .as_array_mut()
            .context("缺少场景")?
            .chunks_mut(8)
        {
            let mut tables = vec![];
            for s in batch.iter_mut() {
                let table = geometry::split(s, &mut geometry_budget)?;
                tables.push(table.is_some());
                if let Some(text) = table {
                    add(&geometry::name(s)?, text)?;
                }
            }
            let encoded = batch.par_iter().map(xml::encode).collect::<Vec<_>>();
            for ((s, text), has_table) in batch.iter_mut().zip(encoded).zip(tables) {
                add(&scene_name(s)?, text)?;
                *s = json!({"id":s["id"]});
                if has_table {
                    s["vectorTable"] = json!(true);
                }
            }
        }
    }
    data["episodes"] = episodes;
    add(
        "project.xml",
        xml::encode(&json!({"format":"AnimationAgent","version":PROJECT_FORMAT,"project":data})),
    )?;
    add("references.xml", xml::encode(&serde_json::to_value(index)?))?;
    Ok(zip.finish()?)
}
pub fn write(path: &Path, p: &V, source: Option<&Path>, replace: bool) -> Result<()> {
    crate::bridge::request("project", 3, &(path, p, source, replace))
}
pub(crate) fn write_local(path: &Path, p: &V, source: Option<&Path>, replace: bool) -> Result<()> {
    let root = parent(path)?;
    let mut data = p.clone();
    if let Some(src) = source {
        visit(&mut data, &mut |s| relative(&root, &resolve(src, s)?))?;
    }
    let old = if replace {
        index_local(path)?
    } else {
        Index::new()
    };
    let names = refs(&data, Some(&root), &old)?;
    let files: Index = names
        .into_par_iter()
        .map(|name| {
            let info = match old.get(&name) {
                Some(v) => v.clone(),
                None => fingerprint(&resolve(&root, &name)?)?,
            };
            Ok((name, info))
        })
        .collect::<Result<_>>()?;
    persist_local(path, &data, &files, replace)
}
pub fn persist(path: &Path, p: &V, files: &Index, replace: bool) -> Result<()> {
    crate::bridge::request("project", 4, &(path, p, files, replace))
}
pub(crate) fn persist_local(path: &Path, p: &V, files: &Index, replace: bool) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(parent(path)?)?;
    let mut old = if replace {
        Some(ZipArchive::new(File::open(path)?)?)
    } else {
        None
    };
    encode(temp.as_file_mut(), p, files, old.as_mut())?.sync_all()?;
    drop(old);
    if replace {
        temp.persist(path)?;
    } else {
        temp.persist_noclobber(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod format_tests {
    use super::*;

    #[test]
    fn all_shipped_projects_use_first_format_and_resolve_plugins() -> Result<()> {
        let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let registry = crate::effects::Registry::scan(None);
        let mut count = 0;
        for item in std::fs::read_dir(examples)? {
            let file = item?.path();
            if !native(&file) {
                continue;
            }
            let project = read_local(&file).with_context(|| file.display().to_string())?;
            ensure!(project["meta"]["version"] == "1.0.0", "{}", file.display());
            registry
                .check(&project)
                .with_context(|| file.display().to_string())?;
            count += 1;
        }
        ensure!(count >= 7, "缺少内置工程样例");
        Ok(())
    }

    #[test]
    fn reject_pre_release_container_before_reading_scene_data() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("unsupported.aaproj");
        let mut zip = ZipWriter::new(File::create(&file)?);
        zip.start_file("project.xml", SimpleFileOptions::default())?;
        let header = json!({"format":"AnimationAgent", "version":2, "project":{"episodes":[]}});
        zip.write_all(xml::encode(&header).as_bytes())?;
        drop(zip.finish()?);
        assert!(
            read_local(&file)
                .unwrap_err()
                .to_string()
                .contains("不支持的工程版本")
        );
        Ok(())
    }
}
