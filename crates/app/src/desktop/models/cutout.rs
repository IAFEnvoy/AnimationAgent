use super::{JoinHandle, Model};
use crate::ai::runtime::{Policy, Settings, Worker};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::sync::Mutex;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
pub(super) fn select() -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    let image = rfd::FileDialog::new()
        .add_filter("人物图片", &["png", "jpg", "jpeg", "webp"])
        .pick_file()?;
    let output = rfd::FileDialog::new()
        .set_file_name("人物-透明.png")
        .add_filter("透明 PNG", &["png"])
        .save_file()?
        .with_extension("png");
    Some((image, output))
}
pub(super) fn start(
    m: Model,
    image: std::path::PathBuf,
    output: std::path::PathBuf,
    cancel: Arc<AtomicBool>,
    stage: Arc<Mutex<String>>,
) -> JoinHandle<Result<String>> {
    std::thread::spawn(move || {
        ensure!(!output.exists(), "请选择新的文件名，不覆盖已有素材");
        *stage.lock().unwrap() = "校验模型".into();
        let dir = m.dir()?;
        m.verify(&dir)?;
        let tmp = tempfile::NamedTempFile::new_in(output.parent().context("无效目录")?)?;
        let settings = Settings::load()?;
        let policy = settings.choice(&m);
        let profile = tempfile::tempdir()?;
        let progress = |s: &str| {
            *stage.lock().unwrap() = match s {
                "initialize" => "初始化",
                "load" => "加载模型",
                "prepare" => "处理图片",
                "compile" => "创建模型会话",
                "infer" => "推理",
                "steady" => "热运行测速",
                "release" => "释放模型",
                "output" => "生成蒙版",
                "compare" => "核对 CPU 输出",
                _ => "验证运行时",
            }
            .into();
        };
        progress("verify");
        let run = |worker: Option<&mut Worker>, op: &str, out: &std::path::Path| -> Result<Value> {
            let request = json!({
                "op":op, "adapter":"modnet", "image":image, "path":dir,
                "output":out, "profileDir":profile.path(),
                "allowPartial":policy==Policy::Auto && settings.fallback
            });
            let result = if let Some(worker) = worker {
                let result = worker.call(request, &cancel, &progress)?;
                crate::ai::resident::record(&result, &m.adapter);
                result
            } else {
                crate::ai::resident::run(&m, request, &cancel, &progress)?
            };
            ensure!(
                image::ImageReader::open(out)?
                    .with_guessed_format()?
                    .into_dimensions()?
                    == image::image_dimensions(&image)?,
                "输出尺寸不符"
            );
            Ok(result)
        };
        let cpu_run = |out: &std::path::Path| run(None, "run", out);
        let notice = if policy == Policy::DirectML {
            ensure!(m.supports_dml(), "没有兼容 DirectML 变体");
            let mut worker = settings.worker(&settings.active, &cancel)?;
            ensure!(
                run(Some(&mut worker), "run", tmp.path())?["execution"] == "directml",
                "未确认纯 DirectML 执行"
            );
            "DirectML · 禁止 CPU 回落".to_string()
        } else if policy == Policy::Auto
            && settings.fallback
            && m.supports_dml()
            && !settings.active.is_empty()
        {
            let mut reference = None;
            let checked = (|| -> Result<String> {
                let mut worker = settings.worker(&settings.active, &cancel)?;
                let identity = worker.call(json!({"op":"identity"}), &cancel, &progress)?;
                let key = cache_key(
                    &m.files[0].sha256,
                    &settings.active,
                    &settings.installed[&settings.active],
                    &identity,
                );
                let cached = key.as_ref().and_then(|k| {
                    CACHE
                        .lock()
                        .unwrap()
                        .iter()
                        .find(|(id, _)| id == k)
                        .map(|(_, v)| v.clone())
                });
                let result = run(
                    Some(&mut worker),
                    if cached.is_some() { "run" } else { "benchmark" },
                    tmp.path(),
                )?;
                let device = match result["execution"].as_str() {
                    Some("directml") => "纯 DirectML",
                    Some("partial") => "部分算子回落 CPU",
                    _ => anyhow::bail!("无法确认执行设备"),
                };
                if let Some(metrics) = cached
                    && metrics["execution"] == result["execution"]
                {
                    return Ok(format!(
                        "DirectML 已验证 · {device} · {}",
                        summary(&metrics)
                    ));
                }
                if let Some(key) = &key {
                    CACHE.lock().unwrap().retain(|(id, _)| id != key);
                }
                let file = tempfile::NamedTempFile::new()?;
                cpu_run(file.path())?;
                reference = Some(file);
                progress("compare");
                let read = |p: &std::path::Path| -> Result<_> {
                    Ok(image::ImageReader::open(p)?
                        .with_guessed_format()?
                        .decode()?
                        .into_rgba8())
                };
                let a = read(reference.as_ref().unwrap().path())?;
                let b = read(tmp.path())?;
                ensure!(
                    a.dimensions() == b.dimensions()
                        && a.pixels()
                            .zip(b.pixels())
                            .all(|(x, y)| x[3].abs_diff(y[3]) <= 3),
                    "蒙版与 CPU 不一致"
                );
                if let Some(key) = key
                    && result["releaseUs"].is_u64()
                    && !cancel.load(Ordering::Relaxed)
                {
                    let mut cache = CACHE.lock().unwrap();
                    cache.retain(|(id, _)| id != &key);
                    if cache.len() >= 32 {
                        cache.remove(0);
                    }
                    cache.push((key, result.clone()));
                }
                Ok(format!(
                    "DirectML 输出核对通过 · {device} · {}",
                    summary(&result)
                ))
            })();
            match checked {
                Ok(msg) => msg,
                Err(e) => {
                    ensure!(!cancel.load(Ordering::Relaxed), "已取消");
                    if let Some(file) = reference {
                        std::fs::copy(file.path(), tmp.path())?;
                    } else {
                        cpu_run(tmp.path())?;
                    }
                    format!("CPU 回退：{e:#}")
                }
            }
        } else {
            cpu_run(tmp.path())?;
            "CPU".into()
        };
        ensure!(!cancel.load(Ordering::Relaxed), "已取消");
        let size = image::image_dimensions(&image)?;
        ensure!(
            image::ImageReader::open(tmp.path())?
                .with_guessed_format()?
                .into_dimensions()?
                == size,
            "输出尺寸不符"
        );
        tmp.persist_noclobber(&output)?;
        Ok(format!(
            "{notice} · 已保存透明 PNG · {}×{} · {}",
            size.0,
            size.1,
            output.display()
        ))
    })
}

