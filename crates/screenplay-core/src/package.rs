//! `.aascript` ZIP/XML container. Never use a filesystem path from an entry.
use crate::artifact::*;
use crate::document::{Aascript, EXTENSION, FORMAT, VERSION, sha256_file, validate_package_format};
use crate::validation;
use aa_typed_xml as xml;
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

pub const MAX_XML_ENTRY: u64 = 64 << 20;
pub const MAX_XML_TOTAL: u64 = 128 << 20;
pub const MAX_ENTRIES: usize = 20_000;

const FIXED: [&str; 8] = [
    "script.xml",
    "bible.xml",
    "entities.xml",
    "relations.xml",
    "plot.xml",
    "ledger.xml",
    "sources.xml",
    "references.xml",
];

#[derive(Clone, Copy, Debug)]
pub struct ReadLimits {
    pub max_entry: u64,
    pub max_total: u64,
    pub max_entries: usize,
}

impl Default for ReadLimits {
    fn default() -> Self {
        Self {
            max_entry: MAX_XML_ENTRY,
            max_total: MAX_XML_TOTAL,
            max_entries: MAX_ENTRIES,
        }
    }
}

pub fn check_version(version: u32) -> Result<()> {
    ensure!(
        version == VERSION,
        "不支持的剧本格式版本 {}，当前支持 {}",
        version,
        VERSION
    );
    Ok(())
}

pub fn is_script_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case(EXTENSION))
}

fn safe_part(part: &str) -> bool {
    if part.is_empty()
        || part == "."
        || part == ".."
        || part.ends_with(['.', ' '])
        || part.chars().any(|c| {
            c.is_control() || matches!(c, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
    {
        return false;
    }
    let base = part.split('.').next().unwrap_or("").to_ascii_uppercase();
    if matches!(base.as_str(), "CON" | "NUL" | "AUX" | "PRN") {
        return false;
    }
    !(base.len() == 4
        && (base.starts_with("COM") || base.starts_with("LPT"))
        && base.as_bytes()[3].is_ascii_digit())
}

fn scene_hash_name(id: &str) -> String {
    format!("scenes/{:x}.xml", Sha256::digest(id.as_bytes()))
}

fn scene_hash_from_entry(name: &str) -> Option<&str> {
    let hash = name.strip_prefix("scenes/")?.strip_suffix(".xml")?;
    (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
        .then_some(hash)
}

fn validate_entry_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty() && !name.starts_with('/') && !name.ends_with('/'),
        "不安全的剧本条目路径：{name}"
    );
    ensure!(
        name.split('/').all(safe_part),
        "不安全的剧本条目路径：{name}"
    );
    ensure!(
        FIXED.contains(&name) || scene_hash_from_entry(name).is_some(),
        "不支持的剧本 ZIP 条目：{name}"
    );
    Ok(())
}

fn le16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn le32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn le64(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
        bytes[offset + 4],
        bytes[offset + 5],
        bytes[offset + 6],
        bytes[offset + 7],
    ])
}

fn read_at(file: &mut File, offset: u64, length: usize) -> Result<Vec<u8>> {
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = vec![0u8; length];
    file.read_exact(&mut bytes)
        .with_context(|| format!("无法读取 ZIP 中央目录偏移 {offset}"))?;
    Ok(bytes)
}

