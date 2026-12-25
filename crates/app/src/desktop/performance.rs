use super::*;
use crate::engine::video_cache::{self, Operation, Report};

mod metrics;
pub(super) use metrics::Phases;
use metrics::{Samples, WINDOW};

const TIMING_NOTE: &str = "界面线程经过时间，包含同步等待。工作区和舞台是整次更新的子区间，跳过的区间不计入。未测 GPU 执行、后台解码或实际播放帧率。";

struct ProcessMemory {
    working_set: u64,
    private: u64,
    peak: u64,
}

impl ProcessMemory {
    fn summary(&self) -> String {
        format!(
            "进程工作集 {:.1} MiB · 私有提交 {:.1} MiB · 工作集峰值 {:.1} MiB",
            mib(self.working_set),
            mib(self.private),
            mib(self.peak)
        )
    }
}

#[cfg(windows)]
fn process_memory() -> Option<ProcessMemory> {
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
    (ok != 0).then_some(ProcessMemory {
        working_set: counters.WorkingSetSize as u64,
        private: counters.PrivateUsage as u64,
        peak: counters.PeakWorkingSetSize as u64,
    })
}

#[cfg(not(windows))]
fn process_memory() -> Option<ProcessMemory> {
    None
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
    samples: Samples,
    pub(super) phases: Phases,
    pending: Option<mpsc::Receiver<std::io::Result<Report>>>,
    report: Option<Report>,
    error: Option<&'static str>,
    confirm: Option<Operation>,
}
impl Panel {
    pub(super) fn record(&mut self, elapsed: Duration) {
        self.samples
            .record(elapsed, std::mem::take(&mut self.phases));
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
            Err(_) => {
                self.report = None;
                self.error = Some("无法启动缓存任务");
            }
        }
    }
    fn poll(&mut self, ctx: &e::Context) {
        let Some(rx) = &self.pending else { return };
        match rx.try_recv() {
            Ok(Ok(report)) => self.report = Some(report),
            Ok(Err(_)) => self.error = Some("缓存操作失败"),
            Err(mpsc::TryRecvError::Disconnected) => self.error = Some("缓存任务异常停止"),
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
        if let Some(error) = self.error {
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
        let state = if self.pending.is_some() {
            "（正在更新）"
        } else if self.error.is_some() {
            "（操作失败）"
        } else {
            ""
        };
        let Some(r) = &self.report else {
            return format!("视频代理 · 暂无统计{state}");
        };
        format!(
            "视频代理{state} · {} 帧 · {:.2} / {:.0} MiB\n上次操作移除 {} 帧 · 释放 {:.2} MiB · 未完成 {} 项",
            r.files,
            mib(r.bytes),
            mib(video_cache::BUDGET),
            r.removed,
            mib(r.freed),
            r.errors
        )
    }
}
fn cache_access_summary(hits: u64, misses: u64) -> String {
    let total = hits as f64 + misses as f64;
    if total == 0. {
        return "本次进程磁盘代理 · 尚无访问".into();
    }
    format!(
        "本次进程磁盘代理 · 命中率 {:.1}%（命中 {hits} / 未命中 {misses}）",
        100. * hits as f64 / total
    )
}

fn scene_load(scene: &V) -> String {
    if scene.is_null() {
        return "当前无场景".into();
    }
    let blocks = arr(scene, "script");
    let objects = arr(&scene["setup"], "objects");
    let actions: usize = blocks.iter().map(|b| arr(b, "actions").len()).sum();
    let audio = blocks
        .iter()
        .filter(|b| b["ttsConfig"]["audioPath"].is_string())
        .count();
    let clips = objects
        .iter()
        .filter(|o| o["videoClip"].is_object())
        .count();
    format!(
        "当前场景 · {:.2} 秒 · {} 个对象 · {} 个脚本块 · {actions} 个动作 · {audio} 个含音频的脚本块 · {clips} 个带剪辑设置的对象",
        length(scene) / 1000.,
        objects.len(),
        blocks.len()
    )
}

impl Studio {
    fn performance_feedback(&self) -> String {
        let Some(view) = &self.view else {
            return "舞台尚未初始化".into();
        };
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
    }

    fn performance_report(&self, pixels_per_point: f32) -> String {
        let load = scene_load(self.doc.scene());
        let on = |enabled| if enabled { "开" } else { "关" };
        let snap = on(self.timeline_snap);
        let grid = on(self.timeline_grid);
        let scrub = on(self.scrub.enabled);
        let playing = on(self.playing.is_some());
        let samples = self.performance.samples.summary();
        let (hits, misses) = video_cache::accesses();
        let accesses = cache_access_summary(hits, misses);
        let cache = self.performance.cache_summary();
        let feedback = self.performance_feedback();
        let memory = process_memory().map_or_else(|| "进程内存不可用".into(), |m| m.summary());
        format!(
            "AnimationAgent {} ({}) · 性能诊断\n{} / {} · 界面缩放 {pixels_per_point:.2} 像素/点\n\n\
             {samples}\n最近最多 {WINDOW} 次界面更新。{TIMING_NOTE}\n\n\
             复制时的场景与运行状态\n{load}\n播放 {playing} · 吸附 {snap} · 网格 {grid} · 拖动试听 {scrub}\n\
             {memory}\n{feedback}\n{accesses}\n{cache}",
            env!("CARGO_PKG_VERSION"),
            if cfg!(debug_assertions) {
                "Debug"
            } else {
                "Release"
            },
            std::env::consts::OS,
            std::env::consts::ARCH,
        )
    }

    pub(super) fn performance_window(&mut self, ctx: &e::Context) {
        if !self.performance.visible {
            return;
        }
        let feedback = self.performance_feedback();
        let (hits, misses) = video_cache::accesses();
        let scene = self.doc.scene();
        let project = if scene.is_null() {
            "当前无场景".into()
        } else {
            let state = if self.playing.is_some() {
                "播放中"
            } else {
                "暂停"
            };
            format!(
                "当前场景 · {} 个对象 · {} 个脚本块 · {state} {:.2} 秒",
                self.doc.objs().len(),
                arr(scene, "script").len(),
                self.time / 1000.,
            )
        };
        let panel = &mut self.performance;
        panel.poll(ctx);
        let mut visible = true;
        let mut copy = false;
        e::Window::new("性能诊断与视频代理缓存")
            .open(&mut visible)
            .default_width(560.)
            .vscroll(true)
            .show(ctx, |ui| {
                ui.strong(project);
                ui.horizontal_wrapped(|ui| {
                    let pause = if panel.samples.paused { "继续采样" } else { "暂停采样" };
                    if ui.small_button(pause).clicked() {
                        panel.samples.paused = !panel.samples.paused;
                    }
                    if ui.small_button("重置并采样").clicked() {
                        panel.samples.clear();
                        panel.samples.paused = false;
                    }
                });
                ui.label(panel.samples.summary());
                ui.weak(format!("最近最多 {WINDOW} 次界面更新。{TIMING_NOTE}"));
                ui.collapsing("长时间轴卡顿排查", |ui| {
                    ui.label("在问题场景重置采样，分别复现横向滚动、缩放或拖动播放头。每轮结束立即暂停采样并复制报告。报告中的场景、内存和缓存是复制时的状态。");
                    ui.label("对照时保持同一场景与操作，分别切换播放或拖动试听；也可用「窗口 → 折叠时间轴」对照舞台播放。比较工作区、舞台界面和整次更新的 P95，再看整次峰值对应的分段耗时。");
                });
                ui.separator();
                if let Some(memory) = process_memory() {
                    ui.label(memory.summary());
                }
                ui.label(feedback.as_str());
                ui.label(cache_access_summary(hits, misses));
                ui.separator();
                ui.strong(panel.cache_summary());
                panel.controls(ui);
                ui.separator();
                ui.collapsing("运行环境（本机查看）", |ui| {
                    ui.label(&self.tools.diagnostics);
                });
                copy = ui.button("复制性能报告").clicked();
                ui.weak("报告仅包含构建与平台类别、耗时和计数等汇总数据，以及相关开关状态。");
            });
        panel.visible = visible;
        if copy {
            ctx.copy_text(self.performance_report(ctx.pixels_per_point()));
            self.status = "已复制性能报告".into();
        }
    }
}

#[test]
fn performance_report_uses_scene_counts_and_omits_private_strings() {
    let mut studio = Studio::default();
    studio.doc.path = PathBuf::from("PRIVATE_PROJECT_PATH.anime");
    studio.tools.diagnostics = "PRIVATE_ADAPTER_AND_DRIVER".into();
    studio.doc.p = json!({
        "meta": {"name": "PRIVATE_PROJECT_NAME"},
        "episodes": [{"scenes": [{
            "id": "PRIVATE_SCENE_ID",
            "setup": {"objects": [{"name": "PRIVATE_OBJECT_NAME"}]},
            "script": [{
                "type": "dialogue",
                "text": "PRIVATE_DIALOGUE",
                "actions": [{"name": "PRIVATE_ACTION"}],
                "ttsConfig": {"audioPath": "PRIVATE_AUDIO_PATH.wav", "duration": 1_800_000}
            }]
        }]}]
    });
    let report = studio.performance_report(1.25);
    assert!(report.contains("界面缩放 1.25 像素/点"));
    assert!(report.contains("1800.00 秒 · 1 个对象 · 1 个脚本块 · 1 个动作 · 1 个含音频的脚本块"));
    assert!(!report.contains("PRIVATE_"));
    studio.doc.p = V::Null;
    assert!(studio.performance_report(1.).contains("当前无场景"));
}

#[test]
fn performance_cache_access_summary_handles_empty_and_large_counters() {
    assert!(cache_access_summary(0, 0).contains("尚无访问"));
    assert!(cache_access_summary(u64::MAX, u64::MAX).contains("50.0%"));
}
