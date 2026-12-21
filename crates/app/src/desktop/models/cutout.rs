use super::{JoinHandle, Model};
use anyhow::{Context, Result, ensure};
use std::{
    io::Write,
    process::{Command, Stdio},
};

pub(super) fn start(m: Model) -> Option<JoinHandle<Result<String>>> {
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
        let mut cmd = Command::new(
            std::env::current_exe()?
                .with_file_name(format!("aa_infer{}", std::env::consts::EXE_SUFFIX)),
        );
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let req = serde_json::to_vec(
            &serde_json::json!({"adapter":"modnet","image":image,"path":dir,"output":tmp.path()}),
        )?;
        let mut child = cmd.stdin(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        let sent = child.stdin.take().unwrap().write_all(&req);
        let result = child.wait_with_output()?;
        sent?;
        ensure!(
            result.status.success(),
            "推理失败：{}",
            String::from_utf8_lossy(&result.stderr)
        );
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
            "已保存透明 PNG · {}×{} · {}",
            size.0,
            size.1,
            output.display()
        ))
    }))
}
