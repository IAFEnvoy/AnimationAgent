use super::*;
use crate::document::Document;
use serde_json::json;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Selection {
    pub project: PathBuf,
    scene: (usize, usize, String),
    object: String,
    asset: String,
    url: String,
    group: &'static str,
}
impl Selection {
    pub fn current(doc: &Document) -> Option<Self> {
        let obj = &doc.objs()[doc.selected()?];
        let group = match obj["type"].as_str()? {
            "background" => "backgrounds",
            "prop" => "props",
            _ => return None,
        };
        let asset = crate::render::material(&doc.p, obj);
        if asset["type"] != "video"
            || obj["aaVideoAudioOnly"] == true
            || asset["id"] != obj["refId"]
        {
            return None;
        }
        Some(Self {
            project: doc.path.clone(),
            scene: (
                doc.ep,
                doc.sc,
                doc.scene()["id"].as_str().unwrap_or_default().into(),
            ),
            object: doc.object.clone(),
            asset: asset["id"].as_str()?.into(),
            url: asset["url"].as_str()?.into(),
            group,
        })
    }
    pub fn path(&self, doc: &Document) -> Result<PathBuf> {
        crate::render::resolve(doc.root(), &self.url)
    }
    fn check(&self, doc: &Document) -> Result<()> {
        ensure!(
            Self::current(doc).as_ref() == Some(self),
            "工程、场景、选中对象或素材已改变，请重新选择原视频"
        );
        Ok(())
    }
    // Clone the asset instead of mutating it: shared instances and detached
    // audio must retain the old reference. All clip/transform fields stay put.
    pub fn rebind(&self, doc: &mut Document, url: &str) -> Result<()> {
        self.check(doc)?;
        let index = doc.selected().context("未选中视频")?;
        let mut asset = crate::render::material(&doc.p, &doc.objs()[index]).clone();
        let id = crate::editor::uid();
        asset["id"] = json!(id);
        asset["url"] = json!(url);
        asset["name"] = json!(format!(
            "{} · 补帧",
            asset["name"].as_str().unwrap_or("视频")
        ));
        asset["createdAt"] = json!(crate::editor::now());
        asset
            .as_object_mut()
            .context("无效素材")?
            .remove("aaSource");
        crate::document::push(&mut doc.p["assets"], self.group, asset);
        doc.scene_mut()["setup"]["objects"][index]["refId"] = json!(id);
        Ok(())
    }
    pub fn install(&self, doc: &mut Document, staged: tempfile::NamedTempFile) -> Result<()> {
        self.check(doc)?;
        ensure!(
            !doc.import_only && crate::package::native(&doc.path),
            "请先转换并保存为本地工程"
        );
        let root = doc.root().canonicalize()?;
        let dir = root.join("assets").canonicalize()?;
        ensure!(
            dir.starts_with(&root) && staged.path().parent() == Some(dir.as_path()),
            "素材目录已改变"
        );
        let name = format!("{}.mp4", crate::editor::uid());
        let dest = dir.join(&name);
        let url = format!("assets/{name}");
        // Publish without overwriting. A failed copy/publication must not save
        // unrelated edits or consume redo history.
        staged
            .persist_noclobber(&dest)
            .context("无法发布补帧素材")?;
        let commit = (|| -> Result<()> {
            // Existing dirty edits get their own undo step.
            doc.save()?;
            self.check(doc)?;
            let _guard = crate::editor::lock(&doc.path)?;
            ensure!(
                crate::editor::load_local(&doc.path)? == doc.p,
                "工程已在外部修改，请刷新后重试"
            );
            let before = doc.p.clone();
            let rebind = self.rebind(doc, &url);
            let mut next = std::mem::replace(&mut doc.p, before);
            rebind?;
            crate::editor::sync_legacy(&mut next)?;
            // Local package write atomically replaces the project as its last
            // fallible step. No fallible reload between commit and undo update.
            crate::package::write_local(&doc.path, &next, None, true)?;
            doc.install_merge(next);
            Ok(())
        })();
        if let Err(err) = commit {
            if let Err(cleanup) = std::fs::remove_file(&dest) {
                return Err(err.context(format!(
                    "替换失败，无法清理新素材 {}：{cleanup}",
                    dest.display()
                )));
            }
            return Err(err);
        }
        // Keep the published asset after undo so redo can resolve it.
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Stamp(u64, std::time::SystemTime);
impl Stamp {
    pub fn read(path: &Path) -> Result<Self> {
        Self::from_metadata(path.metadata()?)
    }
    fn from_metadata(m: std::fs::Metadata) -> Result<Self> {
        ensure!(m.is_file(), "导出路径不是文件");
        Ok(Self(m.len(), m.modified()?))
    }
}

pub(super) fn stage(root: &Path, path: &Path, stamp: &Stamp) -> Result<tempfile::NamedTempFile> {
    let root = root.canonicalize()?;
    let dir = root.join("assets");
    std::fs::create_dir_all(&dir)?;
    let dir = dir.canonicalize()?;
    ensure!(dir.starts_with(&root), "素材目录越界");
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    let mut input = std::fs::File::open(path)?;
    ensure!(
        Stamp::from_metadata(input.metadata()?)? == *stamp && Stamp::read(path)? == *stamp,
        "导出文件已变更"
    );
    let size = std::io::copy(&mut input, &mut tmp)?;
    ensure!(
        size == stamp.0
            && Stamp::from_metadata(input.metadata()?)? == *stamp
            && Stamp::read(path)? == *stamp,
        "复制时导出文件发生变化"
    );
    tmp.as_file().sync_all().context("无法写入完整补帧素材")?;
    Ok(tmp)
}
