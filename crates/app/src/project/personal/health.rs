//! Caller holds the library's exclusive lock for each operation. Never use
//! Store::blob here: looking for missing content must not create directories.
use super::{Store, regular};
use anyhow::{Context, Result, ensure};
#[cfg(test)]
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Clone, Default)]
pub struct Report {
    pub summary: String,
    pub orphan_count: usize,
    root: PathBuf,
    candidates: BTreeMap<String, Stamp>,
}

#[derive(Clone, PartialEq, Eq)]
struct Stamp {
    identity: (u64, u64),
    modified: SystemTime,
    bytes: u64,
}

pub(super) fn hex(name: &str, len: usize) -> bool {
    name.len() == len
        && name
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

// A cover may outlive its item. Never filter on trash or the current version.
#[derive(Default)]
struct Usage {
    size: Option<u64>,
    classes: u8,
}
fn references(store: &Store) -> Result<(usize, BTreeMap<String, Usage>)> {
    let mut refs = BTreeMap::<String, Usage>::new();
    let mut count = 0;
    let mut query = store.db.prepare(
        "SELECT r.manifest, i.trash, r.v=i.v FROM revision r LEFT JOIN item i ON i.id=r.item",
    )?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        super::transfer::check()?;
        count += 1;
        let class = match (
            row.get::<_, Option<i64>>(1)?,
            row.get::<_, Option<bool>>(2)?,
        ) {
            (Some(1), _) => 4,
            (Some(0), Some(true)) => 1,
            (Some(0), Some(false)) => 2,
            _ => 8,
        };
        let manifest: serde_json::Value = serde_json::from_str(&row.get::<_, String>(0)?)
            .context("素材版本损坏，无法安全清理")?;
        ensure!(manifest["schema"] == 1, "未知素材版本，无法安全清理");
        for (name, fp) in manifest["files"]
            .as_object()
            .context("文件清单损坏，无法安全清理")?
            .iter()
        {
            let hash = fp["sha256"].as_str().context("缺少素材摘要")?;
            ensure!(hex(hash, 64), "素材摘要无效，无法安全清理");
            let size = fp["size"].as_u64().context("素材大小无效")?;
            let usage = refs.entry(hash.to_owned()).or_default();
            ensure!(
                usage.size.is_none_or(|s| s == size),
                "同一素材的大小记录不一致"
            );
            usage.size = Some(size);
            usage.classes |= class
                | match name
                    .rsplit('.')
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" => 16,
                    "wav" | "mp3" | "flac" | "ogg" | "m4a" | "aac" => 32,
                    "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "svg" => 64,
                    _ => 128,
                };
        }
    }
    let mut query = store.db.prepare("SELECT hash FROM cover")?;
    for hash in query.query_map([], |r| r.get::<_, String>(0))? {
        let hash = hash?;
        ensure!(hex(&hash, 64), "封面摘要无效，无法安全清理");
        refs.entry(hash).or_default().classes |= 8;
    }
    Ok((count, refs))
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};

    // Stable MetadataExt does not expose link count or file identity on Windows.
    #[repr(C)]
    #[derive(Default)]
    struct FileInfo {
        attributes: u32,
        times: [u32; 6],
        volume: u32,
        size: [u32; 2],
        links: u32,
        index_high: u32,
        index_low: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(handle: *mut c_void, info: *mut FileInfo) -> i32;
        fn SetFileInformationByHandle(
            handle: *mut c_void,
            class: i32,
            info: *const c_void,
            size: u32,
        ) -> i32;
    }
    pub(super) fn open(path: &Path, deleting: bool) -> io::Result<File> {
        // OPEN_REPARSE_POINT; deny concurrent writes and renames while checking.
        File::options()
            .access_mode(if deleting { 0x80010000 } else { 0x80000000 })
            .share_mode(1)
            .custom_flags(0x00200000)
            .open(path)
    }
    pub(super) fn identity(file: &File) -> Result<(u64, u64)> {
        let mut info = FileInfo::default();
        // SAFETY: live file handle and writable BY_HANDLE_FILE_INFORMATION layout.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        ensure!(
            info.attributes & 0x400 == 0 && info.links == 1,
            "跳过链接文件"
        );
        Ok((
            info.volume as u64,
            (info.index_high as u64) << 32 | info.index_low as u64,
        ))
    }
    pub(super) fn remove(file: File, _: &Path) -> Result<()> {
        let delete = 1i32;
        // SAFETY: FileDispositionInfo (4) takes FILE_DISPOSITION_INFO { BOOL }.
        // Mark the verified handle, not a second lookup of its path.
        if unsafe {
            SetFileInformationByHandle(file.as_raw_handle(), 4, (&delete as *const i32).cast(), 4)
        } == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        Ok(())
    }
}