/// Read central-directory names directly. The `zip` crate stores entries in a
/// map keyed by name, so duplicate names are collapsed before its public API can
/// see them. A `.aascript` must reject such archives, not silently pick one.
fn scan_central_directory(path: &Path, max_entries: usize) -> Result<Vec<(String, u64)>> {
    const MAX_CENTRAL: u64 = 64 << 20;
    let mut file = File::open(path)?;
    let file_len = file.metadata()?.len();
    let tail_len = file_len.min(65_557) as usize;
    let tail = read_at(&mut file, file_len - tail_len as u64, tail_len)?;
    let mut eocd = None;
    if tail.len() >= 22 {
        for index in (0..=tail.len() - 22).rev() {
            if tail[index..index + 4] == [0x50, 0x4b, 0x05, 0x06]
                && index + 22 + le16(&tail, index + 20) as usize == tail.len()
            {
                eocd = Some(file_len - tail_len as u64 + index as u64);
                break;
            }
        }
    }
    let eocd_pos = eocd.context("ZIP 缺少有效的中央目录结束记录")?;
    let record = read_at(&mut file, eocd_pos, 22)?;
    ensure!(
        le16(&record, 4) == 0 && le16(&record, 6) == 0,
        "不支持分卷 ZIP 剧本包"
    );
    let mut entries = le16(&record, 10) as u64;
    let mut cd_size = le32(&record, 12) as u64;
    let mut cd_offset = le32(&record, 16) as u64;
    if entries == u16::MAX as u64 || cd_size == u32::MAX as u64 || cd_offset == u32::MAX as u64 {
        ensure!(eocd_pos >= 20, "ZIP64 定位器缺失");
        let locator = read_at(&mut file, eocd_pos - 20, 20)?;
        ensure!(
            locator[..4] == [0x50, 0x4b, 0x06, 0x07],
            "ZIP64 定位器无效"
        );
        let zip64_offset = le64(&locator, 8);
        let zip64 = read_at(&mut file, zip64_offset, 56)?;
        ensure!(
            zip64[..4] == [0x50, 0x4b, 0x06, 0x06],
            "ZIP64 中央目录记录无效"
        );
        entries = le64(&zip64, 32);
        cd_size = le64(&zip64, 40);
        cd_offset = le64(&zip64, 48);
    }
    ensure!(
        entries <= max_entries as u64,
        "剧本 ZIP 条目数量超出预算：{entries}"
    );
    ensure!(cd_size <= MAX_CENTRAL, "剧本 ZIP 中央目录超出大小预算");
    let cd_end = cd_offset
        .checked_add(cd_size)
        .context("ZIP 中央目录偏移溢出")?;
    ensure!(
        cd_end <= file_len,
        "ZIP 中央目录超出文件范围"
    );
    let central = read_at(&mut file, cd_offset, cd_size as usize)?;
    let mut result = Vec::with_capacity(entries as usize);
    let mut cursor = 0usize;
    for _ in 0..entries {
        ensure!(
            cursor + 46 <= central.len() && central[cursor..cursor + 4] == [0x50, 0x4b, 0x01, 0x02],
            "ZIP 中央目录条目损坏"
        );
        let raw_size = le32(&central, cursor + 24) as u64;
        let name_len = le16(&central, cursor + 28) as usize;
        let extra_len = le16(&central, cursor + 30) as usize;
        let comment_len = le16(&central, cursor + 32) as usize;
        let next = cursor
            .checked_add(46 + name_len + extra_len + comment_len)
            .context("ZIP 中央目录条目长度溢出")?;
        ensure!(next <= central.len(), "ZIP 中央目录条目损坏");
        let name = std::str::from_utf8(&central[cursor + 46..cursor + 46 + name_len])
            .context("ZIP 条目名不是有效的 UTF-8")?
            .to_owned();
        let size = if raw_size == u32::MAX as u64 {
            // A ZIP64 extra value would be needed for a real 4 GiB+ XML entry,
            // which is far beyond this container's budget anyway.
            u64::MAX
        } else {
            raw_size
        };
        result.push((name, size));
        cursor = next;
    }
    Ok(result)
}

fn read_entry(zip: &mut ZipArchive<File>, name: &str, max_entry: u64) -> Result<String> {
    let mut entry = zip
        .by_name(name)
        .with_context(|| format!("缺少或无法读取条目：{name}"))?;
    let declared = entry.size();
    ensure!(
        declared <= max_entry,
        "剧本 XML 条目超出大小预算：{name}（{declared} 字节）"
    );
    let mut text = String::new();
    (&mut entry)
        .take(declared.saturating_add(1))
        .read_to_string(&mut text)
        .with_context(|| format!("条目 {name} 不是有效的 UTF-8 XML"))?;
    ensure!(
        text.len() as u64 == declared,
        "剧本 XML 长度错误：{name}"
    );
    Ok(text)
}

fn decode_entry(zip: &mut ZipArchive<File>, name: &str, max_entry: u64) -> Result<serde_json::Value> {
    let text = read_entry(zip, name, max_entry)?;
    xml::decode(&text).with_context(|| format!("无法解析 XML：{name}"))
}

fn parse_scene(
    zip: &mut ZipArchive<File>,
    name: &str,
    expected_id: &str,
    max_entry: u64,
) -> Result<Scene> {
    let value = decode_entry(zip, name, max_entry)?;
    let scene: Scene = serde_json::from_value(value)
        .with_context(|| format!("场景文件结构无效：{name}"))?;
    ensure!(
        scene.id == expected_id,
        "场景文件与索引 ID 不一致：{name}"
    );
    Ok(scene)
}

