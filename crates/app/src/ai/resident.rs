//! Single-owner CPU RPC worker. No GUI thread waits on inference or process teardown.
use super::{runtime::Worker, *};
use std::{
    sync::{Mutex, Once, atomic::AtomicBool},
    time::{Duration, Instant},
};
static SLOT: Mutex<Option<(Worker, Instant)>> = Mutex::new(None);
static IDLE: AtomicU64 = AtomicU64::new(60);
static START: Once = Once::new();
static STATS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static BUSY: AtomicBool = AtomicBool::new(false);
static RELEASE: AtomicBool = AtomicBool::new(false);
pub fn timeout() -> u64 {
    IDLE.load(Ordering::Relaxed)
}
pub fn configure(seconds: u64) {
    IDLE.store(seconds.min(1800), Ordering::Relaxed);
}
pub fn release() {
    RELEASE.store(true, Ordering::Relaxed);
}
pub fn status() -> String {
    if BUSY.load(Ordering::Relaxed) {
        return "CPU 推理中".into();
    }
    if let Ok(guard) = SLOT.try_lock()
        && let Some((_, at)) = guard.as_ref()
    {
        return format!(
            "CPU 已驻留 · {} 秒后释放",
            timeout().saturating_sub(at.elapsed().as_secs())
        );
    }
    "CPU 未驻留".into()
}
pub fn take_stats() -> Vec<String> {
    std::mem::take(&mut *STATS.lock().unwrap())
}
pub fn record(result: &Value, adapter: &str) {
    let device = match result["execution"].as_str() {
        Some("cpu") => "CPU",
        Some("directml") => "DirectML",
        Some("partial") => "DirectML + CPU",
        _ => "未知设备",
    };
    let mode = if result["reused"] == true {
        "复用"
    } else {
        "加载"
    };
    let mut text = format!("{adapter} · {device}");
    if let Some(us) = result["loadUs"].as_u64() {
        text += &format!(" · {mode} {:.2} ms", us as f64 / 1000.);
    }
    if let Some(us) = result["inferenceUs"]
        .as_u64()
        .or_else(|| result["firstUs"].as_u64())
    {
        text += &format!(" · 推理 {:.1} ms", us as f64 / 1000.);
    }
    if let Some(n) = result["memory"]["workingSetBytes"].as_u64() {
        text += &format!(" · 工作集 {:.1} MiB", n as f64 / 1048576.);
    }
    let mut stats = STATS.lock().unwrap();
    if stats.len() < 32 {
        stats.push(text)
    }
}
fn reap() {
    let Ok(mut guard) = SLOT.try_lock() else {
        return;
    };
    if RELEASE.swap(false, Ordering::Relaxed)
        || guard
            .as_ref()
            .is_some_and(|(_, t)| t.elapsed() >= Duration::from_secs(timeout()))
    {
        let old = guard.take();
        drop(guard);
        drop(old);
    }
}
pub fn run(
    m: &Model,
    mut request: Value,
    cancel: &AtomicBool,
    progress: &dyn Fn(&str),
) -> Result<Value> {
    START.call_once(|| {
        std::thread::spawn(|| {
            loop {
                std::thread::sleep(Duration::from_secs(1));
                reap();
            }
        });
    });
    let mut slot = SLOT.lock().unwrap_or_else(|e| e.into_inner());
    let old = slot.take().filter(|(_, t)| {
        !RELEASE.swap(false, Ordering::Relaxed) && t.elapsed() < Duration::from_secs(timeout())
    });
    let mut worker = if let Some((worker, _)) = old {
        worker
    } else {
        let exe = std::env::current_exe()?;
        #[cfg(test)]
        let exe = if exe.parent().is_some_and(|dir| dir.ends_with("deps")) {
            exe.parent().unwrap().to_owned()
        } else {
            exe
        };
        Worker::spawn(
            &exe.with_file_name(format!("infer{}", std::env::consts::EXE_SUFFIX)),
            cancel,
        )?
    };
    request["retain"] = json!(timeout() > 0);
    request["digest"] = json!(
        m.files
            .iter()
            .map(|f| f.sha256.as_str())
            .collect::<Vec<_>>()
            .join(":")
    );
    BUSY.store(true, Ordering::Relaxed);
    let result = worker.call(request, cancel, progress);
    BUSY.store(false, Ordering::Relaxed);
    let result = result?;
    ensure!(result["execution"] == "cpu", "CPU 执行设备不匹配");
    record(&result, &m.adapter);
    if timeout() > 0 && !RELEASE.swap(false, Ordering::Relaxed) {
        *slot = Some((worker, Instant::now()));
    }
    Ok(result)
}

#[test]
#[ignore = "requires built infer and external MODNet directory with portrait.jpg"]
fn real_residency_and_release() -> Result<()> {
    let model = catalog()?
        .into_iter()
        .find(|m| m.adapter == "modnet")
        .unwrap();
    let dir = PathBuf::from(std::env::var("AA_TEST_MODNET")?);
    model.verify(&dir)?;
    let tmp = tempfile::tempdir()?;
    let output = tmp.path().join("out.png");
    let cancel = AtomicBool::new(false);
    let execute = || {
        run(
            &model,
            json!({"op":"run","adapter":model.adapter,"path":dir,"image":dir.join("portrait.jpg"),"output":output}),
            &cancel,
            &|_| {},
        )
    };
    configure(60);
    assert_eq!(execute()?["reused"], false);
    let cold = fs::read(&output)?;
    assert_eq!(execute()?["reused"], true);
    assert_eq!(cold, fs::read(&output)?);
    configure(1);
    std::thread::sleep(Duration::from_millis(2400));
    assert!(SLOT.lock().unwrap().is_none());
    assert_eq!(execute()?["reused"], false);
    release();
    reap();
    assert!(SLOT.lock().unwrap().is_none());
    configure(0);
    assert_eq!(execute()?["reused"], false);
    assert!(SLOT.lock().unwrap().is_none());
    configure(60);
    Ok(())
}