#[cfg(unix)]
mod platform {
    use super::*;
    use std::os::unix::fs::MetadataExt;
    pub(super) fn open(path: &Path, _: bool) -> io::Result<File> {
        File::open(path)
    }
    pub(super) fn identity(file: &File) -> Result<(u64, u64)> {
        let m = file.metadata()?;
        ensure!(m.nlink() == 1, "跳过链接文件");
        Ok((m.dev(), m.ino()))
    }
    pub(super) fn remove(file: File, path: &Path) -> Result<()> {
        let m = fs::symlink_metadata(path)?;
        ensure!(
            m.is_file() && identity(&file)? == (m.dev(), m.ino()),
            "文件已变化"
        );
        Ok(fs::remove_file(path)?)
    }
}

fn inspect(path: &Path, deleting: bool) -> Result<(File, Stamp, String)> {
    regular(path)?;
    ensure!(fs::symlink_metadata(path)?.is_file(), "不是普通文件");
    let mut file = platform::open(path, deleting)?;
    let identity = platform::identity(&file)?;
    let meta = file.metadata()?;
    let modified = meta.modified()?;
    let digest = super::transfer::copy_open(&mut file, io::sink())?;
    let bytes = digest["size"].as_u64().unwrap();
    ensure!(
        bytes == meta.len() && file.metadata()?.modified()? == modified,
        "读取期间文件发生变化"
    );
    Ok((
        file,
        Stamp {
            identity,
            modified,
            bytes,
        },
        digest["sha256"].as_str().unwrap().to_owned(),
    ))
}

pub fn scan(store: &Store) -> Result<Report> {
    regular(&store.root)?;
    let (versions, mut refs) = references(store)?;
    let unique = refs.len();
    let mut report = Report {
        root: store.root.canonicalize()?,
        ..Default::default()
    };
    let blobs = store.root.join("blobs");
    let mut skipped = 0;
    let mut damaged = 0;
    let mut bytes = 0u128;
    let mut reclaim = 0u128;
    let mut by_type = [0u128; 4];
    let mut by_use = [0u128; 5];
    match fs::symlink_metadata(&blobs) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
        Ok(m) => {
            regular(&blobs)?;
            ensure!(m.is_dir(), "blobs 不是目录");
            for dir in fs::read_dir(&blobs)? {
                let dir = dir?;
                let prefix = dir.file_name().into_string().unwrap_or_default();
                if !hex(&prefix, 2) || !dir.file_type()?.is_dir() || regular(&dir.path()).is_err() {
                    skipped += 1;
                    continue;
                }
                for entry in fs::read_dir(dir.path())? {
                    super::transfer::check()?;
                    let entry = entry?;
                    let hash = entry.file_name().into_string().unwrap_or_default();
                    if !hex(&hash, 64) || !hash.starts_with(&prefix) {
                        skipped += 1;
                        continue;
                    }
                    let Ok((_, stamp, actual)) = inspect(&entry.path(), false) else {
                        skipped += 1;
                        continue;
                    };
                    bytes += u128::from(stamp.bytes);
                    let expected = refs.remove(&hash);
                    if actual != hash
                        || expected
                            .as_ref()
                            .and_then(|u| u.size)
                            .is_some_and(|size| size != stamp.bytes)
                    {
                        damaged += 1;
                    } else if let Some(usage) = expected {
                        let kind = match usage.classes & 240 {
                            64 => 0,
                            32 => 1,
                            16 => 2,
                            _ => 3,
                        };
                        let scope = match usage.classes & 15 {
                            1 => 0,
                            2 => 1,
                            4 => 2,
                            8 => 3,
                            _ => 4,
                        };
                        by_type[kind] += u128::from(stamp.bytes);
                        by_use[scope] += u128::from(stamp.bytes);
                    } else {
                        reclaim += u128::from(stamp.bytes);
                        report.candidates.insert(hash, stamp);
                    }
                }
            }
        }
    }
    super::transfer::check()?;
    report.orphan_count = report.candidates.len();
    report.summary = format!(
        "版本 {versions}（含回收站），去重引用 {unique}，缺失或不可读 {}，损坏 {damaged}，跳过异常项 {skipped}。已读内容 {bytes} 字节，孤立 {} 个，可清理 {reclaim} 字节。",
        refs.len(),
        report.orphan_count
    );
    let [image, audio, video, other] = by_type;
    let [active, history, trash, cover, shared] = by_use;
    report.summary.push_str(&format!("\n有效引用（去重字节）：图片 {image} · 音频 {audio} · 视频 {video} · 其他 {other}\n独占字节：当前 {active} · 历史 {history} · 回收站 {trash} · 封面或未知 {cover} · 跨区共享 {shared}"));
    Ok(report)
}

