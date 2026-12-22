//! Read-only snapshot of the decoder catalog, never the user's final selection.
use super::*;
use crate::project::imports::Batch;
use std::fmt::Write;

pub(super) fn snapshot(batch: &Batch) -> Option<String> {
    if batch.stages.is_empty()
        && !batch.items.iter().any(|item| {
            matches!(
                item.origin.as_str(),
                "SWF" | "FLA/XFL" | "FLA/XFL 序列" | "PSD 图层" | "PSD 智能对象预览" | "PSD 合成图"
            )
        })
    {
        return None;
    }
    let mut text = format!(
        "导入兼容性报告 · 全批次候选：{} 项素材，{} 个场景（非最终导入数量）\n",
        batch.items.len(),
        batch.stages.len()
    );
    for notice in &batch.notices {
        let _ = writeln!(text, "{notice}");
    }
    for (index, stage) in batch.stages.iter().enumerate() {
        let _ = writeln!(
            text,
            "\n场景 {} · {} · {} × {} · {} fps · {} 帧 · {} 个对象",
            index + 1,
            stage.title,
            stage.width,
            stage.height,
            stage.fps,
            stage.frames,
            arr(&stage.scene["setup"], "objects").len()
        );
        for note in &stage.notes {
            let _ = writeln!(text, "  • {note}");
        }
    }
    Some(text)
}

#[derive(Default)]
pub(super) struct State {
    pending: Option<mpsc::Receiver<Option<String>>>,
    last: Option<String>,
    pub(super) open: bool,
}

impl State {
    // The worker sends the snapshot before handing the batch to the private import dialog.
    pub(super) fn listen(&mut self) -> mpsc::Sender<Option<String>> {
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        tx
    }

    pub(super) fn button(&mut self, ui: &mut Ui) {
        if self.last.is_some()
            && ui
                .small_button("导入报告")
                .on_hover_text("查看最近一次导入预检，包括未确认的候选项")
                .clicked()
        {
            self.open = true;
        }
    }

    pub(super) fn show(&mut self, ui: &Ui, importing: bool) -> bool {
        if importing && let Some(rx) = self.pending.take() {
            self.last = rx.try_recv().ok().flatten();
            self.open = self.last.is_some();
        }
        let Some(text) = self.last.as_ref().filter(|_| self.open) else {
            return false;
        };
        let modal = e::Modal::new(e::Id::unique("import-compatibility")).show(ui.ctx(), |ui| {
            let screen = ui.ctx().content_rect();
            ui.set_width((screen.width() - 64.).clamp(260., 620.));
            ui.heading("导入兼容性报告");
            ui.weak("仅列出解析器已知的限制和转换结果。请对照原稿复核遮罩、混合与时间轴。");
            ui.separator();
            e::ScrollArea::vertical()
                .max_height(screen.height() * 0.55)
                .show(ui, |ui| {
                    ui.label(text);
                });
            ui.horizontal(|ui| {
                if ui.button("复制报告").clicked() {
                    ui.ctx().copy_text(text.clone());
                }
                if ui
                    .button(if importing {
                        "继续选择（尚未导入）"
                    } else {
                        "关闭"
                    })
                    .clicked()
                {
                    ui.close();
                }
            });
        });
        if modal.should_close() {
            self.open = false;
            ui.ctx().request_repaint();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_only_for_supported_batches_and_keeps_reasons() -> Result<()> {
        assert!(snapshot(&Batch::default()).is_none());
        let dir = tempfile::tempdir()?;
        std::fs::write(
            dir.path().join("DOMDocument.xml"),
            r#"<DOMDocument><timelines>
            <DOMTimeline name="片尾"><layers><DOMLayer><frames>
            <DOMFrame soundName="voice"><elements/></DOMFrame>
            </frames></DOMLayer></layers></DOMTimeline></timelines></DOMDocument>"#,
        )?;
        let batch = Batch::load(vec![dir.path().to_owned()], false)?;
        let report = snapshot(&batch).unwrap();
        for label in ["非最终导入数量", "FLA/XFL", "场景 1 · 片尾", "音轨未导入"] {
            assert!(report.contains(label), "{report}");
        }
        Ok(())
    }
}
