use super::*;
use std::sync::{Arc, Mutex};
type Job = Arc<Mutex<Option<String>>>;
fn key() -> e::Id {
    e::Id::unique("postflight-job")
}
pub(super) fn open(ui: &Ui) -> Result<()> {
    let Some(path) = rfd::FileDialog::new()
        .add_filter("视频", &["mp4", "mov", "webm", "mkv", "m4v"])
        .pick_file()
    else {
        return Ok(());
    };
    let job = Job::default();
    let worker = Arc::downgrade(&job);
    let ctx = ui.ctx().clone();
    std::thread::Builder::new()
        .name("postflight".into())
        .spawn(move || {
            let result =
                crate::media::video::postflight::scan(&path, || worker.strong_count() == 0)
                    .unwrap_or_else(|err| format!("检测失败：{err:#}"));
            if let Some(job) = worker.upgrade() {
                *job.lock().unwrap() = Some(result);
                ctx.request_repaint();
            }
        })?;
    ui.data_mut(|d| d.insert_temp(key(), job));
    Ok(())
}
pub(super) fn show(ui: &Ui) {
    let Some(job) = ui.data(|d| d.get_temp::<Job>(key())) else {
        return;
    };
    let text = job.lock().unwrap().clone();
    let modal = e::Modal::new(key()).show(ui.ctx(), |ui| {
        ui.set_max_width(420.);
        ui.heading("已导出视频检测");
        if let Some(report) = &text {
            ui.label(report);
            if ui.button("复制结果").clicked() {
                ui.ctx().copy_text(report.clone());
            }
        } else {
            ui.spinner();
            ui.label("正在本地检查近黑画面、静音和音频峰值…");
        }
        if ui
            .button(if text.is_some() {
                "关闭"
            } else {
                "取消检测"
            })
            .clicked()
        {
            ui.close();
        }
    });
    if modal.should_close() {
        ui.data_mut(|d| d.remove::<Job>(key()));
    }
}
