use super::{JoinHandle, Model};
use crate::ai::runtime::{Policy, Settings, rpc};
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
pub(super) fn start(m: Model, cancel: Arc<AtomicBool>) -> Option<JoinHandle<Result<String>>> {
    let image = rfd::FileDialog::new()
        .add_filter("人物图片", &["png", "jpg", "jpeg", "webp"])
        .pick_file()?;
    let output = rfd::FileDialog::new()
        .set_file_name("人物-透明.png")
        .add_filter("透明 PNG", &["png"])
        .save_file()?
        .with_extension("png");
    Some(std::thread::spawn(move || {
        ensure!(!output.exists(), "请选择新的文件名，不覆盖已有素材");
        let dir = m.dir()?;
        m.verify(&dir)?;
        let tmp = tempfile::NamedTempFile::new_in(output.parent().context("无效目录")?)?;
        let settings = Settings::load()?;
        let policy = settings.choice(&m);
        let cpu = std::env::current_exe()?
            .with_file_name(format!("infer{}", std::env::consts::EXE_SUFFIX));
        let profile = tempfile::tempdir()?;
        let run = |exe: &std::path::Path| -> Result<String> {
            let result = rpc(
                exe,
                json!({"op":"run","adapter":"modnet","image":image,"path":dir,"output":tmp.path(),"profileDir":profile.path(),"allowPartial":policy==Policy::Auto && settings.fallback}),
                &cancel,
            )?;
            ensure!(
                image::ImageReader::open(tmp.path())?
                    .with_guessed_format()?
                    .into_dimensions()?
                    == image::image_dimensions(&image)?,
                "输出尺寸不符"
            );
            Ok(result["execution"].as_str().unwrap_or("unknown").to_owned())
        };
        // Device placement is unknown without a profile; auto never promotes an unverified EP.
        let mut notice = "CPU".to_string();
        if policy == Policy::DirectML {
            ensure!(m.supports_dml(), "没有兼容 DirectML 变体");
            ensure!(
                run(&settings.probe(&settings.active)?)? == "directml",
                "未确认纯 DirectML 执行"
            );
            notice = "DirectML · 禁止 CPU 回落".into();
        } else if policy == Policy::Auto
            && settings.fallback
            && m.supports_dml()
            && !settings.active.is_empty()
        {
            // Revalidate each input; do not reuse results across driver or model changes.
            let reference = tempfile::NamedTempFile::new()?;
            rpc(
                &cpu,
                json!({"op":"run","adapter":"modnet","image":image,"path":dir,"output":reference.path()}),
                &cancel,
            )?;
            let checked = (|| -> Result<_> {
                let exe = settings.probe(&settings.active)?;
                let start = std::time::Instant::now();
                let device = run(&exe)?;
                ensure!(
                    matches!(device.as_str(), "directml" | "partial"),
                    "无法确认执行设备"
                );
                let elapsed = start.elapsed();
                let read = |p: &std::path::Path| -> Result<_> {
                    Ok(image::ImageReader::open(p)?
                        .with_guessed_format()?
                        .decode()?
                        .into_rgba8())
                };
                let a = read(reference.path())?;
                let b = read(tmp.path())?;
                ensure!(
                    a.dimensions() == b.dimensions()
                        && a.pixels()
                            .zip(b.pixels())
                            .all(|(x, y)| x[3].abs_diff(y[3]) <= 3),
                    "蒙版与 CPU 不一致"
                );
                Ok((elapsed, device))
            })();
            match checked {
                Ok((t, device)) => {
                    notice = format!(
                        "DirectML 输出核对通过 · {t:?} · {}",
                        if device == "partial" {
                            "部分算子回落 CPU"
                        } else {
                            "纯 DirectML"
                        }
                    )
                }
                Err(e) => {
                    ensure!(!cancel.load(Ordering::Relaxed), "已取消");
                    std::fs::copy(reference.path(), tmp.path())?;
                    notice = format!("CPU 回退：{e:#}");
                }
            }
        } else {
            run(&cpu)?;
        }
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
    }))
}
