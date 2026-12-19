//! Three-way integration of an immutable delta snapshot into a live document.
use super::{
    document::Document,
    editor,
    package::{self as pkg, Index},
    xml,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};
use zip::ZipArchive;

mod tree;
use tree::combine;

type Names = BTreeMap<String, String>;
fn normalize(mut data: V, index: &Index) -> Result<(V, Names)> {
    // The legacy screenplay mirrors episode scenes. Never merge it a second time.
    for e in data["episodes"].as_array().context("缺少分集")?.clone() {
        let id = editor::id(&e)?;
        if data["screenplays"][id]["scenes"].is_array() {
            data["screenplays"][id]["scenes"] = json!([]);
        }
    }
    // Identical bytes can still represent distinct linked originals. Keep those aliases separate.
    let mut tokens = Names::new();
    let mut counts = BTreeMap::new();
    for (name, info) in index {
        let side = pkg::side(name).and_then(|s| index.get(&s));
        let ext = Path::new(name)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let token = format!(
            "{:x}",
            Sha256::digest(xml::encode(&json!([info, side, ext])))
        );
        *counts.entry(token.clone()).or_insert(0usize) += 1;
        tokens.insert(name.clone(), token);
    }
    let mut names = Names::new();
    pkg::visit(&mut data, &mut |name| {
        let mut token = tokens
            .get(name)
            .with_context(|| format!("缺少素材记录 {name}"))?
            .clone();
        if counts[&token] > 1 {
            let portable = super::share::portable(name)?;
            token = format!("{:x}", Sha256::digest(format!("{token}/{portable}")));
        }
        names
            .entry(token.clone())
            .or_insert_with(|| name.to_owned());
        Ok(token)
    })?;
    Ok((data, names))
}
pub(super) fn baseline(path: &Path, index: &Index) -> Result<String> {
    let (p, _) = normalize(editor::load(path)?, index)?;
    Ok(xml::encode(
        &json!({"version":1,"root":tree::snapshot(&p,"project")}),
    ))
}
pub fn embedded(path: &Path) -> Result<bool> {
    Ok(ZipArchive::new(File::open(path)?)?
        .index_for_name("ancestor.xml")
        .is_some())
}
fn ancestor(z: &mut ZipArchive<File>, fallback: Option<&Path>) -> Result<V> {
    let text = if z.index_for_name("ancestor.xml").is_some() {
        let mut s = String::new();
        let max = 128 << 20;
        ensure!(
            z.by_name("ancestor.xml")?
                .take(max + 1)
                .read_to_string(&mut s)?
                <= max as usize,
            "基准信息过大"
        );
        s
    } else {
        let path = fallback.context("需要生成差量时使用的共同基准工程")?;
        baseline(path, &pkg::index(path)?)?
    };
    let mut v = xml::decode(&text)?;
    ensure!(
        v["version"] == 1 && v["root"]["fields"]["episodes"].is_object(),
        "无效合并基准"
    );
    Ok(v["root"].take())
}

pub struct Conflict {
    pub kind: String,
    pub local: String,
    pub incoming: String,
}
pub struct Report {
    pub conflicts: usize,
    pub copied: usize,
    pub changed: bool,
}

fn copy_blob(
    z: &mut ZipArchive<File>,
    info: &V,
    out: &Path,
    budget: &mut u64,
    available: &BTreeMap<String, PathBuf>,
) -> Result<()> {
    let hash = info["sha256"].as_str().context("素材缺少 SHA-256")?;
    let size = info["size"].as_u64().context("素材缺少大小")?;
    *budget = budget.checked_sub(size).context("合并素材超过容量限制")?;
    let key = format!("media/{hash}");
    let src: Box<dyn Read + '_> = if z.index_for_name(&key).is_some() {
        Box::new(z.by_name(&key)?)
    } else {
        Box::new(File::open(available.get(hash).context(
            "本地缺少差量依赖，请选择保留原素材的基准工程或请求完整包",
        )?)?)
    };
    let mut f = File::create_new(out)?;
    ensure!(
        io::copy(&mut src.take(size + 1), &mut f)? == size,
        "素材大小异常"
    );
    f.sync_all()?;
    drop(f);
    ensure!(pkg::fingerprint(out)? == *info, "合并素材 SHA-256 校验失败");
    Ok(())
}