fn parse_file<T: serde::de::DeserializeOwned>(
    zip: &mut ZipArchive<File>,
    name: &str,
    max_entry: u64,
) -> Result<T> {
    let value = decode_entry(zip, name, max_entry)?;
    serde_json::from_value(value)
        .with_context(|| format!("{name} 结构无效"))
}

pub fn read(path: &Path) -> Result<Aascript> {
    read_with_limits(path, ReadLimits::default())
}

pub fn read_with_limits(path: &Path, limits: ReadLimits) -> Result<Aascript> {
    ensure!(
        is_script_path(path),
        "不能将 {} 当作 .aascript 剧本打开",
        path.display()
    );
    let raw = scan_central_directory(path, limits.max_entries)
        .with_context(|| format!("损坏的 .aascript：无法读取 ZIP 容器 {}", path.display()))?;
    let mut seen = HashSet::new();
    let mut scene_entries = BTreeSet::new();
    let mut total = 0u64;
    for (name, size) in &raw {
        ensure!(
            seen.insert(name.clone()),
            "剧本 ZIP 内存在重复条目：{name}"
        );
        validate_entry_name(name)?;
        ensure!(
            *size <= limits.max_entry,
            "剧本 XML 条目超出大小预算：{name}（{size} 字节）"
        );
        total = total
            .checked_add(*size)
            .context("剧本 XML 解压大小溢出")?;
        ensure!(
            total <= limits.max_total,
            "剧本 XML 解压大小超出预算：{total} 字节"
        );
        if scene_hash_from_entry(name).is_some() {
            scene_entries.insert(name.clone());
        }
    }
    for name in FIXED {
        ensure!(seen.contains(name), "剧本包缺少必需条目：{name}");
    }
    let file = File::open(path).with_context(|| format!("无法打开剧本文件：{}", path.display()))?;
    let mut zip = ZipArchive::new(file)
        .with_context(|| format!("损坏的 .aascript：无法读取 ZIP 容器 {}", path.display()))?;
    ensure!(
        zip.len() == raw.len(),
        "ZIP 中央目录条目数量异常"
    );

    let script_value = decode_entry(&mut zip, "script.xml", limits.max_entry)?;
    ensure!(
        script_value.get("format").and_then(serde_json::Value::as_str) == Some(FORMAT),
        "不是 AnimationAgentScript 剧本文件"
    );
    let version = script_value
        .get("version")
        .and_then(serde_json::Value::as_u64)
        .context("剧本文档缺少格式版本")?;
    let version = u32::try_from(version).context("剧本文档的格式版本无效")?;
    check_version(version)?;
    let script: ScriptFile =
        serde_json::from_value(script_value).context("script.xml 结构无效")?;

    let bible = parse_file(&mut zip, "bible.xml", limits.max_entry)?;
    let entities = parse_file(&mut zip, "entities.xml", limits.max_entry)?;
    let relations = parse_file(&mut zip, "relations.xml", limits.max_entry)?;
    let plot = parse_file(&mut zip, "plot.xml", limits.max_entry)?;
    let ledger = parse_file(&mut zip, "ledger.xml", limits.max_entry)?;
    let sources = parse_file(&mut zip, "sources.xml", limits.max_entry)?;
    let references = parse_file(&mut zip, "references.xml", limits.max_entry)?;

    let mut expected = BTreeMap::new();
    let mut expected_order = Vec::new();
    let mut expected_ids = BTreeSet::new();
    for episode in &script.script.episodes {
        for summary in &episode.scenes {
            ensure!(
                !summary.id.trim().is_empty(),
                "场景索引包含空 ID"
            );
            let name = scene_hash_name(&summary.id);
            ensure!(
                expected.insert(name.clone(), summary.id.clone()).is_none(),
                "场景索引包含重复 ID 或场景文件哈希冲突：{}",
                summary.id
            );
            expected_order.push((name, summary.id.clone()));
            ensure!(
                expected_ids.insert(summary.id.clone()),
                "场景索引包含重复 ID：{}",
                summary.id
            );
        }
    }
    for name in &scene_entries {
        ensure!(
            expected.contains_key(name),
            "场景索引与实际文件不一致：多出 {name}"
        );
    }
    for name in expected.keys() {
        ensure!(
            seen.contains(name),
            "场景索引与实际文件不一致：缺少 {name}"
        );
    }
    let mut scenes = Vec::with_capacity(expected.len());
    for (name, id) in expected_order {
        scenes.push(parse_scene(&mut zip, &name, &id, limits.max_entry)?);
    }

    let document = Aascript {
        script,
        bible,
        entities,
        relations,
        plot,
        ledger,
        sources,
        references,
        scenes,
    };
    validate_package_format(&document)?;
    validation::validate(&document)?;
    Ok(document)
}

