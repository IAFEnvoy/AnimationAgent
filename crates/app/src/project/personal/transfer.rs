//! A library operation owns its cancellation token, never the UI thread.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
};
#[derive(Default)]
pub struct Progress {
    stop: AtomicBool,
    committing: AtomicBool,
    bytes: AtomicU64,
}
thread_local! {static JOB:std::cell::RefCell<Option<Arc<Progress>>>=const{std::cell::RefCell::new(None)};}
impl Progress {
    pub fn run<T>(self: Arc<Self>, work: impl FnOnce() -> T) -> T {
        let old = JOB.replace(Some(self));
        let out = work();
        JOB.replace(old);
        out
    }
    pub fn cancel(&self) {
        self.stop.store(true, Relaxed)
    }
    pub fn committing(&self) -> bool {
        self.committing.load(Relaxed)
    }
    pub fn bytes(&self) -> u64 {
        self.bytes.load(Relaxed)
    }
}
pub(super) fn check() -> Result<()> {
    JOB.with_borrow(|p| {
        ensure!(
            !p.as_ref()
                .is_some_and(|p| p.stop.load(Relaxed) && !p.committing()),
            "已取消，未发布变更"
        );
        Ok(())
    })
}
pub(super) fn commit_phase() -> Result<()> {
    check()?;
    JOB.with_borrow(|p| {
        if let Some(p) = p {
            p.committing.store(true, Relaxed)
        }
    });
    Ok(())
}
pub(super) fn stream(src: &Path, out: impl Write) -> Result<V> {
    copy_open(&mut fs::File::open(src)?, out)
}
pub(super) fn copy_open(file: &mut fs::File, mut out: impl Write) -> Result<V> {
    ensure!(file.metadata()?.is_file(), "不是普通素材");
    let mut h = Sha256::new();
    let mut buf = vec![0; 256 * 1024];
    let mut size = 0u64;
    loop {
        check()?;
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        h.update(&buf[..n]);
        size += n as u64;
        JOB.with_borrow(|p| {
            if let Some(p) = p {
                p.bytes.fetch_add(n as u64, Relaxed);
            }
        });
    }
    Ok(json!({"sha256":format!("{:x}",h.finalize()),"size":size}))
}
pub(super) fn fingerprint(src: &Path) -> Result<V> {
    stream(src, std::io::sink())
}
fn lock(dir: &Path) -> Result<fs::File> {
    let p = dir.join(".library-write.lock");
    if p.try_exists()? {
        regular(&p)?
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(p)?;
    file.try_lock()
        .context("素材库正由其他任务写入，请稍后重试")?;
    Ok(file)
}
pub(super) fn config_lock() -> Result<fs::File> {
    let p = settings()?;
    let parent = p.parent().unwrap();
    fs::create_dir_all(parent)?;
    lock(parent)
}
impl Store {
    pub fn exclusive(&self) -> Result<fs::File> {
        let file = lock(&self.root)?;
        if self.configured {
            ensure!(location()? == self.root, "素材库已切换，请刷新");
        }
        Ok(file)
    }
    // VACUUM INTO takes a coherent SQLite snapshot, including uncheckpointed pages.
    fn clone_verified(&self, parent: &Path) -> Result<PathBuf> {
        let target = parent.join("library-v1");
        ensure!(
            !target.try_exists()?,
            "目标已有素材库，请直接切换或另选空目录"
        );
        ensure!(
            !parent
                .canonicalize()?
                .starts_with(self.root.canonicalize()?),
            "不能迁移到原库内部"
        );
        let stage = tempfile::Builder::new()
            .prefix(".aa-migration-")
            .tempdir_in(parent)?;
        let path = stage.path().join("catalog.sqlite");
        check()?;
        self.db.execute(
            "VACUUM INTO ?1",
            [path.to_str().context("目标路径无法编码")?],
        )?;
        {
            let dst = Store::open(stage.path())?;
            ensure!(
                dst.db
                    .query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))?
                    == "ok",
                "目录数据库校验失败"
            );
            let mut stmt = dst.db.prepare("SELECT manifest FROM revision")?;
            let mut files = BTreeMap::new();
            for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
                check()?;
                let m: V = serde_json::from_str(&row?)?;
                for fp in m["files"].as_object().context("无效文件清单")?.values() {
                    let hash = st(fp, "sha256");
                    ensure!(
                        files
                            .insert(hash.to_owned(), fp.clone())
                            .is_none_or(|v| v == *fp),
                        "文件清单冲突"
                    );
                }
            }
            for (h, fp) in files {
                let src = self.blob(&h)?;
                regular(&src)?;
                let dest = dst.blob(&h)?;
                copy_verified(&src, &dest, &h)?;
                ensure!(fingerprint(&dest)? == fp, "迁移文件校验失败");
            }
        }
        check()?;
        ensure!(!target.try_exists()?, "目标目录已存在");
        commit_phase()?;
        fs::rename(stage.path(), &target)?;
        Ok(target)
    }
    pub fn migrate(&self, parent: &Path) -> Result<()> {
        let _config = config_lock()?;
        let _writer = self.exclusive()?;
        self.clone_verified(parent)?;
        super::switch_locked(Some(parent)).context("已复制完整素材库，切换失败，请手动选择新目录")
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn migration_keeps_trash_and_refuses_collision() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let base = dir.path();
        let mut db = Store::open(&base.join("src"))?;
        fs::write(base.join("a.png"), b"sample")?;
        let p = json!({"assets":{"props":[{"id":"x","url":"a.png"}]}});
        let plan = db.prepare(capture(&p, "props", "x")?, base)?;
        let id = db.publish(plan, None)?;
        db.flag(&id, "trash")?;
        let target = db.clone_verified(base)?;
        assert!(db.clone_verified(base).is_err());
        let other = Store::open(&target)?;
        other.flag(&id, "trash")?;
        let mut p = p;
        other.import(other.get(&id, 1)?, base, &mut p)?;
        assert!(db.get(&id, 1).is_err());
        let lock = db.exclusive()?;
        assert!(Store::open(&db.root)?.exclusive().is_err());
        drop(lock);
        db.exclusive()?;
        Ok(())
    }
    #[test]
    fn interrupted_migration_never_switches() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(&dir.path().join("src"))?;
        let token = Arc::new(Progress::default());
        token.cancel();
        assert!(token.run(|| db.clone_verified(dir.path())).is_err());
        assert!(!dir.path().join("library-v1").exists());
        Ok(())
    }
}
#[cfg(test)]
mod fault_tests {
    use super::*;
    struct Fail;
    impl Write for Fail {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::StorageFull.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    #[test]
    fn stream_handles_full_disk_and_mid_copy_cancel() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("test.mp4");
        fs::write(&path, vec![1; 600000])?;
        let e = stream(&path, Fail).unwrap_err();
        assert_eq!(
            e.downcast_ref::<std::io::Error>().unwrap().kind(),
            std::io::ErrorKind::StorageFull
        );
        struct Cancel(Arc<Progress>);
        impl Write for Cancel {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.cancel();
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let token = Arc::new(Progress::default());
        assert!(
            token
                .clone()
                .run(|| stream(&path, Cancel(token.clone())))
                .is_err()
        );
        assert_eq!(token.bytes(), 256 * 1024);
        Ok(())
    }
    #[test]
    fn process_lock_recovery() -> Result<()> {
        const KEY: &str = "AA_TEST_PERSONAL_LOCK_DIR";
        if let Some(path) = std::env::var_os(KEY) {
            let root = PathBuf::from(path);
            let db = Store::open(&root)?;
            let _file = db.exclusive()?;
            fs::write(root.join("ready"), b"ok")?;
            std::thread::sleep(std::time::Duration::from_secs(20));
            return Ok(());
        }
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path())?;
        let mut child = std::process::Command::new(std::env::current_exe()?)
            .env(KEY, dir.path())
            .args([
                "--exact",
                "project::personal::transfer::fault_tests::process_lock_recovery",
            ])
            .spawn()?;
        for _ in 0..150 {
            if dir.path().join("ready").is_file() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        let blocked = db.exclusive().is_err();
        let _ = child.kill();
        child.wait()?;
        ensure!(blocked, "未检测到子进程排他锁");
        let _guard = Store::open(dir.path())?.exclusive()?;
        Ok(())
    }
}