pub fn apply(
    doc: &mut Document,
    pack: &Path,
    fallback: Option<&Path>,
    mut choose: impl FnMut(Conflict) -> Result<bool>,
    find_media: impl FnOnce() -> Option<PathBuf>,
) -> Result<Report> {
    ensure!(pkg::native(&doc.path) && !doc.dirty(), "请先保存原生工程");
    let mut zip = ZipArchive::new(File::open(pack)?)?;
    let base = ancestor(&mut zip, fallback)?;
    let temp = tempfile::Builder::new().suffix(".aaproj").tempfile()?;
    let max = 160 << 20;
    ensure!(
        io::copy(
            &mut zip.by_name("project.aaproj")?.take(max + 1),
            &mut temp.as_file()
        )? <= max,
        "分享工程过大"
    );
    let remote_files = pkg::index(temp.path())?;
    for path in remote_files.keys() {
        pkg::safe(path)?;
    }
    let remote_data = editor::load(temp.path())?;
    ensure!(
        pkg::refs(&remote_data, None, &remote_files)?
            .into_iter()
            .eq(remote_files.keys().cloned()),
        "素材清单与分享工程不匹配"
    );
    let (remote, incoming) = normalize(remote_data, &remote_files)?;
    let local_files = pkg::index(&doc.path)?;
    let root = doc.root().to_owned();
    let (local, mut names) = normalize(doc.p.clone(), &local_files)?;
    let original = &base["fields"]["episodes"]["order"];
    if let Some(ids) = original.as_array()
        && !ids.is_empty()
    {
        ensure!(
            ids.iter().any(|id| local["episodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["id"] == *id)),
            "当前工程与基准没有共同分集，请核对工程"
        );
    }
    let mut report = Report {
        conflicts: 0,
        copied: 0,
        changed: false,
    };
    let mut result = combine(
        &base,
        Some(&local),
        Some(&remote),
        "project",
        "工程",
        &mut |decision| {
            report.conflicts += 1;
            choose(decision)
        },
    )?
    .context("不能删除整个工程")?;
    tree::restore_dependencies(&mut result, &local, &remote)?;
    let mut available = BTreeMap::new();
    let mut missing = BTreeSet::new();
    for (name, v) in &local_files {
        let Ok(src) = crate::render::resolve(&root, name) else {
            missing.insert(name.clone());
            continue;
        };
        ensure!(
            pkg::fingerprint(&src)? == *v,
            "本地素材已变化，请先核对指纹 {name}"
        );
        available.insert(v["sha256"].as_str().context("缺少指纹")?.to_owned(), src);
    }
    let originals = names.clone();
    names.retain(|_, s| {
        !missing.contains(s) && !pkg::side(s).is_some_and(|side| missing.contains(&side))
    });
    let resolve_source = |token: &str| -> Result<(&str, &Index)> {
        if let Some(s) = incoming.get(token) {
            Ok((s, &remote_files))
        } else {
            Ok((originals.get(token).context("未知素材引用")?, &local_files))
        }
    };
    let mut needs_media = false;
    pkg::visit(&mut result, &mut |token| {
        if !names.contains_key(token) {
            let (source, index) = resolve_source(token)?;
            for info in
                std::iter::once(&index[source]).chain(pkg::side(source).and_then(|s| index.get(&s)))
            {
                let hash = info["sha256"].as_str().context("缺少指纹")?;
                needs_media |= !available.contains_key(hash)
                    && zip.index_for_name(&format!("media/{hash}")).is_none();
            }
        }
        Ok(token.to_owned())
    })?;
    let extra = if needs_media && fallback.is_none() {
        find_media()
    } else {
        None
    };
    if let Some(path) = fallback.or(extra.as_deref()) {
        let dir = pkg::parent(path)?;
        for (name, info) in pkg::index(path)? {
            if let Ok(file) = crate::render::resolve(&dir, &name) {
                available
                    .entry(info["sha256"].as_str().context("无效指纹")?.to_owned())
                    .or_insert(file);
            }
        }
    }
    // A fresh directory is rolled back on cancellation, bad media, stale edits or failed publication.
    let stage = tempfile::Builder::new()
        .prefix("merge-")
        .tempdir_in(&root)?;
    let mut remaining = pkg::MAX_TOTAL;
    pkg::visit(&mut result, &mut |token| {
        if let Some(name) = names.get(token) {
            return Ok(name.clone());
        }
        let (source, index) = resolve_source(token)?;
        let leaf = Path::new(source).file_name().context("无效素材名")?;
        let dest = stage.path().join(token).join(leaf);
        fs::create_dir_all(dest.parent().unwrap())?;
        copy_blob(&mut zip, &index[source], &dest, &mut remaining, &available)?;
        report.copied += 1;
        if let Some(side) = pkg::side(source)
            && let Some(info) = index.get(&side)
        {
            copy_blob(
                &mut zip,
                info,
                &dest.with_extension("timing.json"),
                &mut remaining,
                &available,
            )?;
            report.copied += 1;
        }
        let name = pkg::relative(&root, &dest)?;
        names.insert(token.to_owned(), name.clone());
        Ok(name)
    })?;
    editor::sync_legacy(&mut result)?;
    if result == doc.p {
        return Ok(report);
    }
    let mut ids = BTreeSet::new();
    for scene in editor::scenes(&result) {
        ensure!(
            ids.insert(editor::id(scene)?),
            "同一场景被移至不同分集，未写入工程"
        );
        ensure!(
            scene["setup"].is_object() && scene["script"].is_array(),
            "场景格式错误"
        );
    }
    let _guard = editor::lock(&doc.path)?;
    ensure!(
        editor::load(&doc.path)? == doc.p && pkg::index(&doc.path)? == local_files,
        "处理冲突期间工程被修改，请刷新后重试"
    );
    pkg::write(&doc.path, &result, None, true)?;
    if report.copied > 0 {
        let _ = stage.keep();
    }
    doc.install_merge(result);
    report.changed = true;
    Ok(report)
}
