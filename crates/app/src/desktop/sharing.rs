use super::*;
use crate::{package, project::share};
use rfd::{MessageButtons, MessageDialog, MessageDialogResult};

pub(super) fn confirm(title: &str, body: String) -> bool {
    MessageDialog::new()
        .set_title(title)
        .set_description(body)
        .set_buttons(MessageButtons::OkCancel)
        .show()
        == MessageDialogResult::Ok
}
pub(super) fn details(entries: &[String]) {
    MessageDialog::new()
        .set_title("素材核对结果")
        .set_description(entries.join("\n"))
        .show();
}
fn baseline() -> Option<PathBuf> {
    save_dialog()
        .set_title("选择双方开始编辑前的共同基准 .aaproj")
        .pick_file()
}
pub(super) fn extract(path: &Path) -> Result<Option<PathBuf>> {
    let Some((dest, base)) = extract_options(path, share::needs_base(path)?)? else {
        return Ok(None);
    };
    Ok(Some(share::unpack(path, &dest, base.as_deref())?))
}
pub(super) fn extract_options(
    path: &Path,
    needs_base: bool,
) -> Result<Option<(PathBuf, Option<PathBuf>)>> {
    let Some(dir) = rfd::FileDialog::new()
        .set_title("选择解包位置，将在其中新建工程目录")
        .pick_folder()
    else {
        return Ok(None);
    };
    let dest = dir.join(path.file_stem().context("无效包名")?);
    let base = if needs_base {
        let Some(base) = save_dialog()
            .set_title("选择含基准素材的本地工程")
            .pick_file()
        else {
            return Ok(None);
        };
        Some(base)
    } else {
        None
    };
    Ok(Some((dest, base)))
}
pub(super) fn merge_or_extract() -> Option<bool> {
    match MessageDialog::new()
        .set_title("打开差量包")
        .set_description("是 → 合并到当前工程，可撤销\n否 → 解包为独立工程\n取消 → 不导入")
        .set_buttons(MessageButtons::YesNoCancel)
        .show()
    {
        MessageDialogResult::Yes => Some(true),
        MessageDialogResult::No => Some(false),
        _ => None,
    }
}
impl Studio {
    pub(super) fn merge_pack(&mut self, path: &Path) -> Result<()> {
        use crate::project::merge;
        self.stop();
        self.doc.convert()?;
        self.doc.save()?;
        let fallback = if !merge::embedded(path)? {
            let Some(file) = save_dialog()
                .set_title("包内没有基准摘要，请选择双方编辑前的共同基准 .aaproj")
                .pick_file()
            else {
                return Ok(());
            };
            Some(file)
        } else {
            None
        };
        let mut decide = |c: merge::Conflict| -> Result<bool> {
            let text = format!(
                "{}\n\n本地   {}\n\n传入   {}\n\n是 → 保留本地版本\n否 → 采用传入版本\n取消 → 放弃整个合并",
                c.kind, c.local, c.incoming
            );
            match MessageDialog::new()
                .set_title("双方修改了同一项")
                .set_description(text)
                .set_buttons(MessageButtons::YesNoCancel)
                .show()
            {
                MessageDialogResult::Yes => Ok(false),
                MessageDialogResult::No => Ok(true),
                _ => anyhow::bail!("已取消合并，当前工程未改变"),
            }
        };
        let report = merge::apply(
            &mut self.doc,
            path,
            fallback.as_deref(),
            &mut decide,
            || {
                save_dialog()
                    .set_title("缺少复用的素材，请选择仍保留原文件的基准工程")
                    .pick_file()
            },
        )?;
        if report.changed {
            self.reset();
            self.targets.clear();
            self.path_editor = None;
            self.render_key.clear();
            if let Some(v) = &mut self.view {
                v.preview = None;
                v.gpu.clear();
            }
            self.status = format!(
                "已合并 · 处理 {} 处冲突 · 新增 {} 个素材文件 · 可撤销",
                report.conflicts, report.copied
            );
        } else {
            self.status = "已保留当前版本，无需更新".into();
        }
        Ok(())
    }

    pub(super) fn verify_assets(&mut self) -> Result<()> {
        self.doc.convert()?;
        self.doc.save()?;
        let index = package::index(&self.doc.path)?;
        self.doc.warnings = package::check(self.doc.root(), &index);
        if self.doc.warnings.is_empty() {
            self.status = "素材校验通过".into();
            return Ok(());
        }
        if confirm(
            "确认采用磁盘上的素材并更新 SHA-256？",
            self.doc.warnings.join("\n"),
        ) {
            self.doc.accept_changes()?;
            self.status = "素材指纹已更新".into();
            self.render_key.clear();
            if let Some(v) = &mut self.view {
                v.preview = None;
                v.gpu.clear();
            }
        }
        Ok(())
    }
    pub(super) fn share(&mut self, delta: bool) -> Result<()> {
        self.doc.convert()?;
        self.doc.save()?;
        let base = if delta {
            let Some(base) = baseline() else {
                return Ok(());
            };
            Some(base)
        } else {
            None
        };
        let path = self.doc.path.clone();
        self.status = "正在核对素材并预估分享包大小…".into();
        self.job(move || {
            Ok(Finished::Preview(
                share::Plan::new(&path, base.as_deref())?,
                delta,
            ))
        });
        Ok(())
    }
    pub(super) fn confirm_share(&mut self, plan: share::Plan, delta: bool) {
        self.status = "已取消打包".into();
        let summary = plan.summary();
        let paths = plan
            .sources
            .iter()
            .take(12)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        let more = if plan.sources.len() > 12 {
            format!("\n另有 {} 个文件", plan.sources.len() - 12)
        } else {
            String::new()
        };
        if confirm(
            if delta {
                "差量分享 · 接收方需要基准素材"
            } else {
                "完整分享"
            },
            format!("{summary}\n\n{paths}{more}"),
        ) && let Some(path) = rfd::FileDialog::new()
            .add_filter("AnimationAgent 分享包", &["aapack"])
            .set_file_name(if delta {
                "差量.aapack"
            } else {
                "分享.aapack"
            })
            .save_file()
        {
            self.status = format!("正在打包 · {summary}");
            self.job(move || {
                plan.write(&path)?;
                Ok(Finished::Shared(path))
            });
        }
    }
}