fn xml_value<T: serde::Serialize>(value: &T) -> Result<String> {
    let value = serde_json::to_value(value)?;
    Ok(xml::encode(&value))
}

fn encode(zip: &mut ZipWriter<&mut File>, name: &str, text: &str) -> Result<()> {
    zip.start_file(
        name,
        SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
    )
    .with_context(|| format!("无法写入剧本条目：{name}"))?;
    zip.write_all(text.as_bytes())
        .with_context(|| format!("无法写入剧本条目：{name}"))?;
    Ok(())
}

pub fn write(path: &Path, document: &Aascript, replace: bool) -> Result<String> {
    ensure!(
        is_script_path(path),
        "剧本必须保存为 .aascript 文件：{}",
        path.display()
    );
    validation::validate(document)?;
    let entries = package_entries(document)?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    ensure!(parent.is_dir(), "保存目录不存在：{}", parent.display());
    let mut temp = NamedTempFile::new_in(parent)
        .with_context(|| format!("无法在保存目录创建临时文件：{}", parent.display()))?;
    {
        let mut zip = ZipWriter::new(temp.as_file_mut());
        for (name, text) in &entries {
            encode(&mut zip, name, text)?;
        }
        zip.finish().context("无法完成剧本 ZIP 写入")?;
    }
    temp.as_file_mut().sync_all().context("无法同步剧本临时文件")?;
    let hash = sha256_file(temp.path()).context("无法计算剧本文件指纹")?;
    let persisted = if replace {
        temp.persist(path)
    } else {
        temp.persist_noclobber(path)
    };
    persisted.with_context(|| format!("无法替换剧本文件：{}", path.display()))?;
    Ok(hash)
}

fn package_entries(document: &Aascript) -> Result<Vec<(String, String)>> {
    let mut entries = Vec::with_capacity(FIXED.len() + document.scenes.len());
    let mut total = 0u64;
    let mut add = |name: String, text: String| -> Result<()> {
        total = total
            .checked_add(text.len() as u64)
            .context("剧本 XML 大小溢出")?;
        ensure!(total <= MAX_XML_TOTAL, "剧本 XML 超出大小预算");
        entries.push((name, text));
        Ok(())
    };
    add("script.xml".into(), xml_value(&document.script)?)?;
    add("bible.xml".into(), xml_value(&document.bible)?)?;
    add("entities.xml".into(), xml_value(&document.entities)?)?;
    add("relations.xml".into(), xml_value(&document.relations)?)?;
    add("plot.xml".into(), xml_value(&document.plot)?)?;
    add("ledger.xml".into(), xml_value(&document.ledger)?)?;
    add("sources.xml".into(), xml_value(&document.sources)?)?;
    add("references.xml".into(), xml_value(&document.references)?)?;
    let mut scenes = document
        .scenes
        .iter()
        .map(|scene| (scene.id.as_str(), scene))
        .collect::<Vec<_>>();
    scenes.sort_by(|a, b| a.0.cmp(b.0));
    for (id, scene) in scenes {
        add(scene_hash_name(id), xml_value(scene)?)?;
    }
    Ok(entries)
}

pub fn remove_if_exists(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("无法删除临时文件：{}", path.display())),
    }
}

pub fn parent(path: &Path) -> Result<PathBuf> {
    Ok(path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_hashes_are_lowercase_and_strict() {
        let name = scene_hash_name("ep01_sc01");
        assert!(scene_hash_from_entry(&name).is_some());
        assert!(scene_hash_from_entry("scenes/ABCDEF.xml").is_none());
        assert!(scene_hash_from_entry("scenes/../x.xml").is_none());
        assert!(validate_entry_name("scenes/../x.xml").is_err());
        assert!(validate_entry_name("script.xml").is_ok());
    }
}
