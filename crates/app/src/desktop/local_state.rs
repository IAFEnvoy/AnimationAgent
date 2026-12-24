use super::*;
use sha2::{Digest, Sha256};
use std::fs;
fn dir() -> Result<PathBuf> {
    Ok(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("缺少 LOCALAPPDATA")?)
            .join("AnimationAgent"),
    )
}
fn write(file: &Path, data: &[u8]) -> Result<()> {
    let parent = file.parent().context("无配置目录")?;
    fs::create_dir_all(parent)?;
    let tmp = tempfile::NamedTempFile::new_in(parent)?;
    fs::write(tmp.path(), data)?;
    tmp.persist(file)?;
    Ok(())
}
pub(super) fn recent() -> Vec<PathBuf> {
    let load = || -> Result<Vec<PathBuf>> {
        Ok(serde_json::from_slice(&fs::read(
            dir()?.join("recent.json"),
        )?)?)
    };
    let mut paths = load().unwrap_or_default();
    paths.truncate(8);
    paths
}
impl Studio {
    pub(super) fn save_recent(&self) {
        if self.smoke || cfg!(test) {
            return;
        }
        if let Ok(dir) = dir()
            && let Ok(bytes) = serde_json::to_vec(&self.recent)
        {
            let _ = write(&dir.join("recent.json"), &bytes);
        }
    }
    pub(super) fn recent_ui(&mut self, ui: &mut Ui) -> Result<()> {
        if self.recent.is_empty() {
            appearance::welcome_art(ui);
            return Ok(());
        }
        ui.vertical(|ui| -> Result<()> {
            ui.set_width(276.);
            ui.horizontal(|ui| {
                ui.strong("最近打开");
                ui.with_layout(e::Layout::right_to_left(e::Align::Center), |ui| {
                    if ui.small_button("清空记录").clicked() {
                        self.recent.clear();
                        self.save_recent();
                    }
                });
            });
            ui.separator();
            e::ScrollArea::vertical()
                .id_salt("welcome-recent")
                .max_height(224.)
                .show(ui, |ui| -> Result<()> {
                    for path in self.recent.clone() {
                        let name = path.file_name().unwrap_or_default().to_string_lossy();
                        let parent = path.parent().unwrap_or(Path::new("")).display();
                        let label = format!("{name}\n{parent}");
                        if ui
                            .add_sized(
                                [ui.available_width(), 46.],
                                e::Label::new(label).truncate().sense(Sense::click()),
                            )
                            .on_hover_text(path.display().to_string())
                            .clicked()
                        {
                            self.open(&path, false)?;
                            break;
                        }
                    }
                    Ok(())
                })
                .inner
        })
        .inner
    }
}
fn profile(path: &Path) -> Result<(PathBuf, PathBuf)> {
    let key = std::path::absolute(path)?;
    let digest = Sha256::digest(key.as_os_str().as_encoded_bytes());
    Ok((dir()?.join("Mcp").join(format!("{digest:x}.json")), key))
}
pub(super) fn remember(path: &Path, server: &crate::mcp::http::Server) -> Result<()> {
    let (file, key) = profile(path)?;
    write(&file, &serde_json::to_vec(&(key, server.port))?)
}
pub(super) fn forget(path: &Path) -> Result<()> {
    match fs::remove_file(profile(path)?.0) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}
pub(super) fn restore(path: &Path, ctx: e::Context) -> Result<Option<crate::mcp::http::Server>> {
    let (file, key) = profile(path)?;
    if !file.try_exists()? {
        return Ok(None);
    }
    let (saved, port): (PathBuf, u16) = serde_json::from_slice(&fs::read(file)?)?;
    ensure!(saved == key, "工程路径不匹配");
    Ok(Some(crate::mcp::http::Server::configured(
        false, port, ctx,
    )?))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recent_order() {
        let mut studio = Studio::default();
        for i in 0..10 {
            studio.remember_project(Path::new(&format!("{i}.aaproj")));
        }
        studio.remember_project(Path::new("4.aaproj"));
        assert_eq!(studio.recent.len(), 8);
        assert_eq!(studio.recent[0], Path::new("4.aaproj"));
        assert_eq!(studio.recent[1], Path::new("9.aaproj"));
    }
    #[test]
    #[cfg(windows)]
    fn remembered_http() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("测试.aaproj");
        let ctx = e::Context::default();
        let s = crate::mcp::http::Server::live(false, ctx.clone())?;
        let url = s.url.clone();
        assert_eq!(
            s.config()["mcpServers"]["animation-live"],
            json!({"type":"http","url":url})
        );
        remember(&path, &s)?;
        let data = fs::read(profile(&path)?.0)?;
        assert_eq!(
            serde_json::from_slice::<(PathBuf, u16)>(&data)?,
            (path.clone(), s.port)
        );
        assert!(restore(&tmp.path().join("other.aaproj"), ctx.clone())?.is_none());
        drop(s);
        let mut server = None;
        for _ in 0..30 {
            if let Ok(Some(s)) = restore(&path, ctx.clone()) {
                server = Some(s);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        forget(&path)?;
        let s = server.context("恢复失败")?;
        assert_eq!(url, s.url);
        assert!(restore(&path, ctx)?.is_none());
        Ok(())
    }
}