pub fn clean(store: &Store, previous: &Report) -> Result<Report> {
    let current = scan(store)?;
    ensure!(
        current.root == previous.root
            && current.candidates == previous.candidates
            && current.orphan_count == previous.orphan_count,
        "素材库或清理清单已变化，请重新扫描确认"
    );
    let blobs = store.root.join("blobs");
    super::transfer::commit_phase()?;
    for (hash, stamp) in current.candidates {
        let dir = blobs.join(&hash[..2]);
        for parent in [&store.root, &blobs, &dir] {
            regular(parent)?;
        }
        let path = dir.join(&hash);
        let (file, now, actual) = inspect(&path, true)?;
        ensure!(now == stamp && actual == hash, "素材已变化，请重新扫描");
        platform::remove(file, &path).context("清理中断，请重新扫描")?;
    }
    scan(store)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn put(store: &Store, bytes: &[u8]) -> Result<String> {
        let h = format!("{:x}", Sha256::digest(bytes));
        fs::write(store.blob(&h)?, bytes)?;
        Ok(h)
    }

    fn revision(store: &Store, version: i64, hash: &str) -> Result<()> {
        let manifest = json!({"schema":1,"files":{"x.png":{"sha256":hash,"size":1}}});
        store.db.execute(
            "INSERT INTO revision VALUES('x',?1,?2)",
            rusqlite::params![version, manifest.to_string()],
        )?;
        Ok(())
    }

    #[test]
    fn shared_revisions_and_duplicate_files_count_once() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store::open(tmp.path())?;
        store.db.execute(
            "INSERT INTO item(id,kind,title,tags,v) VALUES('x','prop','x','',2)",
            [],
        )?;
        let hash = put(&store, b"a")?;
        revision(&store, 1, &hash)?;
        let image = json!({"sha256":hash,"size":1});
        let manifest = json!({"schema":1,"files":{"a.PNG":image,"b.png":image,
            "c.wav":{"sha256":put(&store,b"bc")?,"size":2},
            "d.mp4":{"sha256":put(&store,b"def")?,"size":3}}});
        store.db.execute(
            "INSERT INTO revision VALUES('x',2,?)",
            [manifest.to_string()],
        )?;
        let report = scan(&store)?;
        assert!(report.summary.contains("图片 1 · 音频 2 · 视频 3"));
        assert!(report.summary.contains("当前 5 · 历史 0"));
        assert!(report.summary.contains("跨区共享 1"));
        Ok(())
    }

    #[test]
    fn history_trash_and_covers_survive() -> Result<()> {
        fn check<T: Clone + Default + Send>() {}
        check::<Report>();
        let tmp = tempfile::tempdir()?;
        let store = Store::open(tmp.path())?;
        assert_eq!(scan(&store)?.orphan_count, 0);
        assert!(!tmp.path().join("blobs").exists());
        store.db.execute(
            "INSERT INTO item(id,kind,title,tags,v,trash) VALUES('x','prop','x','',2,1)",
            [],
        )?;
        revision(&store, 1, &put(&store, b"a")?)?;
        revision(&store, 2, &put(&store, b"b")?)?;
        store
            .db
            .execute("INSERT INTO cover VALUES('x',?)", [put(&store, b"c")?])?;
        let orphan = store.blob(&put(&store, b"free")?)?;
        let preview = scan(&store)?;
        assert_eq!(preview.orphan_count, 1);
        assert!(preview.summary.contains("图片 2"));
        assert!(preview.summary.contains("回收站 2"));
        assert!(preview.summary.contains("可清理 4 字节"));
        assert!(orphan.exists());
        let after = clean(&store, &preview)?;
        assert!(!orphan.exists());
        assert_eq!(after.orphan_count, 0);
        assert!(after.summary.contains("已读内容 3 字节"));
        Ok(())
    }

    #[test]
    fn changed_preview_and_bad_manifest_fail_closed() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store::open(tmp.path())?;
        let a = put(&store, b"a")?;
        let preview = scan(&store)?;
        let b = put(&store, b"b")?;
        revision(&store, 1, &a)?;
        assert!(clean(&store, &preview).is_err()); // same count, different content
        let preview = scan(&store)?;
        fs::write(store.blob(&b)?, b"z")?;
        assert!(clean(&store, &preview).is_err());
        assert!(scan(&store)?.summary.contains("损坏 1"));
        store.db.execute("UPDATE revision SET manifest='{}'", [])?;
        assert!(clean(&store, &preview).is_err());
        assert!(store.blob(&a)?.exists() && store.blob(&b)?.exists());
        Ok(())
    }

    #[test]
    fn links_unknown_paths_and_missing_references() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store::open(tmp.path())?;
        let hash = put(&store, b"a")?;
        let path = store.blob(&hash)?;
        let alias = tmp.path().join("external");
        fs::hard_link(&path, &alias)?;
        let extra = path.with_file_name("notes");
        fs::write(&extra, b"keep")?;
        let misplaced = path.with_file_name(format!("{:x}", Sha256::digest(b"b")));
        fs::write(&misplaced, b"b")?;
        revision(&store, 1, &"0".repeat(64))?;
        let preview = scan(&store)?;
        assert!(preview.summary.contains("缺失或不可读 1"));
        assert_eq!(preview.orphan_count, 0);
        clean(&store, &preview)?;
        assert!(path.exists() && alias.exists() && extra.exists() && misplaced.exists());
        Ok(())
    }
}
