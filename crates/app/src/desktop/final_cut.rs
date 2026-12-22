use super::*;
use serde_json::{Value, json};
use std::sync::Arc;

fn key() -> e::Id {
    e::Id::unique("final-cut-report")
}

pub(super) fn open(ui: &Ui, app: &Studio) -> Result<()> {
    let s = app.doc.scene();
    let args = json!({"scene":s["id"],"revision":crate::editor::version(s)});
    let report = crate::mcp::final_cut::check(s, &args, Some((&app.doc.p, app.doc.root())))?;
    ui.data_mut(|d| d.insert_temp(key(), Arc::new(report)));
    Ok(())
}

pub(super) fn show(ui: &Ui) {
    let Some(report) = ui.data(|d| d.get_temp::<Arc<Value>>(key())) else {
        return;
    };
    let modal=e::Modal::new(e::Id::unique("final-cut-dialog")).show(ui.ctx(),|ui|{
        ui.set_width((ui.ctx().content_rect().width()-64.).clamp(260.,620.));
        ui.heading("成片检查 · 当前场景快照");
        ui.label(format!("{}  ·  {} ms  ·  视频 {}  ·  错误 {}  ·  提示 {}",report["scene"],report["duration_ms"],report["videos"],report["errors"],report["warnings"]));
        ui.weak("已检查本地素材引用、时间轴、语速和 9 个布局采样点。未解码音视频，导出后仍需试听、看片。");
        ui.separator();
        e::ScrollArea::vertical().max_height(ui.ctx().content_rect().height()*0.5).show(ui,|ui|{
            if report["issues"].as_array().is_some_and(Vec::is_empty){ui.label("未发现问题");}
            for issue in crate::timeline::arr(&report,"issues"){
                let mut label=if issue["severity"]=="error" {"错误"}else{"提示"}.to_string();
                for field in ["location","object","reference"]{if let Some(value)=issue[field].as_str(){label.push_str(" · ");label.push_str(value);}}
                if let Some(t)=issue["time_ms"].as_f64(){label.push_str(&format!(" · {t:.0} ms"));}
                ui.strong(label);
                ui.label(issue["message"].as_str().unwrap_or_default());
                ui.separator();
            }
            if report["truncated"]==true {ui.label("仅展示部分问题，修正后请重新检查。");}
        });
        ui.horizontal(|ui|{
            if ui.button("复制报告").clicked(){ui.ctx().copy_text(report.to_string());}
            if ui.button("关闭").clicked(){ui.close();}
        });
    });
    if modal.should_close() {
        ui.data_mut(|d| d.remove::<Arc<Value>>(key()));
    }
}
