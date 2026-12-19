//! Portable snapshots. Missing blobs in a delta must be supplied by a verified local baseline.
use super::package::{self as pkg, Index, MAX_TOTAL};
use anyhow::{Context, Result, ensure};
use serde_json::Value as V;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::{self, Cursor, Read, Write},
    path::{Path, PathBuf},
};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

pub fn portable(name: &str) -> Result<String> {
    let name = name.replace('\\', "/");
    let name = name.strip_prefix("./").unwrap_or(&name);
    if pkg::safe(name).is_ok() {
        return Ok(name.into());
    }
    let path = Path::new(name);
    let file = path
        .file_name()
        .and_then(|s| s.to_str())
        .context("无效素材名")?;
    pkg::safe(file)?;
    let dir = path.parent().context("无效路径")?.to_string_lossy();
    Ok(format!(
        "external/{:x}/{file}",
        Sha256::digest(dir.as_bytes())
    ))
}
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Plan {
    #[serde(skip)]
    project: Vec<u8>,
    ancestor: Option<String>,
    blobs: BTreeMap<String, (PathBuf, u64)>,
    reused: usize,
    pub sources: Vec<String>,
}
fn key(v: &V) -> Result<(&str, u64)> {
    let hash = v["sha256"].as_str().context("缺少哈希")?;
    ensure!(
        hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "哈希格式错误"
    );
    Ok((hash, v["size"].as_u64().context("缺少大小")?))
}
impl Plan {
    pub fn new(path: &Path, base: Option<&Path>) -> Result<Self> {
        let mut plan: Option<Self> = None;
        let mut project = None;
        crate::bridge::invoke("project", 6, &(path, base), |tag, bytes| {
            match tag {
                0 => plan = Some(serde_json::from_slice(bytes)?),
                1 => project = Some(bytes.to_vec()),
                _ => anyhow::bail!("打包计划数据错误"),
            }
            Ok(())
        })?;
        let mut plan = plan.context("缺少打包计划")?;
        plan.project = project.context("缺少打包工程")?;
        Ok(plan)
    }
    fn prepare(path: &Path, base: Option<&Path>) -> Result<Self> {
        let root = pkg::parent(path)?;
        let mut data = crate::editor::load_local(path)?;
        let files = pkg::index_local(path)?;
        ensure!(
            pkg::refs(&data, None, &files)?
                .into_iter()
                .eq(files.keys().cloned()),
            "素材清单与工程不符"
        );
        if let Some(path) = base {
            ensure!(pkg::native(path), "请选择基准 .aaproj");
        }
        let known = base.map(pkg::index_local).transpose()?.unwrap_or_default();
        let hashes = known.values().map(key).collect::<Result<HashSet<_>>>()?;
        let mut plan = Self {
            project: vec![],
            ancestor: base
                .map(|p| super::merge::baseline(p, &known))
                .transpose()?,
            blobs: BTreeMap::new(),
            reused: 0,
            sources: vec![],
        };
        let mut bundled = Index::new();
        let mut total = 0u64;
        let changes = pkg::check(&root, &files);
        ensure!(
            changes.is_empty(),
            "请核对并更新素材指纹\n{}",
            changes.join("\n")
        );
        for (name, v) in files {
            let (hash, size) = key(&v)?;
            total = total.checked_add(size).context("容量溢出")?;
            ensure!(total <= MAX_TOTAL, "素材超出 32 GiB");
            let src = crate::render::resolve(&root, &name)?;
            if hashes.contains(&(hash, size)) {
                plan.reused += 1;
            } else {
                plan.sources.push(src.display().to_string());
                plan.blobs.insert(hash.to_owned(), (src, size));
            }
            ensure!(
                bundled.insert(portable(&name)?, v).is_none(),
                "打包路径重复"
            );
        }
        pkg::visit(&mut data, &mut portable)?;
        plan.project = pkg::encode(Cursor::new(Vec::new()), &data, &bundled, None)?.into_inner();
        Ok(plan)
    }
    pub fn summary(&self) -> String {
        let count = self.blobs.len() as u64;
        let size = self.project.len() as u64
            + self.ancestor.as_ref().map_or(0,|s|s.len() as u64+76+2*"ancestor.xml".len() as u64)
            + self.blobs.values().map(|v| v.1).sum::<u64>()
            // Stored ZIP entries have 76 bytes of headers plus two copies of each name.
            + count * (76 + 2 * (6 + 64))
            + 76 + 2 * "project.aaproj".len() as u64 + 22;
        format!(
            "预计 {:.3} MiB（约 {size} 字节） · 发送 {count} 份素材 · 复用 {} 个引用",
            size as f64 / 1048576.,
            self.reused
        )
    }
    pub fn write(mut self, path: &Path) -> Result<()> {
        // Append metadata to the existing ZIP buffer. Never marshal media bytes as JSON.
        let mut bytes = std::mem::take(&mut self.project);
        let size = bytes.len() as u64;
        serde_json::to_writer(&mut bytes, &(path, self))?;
        bytes.extend_from_slice(&size.to_le_bytes());
        crate::bridge::invoke_bytes("project", 7, &bytes, |_, _| Ok(()))
    }
    fn publish(self, path: &Path) -> Result<()> {
        ensure!(
            path.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("aapack")),
            "请选择 .aapack"
        );
        let mut temp = tempfile::NamedTempFile::new_in(pkg::parent(path)?)?;
        let mut z = ZipWriter::new(temp.as_file_mut());
        let opt = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        z.start_file("project.aaproj", opt)?;
        z.write_all(&self.project)?;
        if let Some(text) = self.ancestor {
            z.start_file("ancestor.xml", opt)?;
            z.write_all(text.as_bytes())?;
        }
        for (hash, (path, size)) in self.blobs {
            z.start_file(
                format!("media/{hash}"),
                opt.large_file(size >= u32::MAX as u64),
            )?;
            let mut file = File::open(path)?;
            let mut h = Sha256::new();
            let mut buf = [0u8; 65536];
            let mut total = 0;
            loop {
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                total += n as u64;
                ensure!(total <= size, "打包期间素材变大");
                h.update(&buf[..n]);
                z.write_all(&buf[..n])?;
            }
            ensure!(
                total == size && format!("{:x}", h.finalize()) == hash,
                "打包期间素材变化"
            );
        }
        z.finish()?.sync_all()?;
        temp.persist_noclobber(path)?;
        Ok(())
    }
}
pub fn unpack(path: &Path, dest: &Path, base: Option<&Path>) -> Result<PathBuf> {
    crate::bridge::request("project", 8, &(path, dest, base))
}
fn extract(path: &Path, dest: &Path, base: Option<&Path>) -> Result<PathBuf> {
    ensure!(!dest.exists(), "请使用新目录");
    let tmp = tempfile::tempdir_in(pkg::parent(dest)?)?;
    let project = tmp.path().join("project.aaproj");
    let mut z = ZipArchive::new(File::open(path)?)?;
    let mut project_file = File::create_new(&project)?;
    let max = 160 << 20;
    ensure!(
        io::copy(
            &mut z.by_name("project.aaproj")?.take(max + 1),
            &mut project_file
        )? <= max,
        "工程过大"
    );
    drop(project_file);
    let files = pkg::index_local(&project)?;
    let data = crate::editor::load_local(&project)?;
    ensure!(
        pkg::refs(&data, None, &files)?
            .into_iter()
            .eq(files.keys().cloned()),
        "分享包引用不匹配"
    );
    let required = files.values().map(key).collect::<Result<HashSet<_>>>()?;
    let mut local = BTreeMap::new();
    if let Some(path) = base {
        let root = pkg::parent(path)?;
        for (name, v) in pkg::index_local(path)? {
            if required.contains(&key(&v)?)
                && let Ok(file) = crate::render::resolve(&root, &name)
                && pkg::fingerprint(&file)? == v
            {
                local.insert(key(&v)?.0.to_owned(), file);
            }
        }
    }
    let mut budget = MAX_TOTAL;
    for (name, v) in files {
        pkg::safe(&name)?;
        let target = tmp.path().join(&name);
        let (hash, size) = key(&v)?;
        budget = budget.checked_sub(size).context("素材超出 32 GiB")?;
        fs::create_dir_all(target.parent().unwrap())?;
        let mut out = File::create_new(&target)?;
        let blob = format!("media/{hash}");
        let mut input: Box<dyn Read + '_> = if z.index_for_name(&blob).is_some() {
            Box::new(z.by_name(&blob)?)
        } else {
            Box::new(File::open(
                local
                    .get(hash)
                    .with_context(|| format!("差量包需要匹配的基准素材 {name}"))?,
            )?)
        };
        ensure!(
            io::copy(&mut input.by_ref().take(size + 1), &mut out)? == size,
            "长度不符 {name}"
        );
        drop(out);
        ensure!(pkg::fingerprint(&target)? == v, "哈希不符 {name}");
    }
    fs::rename(tmp.path(), dest)?;
    Ok(dest.join("project.aaproj"))
}
pub fn needs_base(path: &Path) -> Result<bool> {
    crate::bridge::request("project", 9, &path)
}
fn check_base(path: &Path) -> Result<bool> {
    let mut z = ZipArchive::new(File::open(path)?)?;
    let mut p = tempfile::NamedTempFile::new()?;
    let max = 160 << 20;
    ensure!(
        io::copy(&mut z.by_name("project.aaproj")?.take(max + 1), &mut p)? <= max,
        "工程过大"
    );
    for v in pkg::index_local(p.path())?.values() {
        if z.index_for_name(&format!("media/{}", key(v)?.0)).is_none() {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn dispatch(op: u32, input: &[u8], sink: &mut crate::bridge::Sink<'_>) -> Result<()> {
    use crate::bridge::reply;
    match op {
        6 => {
            let (path, base): (PathBuf, Option<PathBuf>) = serde_json::from_slice(input)?;
            let plan = Plan::prepare(&path, base.as_deref())?;
            sink(1, &plan.project)?;
            reply(sink, &plan)
        }
        7 => {
            let (body, len) = input
                .split_at_checked(input.len().checked_sub(8).context("无效打包请求")?)
                .context("缺少长度")?;
            let (zip, metadata) = body
                .split_at_checked(usize::try_from(u64::from_le_bytes(len.try_into()?))?)
                .context("无效打包长度")?;
            let (path, mut plan): (PathBuf, Plan) = serde_json::from_slice(metadata)?;
            plan.project = zip.to_vec();
            plan.publish(&path)
        }
        8 => {
            let (path, dest, base): (PathBuf, PathBuf, Option<PathBuf>) =
                serde_json::from_slice(input)?;
            reply(sink, &extract(&path, &dest, base.as_deref())?)
        }
        9 => reply(
            sink,
            &check_base(&serde_json::from_slice::<PathBuf>(input)?)?,
        ),
        _ => anyhow::bail!("未知分享请求"),
    }
}
