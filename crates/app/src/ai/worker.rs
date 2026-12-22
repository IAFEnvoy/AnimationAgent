use super::*;
use std::{
    io::{BufRead, BufReader},
    process::Child,
    sync::mpsc::{self, Receiver, RecvTimeoutError},
};

// One owner per task: cancelling a request can never kill someone else's job.
pub struct Worker {
    child: Child,
    replies: Receiver<Vec<u8>>,
    legacy: Option<PathBuf>,
    spawned: Instant,
    startup_us: Option<u128>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        // EOF normally shuts the worker down. Bound the grace period even on a hung provider.
        for _ in 0..10 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Worker {
    pub fn spawn(exe: &Path, cancel: &AtomicBool) -> Result<Self> {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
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
        let spawned = Instant::now();
        let mut child = cmd.spawn()?;
        let mut pipe = BufReader::new(child.stdout.take().unwrap());
        let (tx, replies) = mpsc::sync_channel(8);
        std::thread::spawn(move || {
            loop {
                let mut line = Vec::new();
                if !matches!(
                    pipe.by_ref().take(65537).read_until(b'\n', &mut line),
                    Ok(1..=65536)
                ) || !line.ends_with(b"\n")
                    || tx.send(line).is_err()
                {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            replies,
            legacy: None,
            spawned,
            startup_us: None,
        })
    }
    pub fn call(
        &mut self,
        mut r: Value,
        cancel: &AtomicBool,
        stage: &dyn Fn(&str),
    ) -> Result<Value> {
        if let Some(path) = &self.legacy {
            if r["op"] == "identity" {
                return Ok(Value::Null);
            }
            return rpc(path, r, cancel);
        }
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        r["id"] = json!(id);
        r["protocol"] = json!(1);
        r["progress"] = json!(true);
        let start = Instant::now();
        let timeout = Duration::from_secs(match r["op"].as_str() {
            Some("run" | "benchmark") => 240,
            _ => 30,
        });
        writeln!(self.child.stdin.as_mut().context("管道已关闭")?, "{r}")?;
        loop {
            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
            ensure!(start.elapsed() < timeout, "运行时超时");
            let line = match self.replies.recv_timeout(Duration::from_millis(25)) {
                Ok(line) => line,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(_) => anyhow::bail!("响应超限或运行时中断"),
            };
            let a: Value = serde_json::from_slice(&line)?;
            if let Some(mut result) = frame(&a, id, stage)? {
                if r["op"] == "hello" && self.startup_us.is_none() {
                    self.startup_us = Some(self.spawned.elapsed().as_micros());
                }
                if r["op"] == "benchmark" && result.is_object() {
                    result["spawnToHelloUs"] = json!(self.startup_us);
                }
                return Ok(result);
            }
        }
    }
    pub(super) fn legacy(&mut self, path: PathBuf) {
        self.legacy = Some(path);
    }
}
fn frame(a: &Value, id: u64, stage: &dyn Fn(&str)) -> Result<Option<Value>> {
    ensure!(a["id"] == id && a["protocol"] == 1, "协议不匹配");
    match (a.get("stage"), a.get("result"), a.get("error")) {
        (Some(Value::String(s)), None, None) => {
            stage(s);
            Ok(None)
        }
        (None, Some(v), None) => Ok(Some(v.clone())),
        (None, None, Some(Value::String(e))) => anyhow::bail!("{e}"),
        _ => anyhow::bail!("响应格式错误"),
    }
}
#[test]
fn progress_is_not_terminal() {
    let stage = |s: &str| assert_eq!(s, "infer");
    let mut a = json!({"protocol":1,"id":3,"stage":"infer"});
    assert_eq!(frame(&a, 3, &stage).unwrap(), None);
    assert!(frame(&a, 4, &stage).is_err());
    a["result"] = Value::Null;
    assert!(frame(&a, 3, &stage).is_err());
    a.as_object_mut().unwrap().remove("stage");
    assert_eq!(frame(&a, 3, &stage).unwrap(), Some(Value::Null));
}