// Session-local: never trust a writable on-disk record to bypass CPU verification.
static CACHE: Mutex<Vec<(String, Value)>> = Mutex::new(Vec::new());
fn cache_key(model: &str, version: &str, pin: &str, identity: &Value) -> Option<String> {
    let device = identity["device"].as_str()?;
    let driver = identity["driver"].as_str()?;
    [model, version, pin, device, driver]
        .iter()
        .all(|s| !s.is_empty())
        .then(|| json!(["modnet", model, version, pin, device, driver]).to_string())
}
fn summary(v: &Value) -> String {
    if !v["releaseUs"].is_u64() {
        return "无完整基准".into();
    }
    let mut text = format!(
        "启动/加载/首次/热运行/释放 {} / {} / {} / {} / {} μs",
        v["spawnToHelloUs"], v["loadUs"], v["firstUs"], v["steadyUs"], v["releaseUs"]
    );
    if let (Some(before), Some(after)) = (
        v["beforeRelease"]["workingSetBytes"].as_u64(),
        v["afterRelease"]["workingSetBytes"].as_u64(),
    ) {
        text.push_str(&format!(" · 工作集 {} → {} MiB", before >> 20, after >> 20));
    }
    text
}
#[test]
fn cache_requires_matching_device_driver_model_and_package() {
    let id = json!({"device":"a","driver":"1"});
    let key = cache_key("m", "v", "p", &id);
    assert!(key.is_some());
    for changed in [
        cache_key("n", "v", "p", &id),
        cache_key("m", "w", "p", &id),
        cache_key("m", "v", "q", &id),
        cache_key("m", "v", "p", &json!({"device":"b","driver":"1"})),
        cache_key("m", "v", "p", &json!({"device":"a","driver":"2"})),
    ] {
        assert_ne!(key, changed);
    }
    assert!(cache_key("m", "v", "p", &json!({"device":"a"})).is_none());
}
