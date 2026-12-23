use super::*;
use crate::engine::video_cache::{self, Operation, Report};
use std::collections::VecDeque;

const WINDOW: usize = 240;
#[cfg(windows)]
fn process_memory() -> Option<String> {
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        Threading::GetCurrentProcess,
    };
    let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
    counters.cb = std::mem::size_of_val(&counters) as u32;
    // SAFETY: the current-process pseudo-handle needs no close; the API accepts
    // the extended layout when the buffer length is the size of that layout.
    let ok = unsafe {
        K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut counters).cast(), counters.cb)
    };
    (ok != 0).then(|| {
        format!(
            "进程工作集 {:.1} MiB · 私有提交 {:.1} MiB · 工作集峰值 {:.1} MiB",
            mib(counters.WorkingSetSize as u64),
            mib(counters.PrivateUsage as u64),
            mib(counters.PeakWorkingSetSize as u64)
        )
    })
}
#[cfg(all(test, windows))]
#[test]
fn performance_working_set_available() {
    assert!(process_memory().is_some());
}

fn mib(bytes: u64) -> f64 {
    bytes as f64 / 1048576.
}

#[derive(Default)]
pub(super) struct Panel {
    visible: bool,
    samples: VecDeque<f32>,
    pending: Option<mpsc::Receiver<std::io::Result<Report>>>,
    report: Option<Report>,
    error: Option<String>,
    confirm: Option<Operation>,
}
impl Panel {
    pub(super) fn record(&mut self, elapsed: Duration) {
        if self.samples.len() == WINDOW {
            self.samples.pop_front();
        }
        self.samples.push_back(elapsed.as_secs_f32() * 1000.);
    }
    fn summary(&self) -> String {
        let mut times: Vec<_> = self.samples.iter().copied().collect();
        if times.is_empty() {
            return "等待界面采样".into();
        }
        times.sort_unstable_by(f32::total_cmp);
        let count = times.len();
        let average = times.iter().sum::<f32>() / count as f32;
        let p95 = times[(count * 95).div_ceil(100) - 1];
        let slow = times.iter().filter(|&&t| t > 33.33).count();
        format!(
            "界面更新 · 最近 {count} 次\n平均 {average:.2} ms · P95 {p95:.2} ms · 峰值 {:.2} ms\n超过 33.33 ms：{slow} 次",
            times[count - 1]
        )
    }
    pub(super) fn open(&mut self) {
        self.visible = true;
        self.confirm = None;
        self.start(Operation::Scan);
    }
    fn start(&mut self, op: Operation) {
        if self.pending.is_some() {
            return;
        }
        self.error = None;
        self.confirm = None;
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new()
            .name("video-cache-management".into())
            .spawn(move || {
                let _ = tx.send(video_cache::run(op));
            }) {
            Ok(_) => self.pending = Some(rx),
            Err(e) => self.error = Some(e.to_string()),
        }
    }
    fn poll(&mut self, ctx: &e::Context) {
        let Some(rx) = &self.pending else { return };
        match rx.try_recv() {
            Ok(Ok(report)) => self.report = Some(report),
            Ok(Err(e)) => self.error = Some(format!("缓存操作失败：{e}")),
            Err(mpsc::TryRecvError::Disconnected) => self.error = Some("缓存任务异常停止".into()),
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(150));
                return;
            }
        }
        self.pending = None;
        if self.error.is_some() {
            self.report = None;
        }
    }
    fn controls(&mut self, ui: &mut Ui) {
        ui.weak("本机全部工程共享的磁盘预览帧。导出读取原片。清理不删除原素材或反馈检查点；继续预览会重新生成代理。");
        if let Some(error) = &self.error {
            ui.colored_label(C::YELLOW, error);
        }
        if self.pending.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("后台处理缓存…");
            });
        } else if let Some(op) = self.confirm {
            ui.label(if op == Operation::Clear {
                "确认清空全部工程的视频代理帧？"
            } else {
                "确认按修改时间从旧到新清理，直到不超过 512 MiB？"
            });
            ui.horizontal(|ui| {
                if ui.button("确认清理").clicked() {
                    self.start(op);
                }
                if ui.button("取消").clicked() {
                    self.confirm = None;
                }
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                if ui.button("刷新占用").clicked() {
                    self.start(Operation::Scan);
                }
                if ui
                    .add_enabled(
                        self.report
                            .as_ref()
                            .is_some_and(|r| r.bytes > video_cache::BUDGET),
                        e::Button::new("清理超额"),
                    )
                    .clicked()
                {
                    self.confirm = Some(Operation::Trim);
                }
                if ui
                    .add_enabled(
                        self.report.as_ref().is_some_and(|r| r.files > 0),
                        e::Button::new("清空视频代理…"),
                    )
                    .clicked()
                {
                    self.confirm = Some(Operation::Clear);
                }
            });
        }
        if self.pending.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(150));
        }
    }
    fn cache_summary(&self) -> String {
        let Some(r) = &self.report else {
            return "视频代理 · 暂无统计".into();
        };
        format!(
            "视频代理 · {} 帧 · {:.2} / {:.0} MiB\n本次移除 {} 帧 · 释放 {:.2} MiB · 未完成 {} 项",
            r.files,
            mib(r.bytes),
            mib(video_cache::BUDGET),
            r.removed,
            mib(r.freed),
            r.errors
        )
    }
}
impl Studio {
    pub(super) fn performance_window(&mut self, ctx: &e::Context) {
        let panel = &mut self.performance;
        if !panel.visible {
            return;
        }
        panel.poll(ctx);
        let mut visible = true;
        let (hits, misses) = video_cache::accesses();
        let rate = if hits + misses == 0 {
            "尚无访问".to_string()
        } else {
            format!(
                "{:.1}%（命中 {hits} / 未命中 {misses}）",
                100. * hits as f64 / (hits + misses) as f64
            )
        };
        let summary = format!("{}\n本次进程磁盘代理命中率：{rate}", panel.summary());
        #[cfg(windows)]
        let summary = format!(
            "{summary}\n{}",
            process_memory().unwrap_or_else(|| "进程内存暂不可用".into())
        );
        let scenes = arr(&self.doc.p, "episodes")
            .iter()
            .map(|ep| arr(ep, "scenes").len())
            .sum::<usize>();
        let project = format!(
            "工程 {scenes} 个场景 · 当前 {} 个对象 · {} 个脚本块\n播放位置 {:.2} 秒 · {}",
            self.doc.objs().len(),
            arr(self.doc.scene(), "script").len(),
            self.time / 1000.,
            if self.playing.is_some() {
                "播放中"
            } else {
                "暂停"
            }
        );
        let feedback = self.view.as_ref().map_or_else(
            || "舞台尚未初始化".to_owned(),
            |view| {
                let worker = view.stage.worker_status();
                let (steps, count, bytes) = worker
                    .as_ref()
                    .map_or_else(|| view.stage.renderer().feedback_stats(), |s| s.stats);
                let state = if worker.as_ref().is_some_and(|s| !s.error.is_empty()) {
                    "异常"
                } else if view.stage.pending() || worker.as_ref().is_some_and(|s| s.busy) {
                    "处理中"
                } else {
                    "空闲"
                };
                format!(
                    "预览 {state} · 上次反馈定位 {steps} 帧\n反馈检查点 {count} 份 · 约 {:.2} MiB",
                    mib(bytes)
                )
            },
        );
        e::Window::new("性能诊断与视频代理缓存")
            .open(&mut visible)
            .default_width(470.)
            .vscroll(true)
            .show(ctx, |ui| {
                ui.strong(project.as_str());
                ui.separator();
                ui.label(summary.as_str());
                ui.weak(
                    "仅统计主界面 CPU 更新耗时，不含 GPU 提交、等待刷新或后台解码。不是视频帧率。",
                );
                if ui.small_button("重置采样").clicked() {
                    panel.samples.clear();
                }
                ui.label(feedback.as_str());
                ui.separator();
                let cache = panel.cache_summary();
                ui.strong(cache.as_str());
                panel.controls(ui);
                ui.separator();
                ui.collapsing("运行环境", |ui| {
                    ui.label(&self.tools.diagnostics);
                });
                if ui.button("复制性能报告").clicked() {
                    ctx.copy_text(format!(
                        "{}\n{project}\n{summary}\n{feedback}\n{cache}",
                        self.tools.diagnostics
                    ));
                    self.status = "已复制性能报告（不含工程路径与素材内容）".into();
                }
            });
        panel.visible = visible;
    }
}

#[test]
fn performance_samples_are_bounded_and_percentiles_ignore_evicted_spikes() {
    let mut p = Panel::default();
    p.record(Duration::from_secs(30));
    for i in 0..WINDOW {
        p.record(Duration::from_millis(if i < 228 { 10 } else { 50 }));
    }
    assert_eq!(p.samples.len(), WINDOW);
    let summary = p.summary();
    for part in ["平均 12.00", "P95 10.00", "峰值 50.00", "12 次"] {
        assert!(summary.contains(part), "{summary}");
    }
}
