//! Only packages pinned outside their installation directory are executable.
use super::*;
use serde::Serialize;
use std::{
    collections::BTreeMap,
    io::Read,
    process::{Command, Stdio},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
const LIMIT: u64 = 512 << 20;
#[derive(Default, Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
pub enum Policy {
    #[default]
    Cpu,
    Auto,
    DirectML,
}
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub root: PathBuf,
    pub active: String,
    pub policy: Policy,
    pub overrides: BTreeMap<String, Policy>,
    pub fallback: bool,
    pub installed: BTreeMap<String, String>,
}
fn home() -> Result<PathBuf> {
    Ok(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("缺少用户目录")?)
            .join("AnimationAgent"),
    )
}
fn normal(p: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(p)?;
    ensure!(!meta.is_symlink(), "不允许链接");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(meta.file_attributes() & 1024 == 0, "不允许重解析点");
    }
    Ok(())
}
fn version(v: &str) -> bool {
    v.len() <= 40
        && v.split('.').count() == 3
        && v.split('.')
            .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}
fn names() -> Vec<&'static str> {
    vec![
        "runtime.json",
        "infer-directml.exe",
        "onnxruntime.dll",
        "DirectML.dll",
        "onnxruntime_providers_shared.dll",
        "LICENSE",
        "ORT-LICENSE",
        "ThirdPartyNotices.txt",
        "build.json",
    ]
}
fn verify(dir: &Path, pin: &str) -> Result<String> {
    normal(dir)?;
    let files = names();
    ensure!(
        fs::read_dir(dir)?.count() == files.len() + 1,
        "包文件数量异常"
    );
    let list = dir.join("checksums.json");
    normal(&list)?;
    ensure!(
        list.metadata()?.len() < 8192 && digest(&list)? == pin,
        "校验清单不可信"
    );
    let sums: BTreeMap<String, String> = serde_json::from_slice(&fs::read(list)?)?;
    ensure!(sums.len() == files.len(), "校验清单不完整");
    for name in files {
        let p = dir.join(name);
        normal(&p)?;
        ensure!(
            p.is_file() && p.metadata()?.len() <= LIMIT && sums.get(name) == Some(&digest(&p)?),
            "文件异常 {name}"
        );
    }
    let m: Value = serde_json::from_slice(&fs::read(dir.join("runtime.json"))?)?;
    let v = m["version"].as_str().context("无版本")?;
    ensure!(
        cfg!(all(windows, target_arch = "x86_64"))
            && version(v)
            && m["schemaVersion"] == 1
            && m["protocol"] == 1
            && m["platform"] == "windows-x64"
            && m["id"] == "directml"
            && m["executable"] == "infer-directml.exe"
            && m["providers"] == json!(["directml"])
            && m["formats"] == json!(["onnx"])
            && m["adapters"] == json!(["modnet"]),
        "运行时不兼容，请升级"
    );
    Ok(v.into())
}
pub fn rpc(exe: &Path, mut r: Value, cancel: &AtomicBool) -> Result<Value> {
    ensure!(!cancel.load(Ordering::Relaxed), "已取消");
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    r["id"] = json!(id);
    r["protocol"] = json!(1);
    let mut cmd = Command::new(exe);
    cmd.current_dir(exe.parent().context("无目录")?)
        .arg("--rpc")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd.spawn()?;
    let mut pipe = child.stdout.take().context("缺少输出管道")?;
    let reader = std::thread::spawn(move || -> std::io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        pipe.by_ref().take(65537).read_to_end(&mut bytes)?;
        Ok(bytes)
    });
    let start = Instant::now();
    let sent = writeln!(child.stdin.take().unwrap(), "{r}");
    loop {
        if sent.is_err()
            || cancel.load(Ordering::Relaxed)
            || start.elapsed() > Duration::from_secs(if r["op"] == "run" { 240 } else { 30 })
        {
            let _ = child.kill();
            let _ = child.wait();
            sent?;
            anyhow::bail!("任务取消或超时")
        }
        if child.try_wait()?.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let out = child.wait_with_output()?;
    ensure!(out.status.success(), "运行时退出 {}", out.status);
    let bytes = reader.join().map_err(|_| anyhow::anyhow!("管道中断"))??;
    ensure!(bytes.len() <= 65536, "响应超限");
    let a: Value = serde_json::from_slice(&bytes)?;
    ensure!(a["id"] == id && a["protocol"] == 1, "协议不匹配");
    if let Some(e) = a["error"].as_str() {
        anyhow::bail!("{e}")
    }
    Ok(a.get("result").context("缺少终态")?.clone())
}
fn test(dir: &Path, v: &str) -> Result<PathBuf> {
    let exe = dir.join("infer-directml.exe");
    for op in ["hello", "capabilities", "devices"] {
        let a = rpc(&exe, json!({"op":op}), &AtomicBool::new(false))?;
        if op == "devices" {
            ensure!(a == json!(["directml:0"]), "无 DirectML 设备")
        } else {
            ensure!(
                a["provider"] == "directml"
                    && a["version"] == v
                    && a["format"] == "onnx"
                    && a["adapters"] == json!(["modnet"]),
                "能力不匹配"
            )
        }
    }
    Ok(exe)
}
fn unpack(bytes: &[u8], dir: &Path) -> Result<()> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
    let mut allowed = names();
    allowed.push("checksums.json");
    ensure!(z.len() == allowed.len(), "包大小异常");
    let mut remaining = LIMIT;
    for i in 0..z.len() {
        let f = z.by_index(i)?;
        ensure!(
            allowed.contains(&f.name())
                && f.is_file()
                && f.unix_mode()
                    .is_none_or(|m| matches!(m & 0o170000, 0 | 0o100000))
                && f.size() <= remaining,
            "非法入口"
        );
        let mut out = fs::File::create_new(dir.join(f.name()))?;
        let n = std::io::copy(&mut f.take(remaining + 1), &mut out)?;
        remaining = remaining.checked_sub(n).context("解压超限")?;
    }
    Ok(())
}
impl Settings {
    pub fn load() -> Result<Self> {
        let h = home()?;
        match fs::read(h.join("runtimes.json")) {
            Ok(b) => Ok(serde_json::from_slice(&b)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self {
                root: h.join("runtimes"),
                ..Default::default()
            }),
            Err(e) => Err(e.into()),
        }
    }
    pub fn save(&self) -> Result<()> {
        let h = home()?;
        fs::create_dir_all(&h)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&h)?;
        serde_json::to_writer(&mut tmp, self)?;
        tmp.persist(h.join("runtimes.json"))?;
        Ok(())
    }
    fn base(&self) -> Result<PathBuf> {
        ensure!(self.root.is_absolute(), "无效目录");
        let base = self.root.join("directml");
        fs::create_dir_all(&base)?;
        normal(&base)?;
        Ok(base)
    }
    pub fn probe(&self, v: &str) -> Result<PathBuf> {
        ensure!(version(v), "无效版本");
        let pin = self.installed.get(v).context("未导入可信包")?;
        let dir = self.base()?.join(v);
        ensure!(verify(&dir, pin)? == v, "版本不匹配");
        test(&dir, v)
    }
    pub fn install(&mut self, path: &Path, hash: &str) -> Result<()> {
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= LIMIT
                && format!("{:x}", Sha256::digest(&bytes)).eq_ignore_ascii_case(hash.trim()),
            "ZIP 摘要不匹配"
        );
        let base = self.base()?;
        let tmp = tempfile::tempdir_in(&base)?;
        unpack(&bytes, tmp.path())?;
        let pin = digest(&tmp.path().join("checksums.json"))?;
        let v = verify(tmp.path(), &pin)?;
        test(tmp.path(), &v)?;
        let dest = base.join(&v);
        let old = tempfile::tempdir_in(&base)?;
        let backup = old.path().join("old");
        let replace = dest.try_exists()?;
        if replace {
            ensure!(self.installed.contains_key(&v), "拒绝覆盖未管理目录");
            managed(&dest)?;
            fs::rename(&dest, &backup)?;
        }
        if let Err(e) = fs::rename(tmp.path(), &dest) {
            if replace {
                let _ = old.keep();
                fs::rename(backup, dest)?;
            }
            return Err(e.into());
        }
        let mut next = self.clone();
        next.installed.insert(v.clone(), pin);
        next.active = v;
        if let Err(e) = next.save() {
            let _ = old.keep();
            fs::rename(&dest, tmp.path())?;
            if replace {
                fs::rename(backup, dest)?;
            }
            return Err(e);
        }
        *self = next;
        Ok(())
    }
    pub fn remove(&mut self, v: &str) -> Result<()> {
        ensure!(version(v) && self.installed.contains_key(v), "未管理");
        let dir = self.base()?.join(v);
        managed(&dir)?;
        for file in fs::read_dir(&dir)? {
            fs::remove_file(file?.path())?;
        }
        fs::remove_dir(dir)?;
        self.installed.remove(v);
        if self.active == v {
            self.active.clear();
            self.policy = Policy::Cpu;
        }
        self.save()
    }
    pub fn choice(&self, m: &Model) -> Policy {
        self.overrides.get(&m.repo).copied().unwrap_or(self.policy)
    }
}
fn managed(dir: &Path) -> Result<()> {
    normal(dir)?;
    for f in fs::read_dir(dir)? {
        let f = f?;
        normal(&f.path())?;
        let n = f.file_name();
        let n = n.to_str().context("非法文件")?;
        ensure!(
            f.file_type()?.is_file() && (names().contains(&n) || n == "checksums.json"),
            "目录包含其他文件，拒绝操作"
        )
    }
    Ok(())
}
#[test]
fn versions_are_components() {
    for s in ["..", "../1.2.3", "1.2.", "1.2.3:abc"] {
        assert!(!version(s))
    }
    assert!(version("1.2.3"))
}
#[cfg(test)]
mod offline_smoke {
    use super::*;
    #[test]
    fn cancelled_before_spawn() {
        let e = rpc(
            Path::new("missing.exe"),
            json!({"op":"run"}),
            &AtomicBool::new(true),
        )
        .unwrap_err();
        assert_eq!(e.to_string(), "已取消");
    }
    #[test]
    fn rejects_untrusted_zip_before_extraction() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let file = tmp.path().join("test.zip");
        fs::write(&file, b"bad")?;
        let mut s = Settings {
            root: tmp.path().join("new"),
            ..Default::default()
        };
        assert!(s.install(&file, &"0".repeat(64)).is_err());
        assert!(!s.root.exists());
        Ok(())
    }
    #[test]
    fn rejects_traversal() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for entry in names().into_iter().chain(["../escape"]) {
            z.start_file(entry, zip::write::SimpleFileOptions::default())?;
        }
        let dir = tmp.path().join("stage");
        fs::create_dir(&dir)?;
        assert!(unpack(&z.finish()?.into_inner(), &dir).is_err());
        assert!(!tmp.path().join("escape").exists());
        Ok(())
    }
    #[test]
    fn refuses_foreign_files() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        fs::write(tmp.path().join("my.project"), b"project")?;
        assert!(managed(tmp.path()).is_err());
        Ok(())
    }
}

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod runtime_tests;
