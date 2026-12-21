//! Shared harness logic for the AnimationAgent UI benchmark.
//!
//! Everything in this crate is toolkit independent: CLI parsing, timing/recording,
//! layout constants, a small draw list ("scene") and a deterministic scene builder that
//! every adapter paints with its own native renderer.  No adapter may modify the frozen
//! workload in `aa-ui-bench`.
pub mod scene;
pub mod pngutil;

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use aa_ui_bench::{Fixture, Trace, trace};

pub use scene::{UiState, Scene, HitId};

/// Parsed command line arguments.  Required by the protocol:
/// `--case <name> --stress --warmup <sec> --seconds <sec> --out <dir>`.
#[derive(Clone, Debug)]
pub struct Args {
    pub case: String,
    pub stress: bool,
    pub warmup_ms: u64,
    pub seconds: f64,
    pub out: PathBuf,
    pub width: f32,
    pub height: f32,
    /// Run forever (manual UX inspection), no timing files are finalised until exit.
    pub manual: bool,
    /// Exit right after the first frame (startup measurement); writes startup.json.
    pub startup: bool,
    /// Optional path for an internally captured screenshot (adapter decides support).
    pub shot: Option<PathBuf>,
    /// Capture the screenshot after this many milliseconds of the measured phase.
    pub shot_ms: u64,
    /// Extra OS-input latency probing mode (adapter decides support).
    pub os_probe: bool,
    pub label: String,
    pub keep_stdout: bool,
}

impl Args {
    pub fn parse(label: &str) -> Args {
        let mut a = Args {
            case: "idle".into(),
            stress: false,
            warmup_ms: 5000,
            seconds: 30.0,
            out: PathBuf::from(format!("runs/{label}-idle")),
            width: 1360.0,
            height: 850.0,
            manual: false,
            startup: false,
            shot: None,
            shot_ms: 2000,
            os_probe: false,
            label: label.to_string(),
            keep_stdout: false,
        };
        let argv: Vec<String> = std::env::args().skip(1).collect();
        let mut i = 0;
        while i < argv.len() {
            let k = argv[i].as_str();
            let next = |i: &mut usize| -> String {
                *i += 1;
                argv.get(*i).cloned().unwrap_or_default()
            };
            match k {
                "--case" => a.case = next(&mut i),
                "--stress" => a.stress = true,
                "--warmup" => a.warmup_ms = (next(&mut i).parse::<f64>().unwrap_or(5.0) * 1000.0) as u64,
                "--seconds" => a.seconds = next(&mut i).parse().unwrap_or(30.0),
                "--out" => a.out = PathBuf::from(next(&mut i)),
                "--width" => a.width = next(&mut i).parse().unwrap_or(1360.0),
                "--height" => a.height = next(&mut i).parse().unwrap_or(850.0),
                "--manual" => a.manual = true,
                "--startup" => a.startup = true,
                "--shot" => a.shot = Some(PathBuf::from(next(&mut i))),
                "--shot-ms" => a.shot_ms = next(&mut i).parse().unwrap_or(2000),
                "--os-probe" => a.os_probe = true,
                "--help" | "-h" => {
                    println!("usage: <adapter> --case <blank|idle|hover|resize|tree|scrub|play|upload|chat|script> [--stress] [--warmup SEC] [--seconds SEC] [--out DIR] [--width W] [--height H] [--manual] [--startup]");
                    std::process::exit(0);
                }
                other => {
                    eprintln!("unknown argument: {other}");
                    std::process::exit(2);
                }
            }
            i += 1;
        }
        assert!(
            aa_ui_bench::CASES.contains(&a.case.as_str()),
            "unknown case {}",
            a.case
        );
        a
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    Warmup,
    Measure,
    Finished,
}

pub struct FrameInfo {
    /// Time fed to `trace()`; always 0 during warmup, starts again at 0 when measurement begins.
    pub ms: f64,
    pub trace: Trace,
    pub measuring: bool,
    pub phase: Phase,
    /// Milliseconds since the first frame callback.
    pub since_first_ms: f64,
    /// Milliseconds since the previous frame callback.
    pub delta_ms: Option<f64>,
}

/// R2: how long `--startup` keeps the first rendered window alive so that an
/// external observer can sample the real client area.  This hold is excluded
/// from the reported first-screen time.
pub const STARTUP_HOLD_MS: u64 = 6000;

/// The periodic update cadence (Hz) for the R2 workload.  `blank`, `idle`,
/// `hover`, `resize`, `tree`, `scrub` and `script` run at 60 Hz (tree's
/// non-stress case is also the throughput test); `play`/`upload` at 25 Hz.
pub fn cadence_hz(case: &str) -> Option<u32> {
    match case {
        "hover" | "resize" | "tree" | "scrub" | "script" => Some(60),
        "play" | "upload" => Some(25),
        _ => None,
    }
}

struct FrameRow {
    callback_ms: f64,
    submit_ms: Option<f64>,
    ui_ms: Option<f64>,
    input_to_submit_ms: Option<f64>,
}

#[derive(Clone)]
struct TickCtx {
    tick_ms: f64,
    phase: &'static str,
    cycle: u64,
    deadline_ms: Option<f64>,
    late_ms: Option<f64>,
}

struct TickRow {
    tick_ms: f64,
    phase: &'static str,
    cycle: u64,
    deadline_ms: Option<f64>,
    late_ms: Option<f64>,
    ui_ms: Option<f64>,
    trace_ms: f64,
    play_ms: u32,
    frame: usize,
    token_count: usize,
    scroll: f32,
    zoom: f32,
    docks: [f32; 3],
    stats: scene::SceneStats,
}

struct UpdateRow {
    ms: f64,
    play_ms: u32,
    frame: usize,
    token_count: usize,
    scroll: f32,
    zoom: f32,
    docks: [f32; 3],
}

pub struct Bench {
    pub args: Args,
    pub fixture: Option<Fixture>,
    pub total: u32,
    pub created: Instant,
    created_wall: SystemTime,
    pub ui: UiState,
    first_frame_at: Option<Instant>,
    measure_start: Option<Instant>,
    last_frame_at: Option<Instant>,
    frames: Vec<FrameRow>,
    updates: Vec<UpdateRow>,
    ready_printed: bool,
    finished: bool,
    pub notes: Vec<(String, String)>,
    pub frames_seen: u64,
    pub last_trace: Option<Trace>,
    pub shot_taken: bool,
    pub os_probe_input_ms: Option<f64>,
    exit_reason: Option<String>,
    // ---- UI Quick R2 instrumentation -------------------------------------
    renders: Vec<(Instant, &'static str)>,
    ticks: Vec<TickRow>,
    last_begin: Option<TickCtx>,
    planned_deadline: Option<Instant>,
    planned_cycle: Option<u64>,
    skipped_cycles: u64,
    first_render_at: Option<Instant>,
    first_render_source: Option<&'static str>,
    last_scene_stats: Option<scene::SceneStats>,
}

/// Build a UTF-8 string of the chat stream containing exactly `n` Unicode scalar values.
pub fn chat_prefix(n: usize) -> String {
    const CYCLE: &str = "场景一：你好，AnimationAgent！继续检查台词和动作。 ";
    let chars: Vec<char> = CYCLE.chars().collect();
    let mut s = String::with_capacity(n * 3);
    for i in 0..n {
        s.push(chars[i % chars.len()]);
    }
    s
}

impl Bench {
    pub fn new(label: &str) -> Bench {
        // Start the in-process stopwatch before argument parsing and fixture
        // construction.  The adapter binary's main immediately calls `run`,
        // which calls `Bench::new` as its first statement.
        let created = Instant::now();
        let created_wall = SystemTime::now();
        let args = Args::parse(label);
        // `blank` must not construct the fixture at all.
        let fixture = if args.case == "blank" {
            None
        } else {
            Some(Fixture::new(args.stress))
        };
        let total = fixture.as_ref().map(|f| f.duration()).unwrap_or(1);
        if let Err(e) = fs::create_dir_all(&args.out) {
            eprintln!("cannot create out dir {}: {e}", args.out.display());
        }
        let mut ui = UiState::default();
        ui.label = label.to_string();
        if let Some(f) = &fixture {
            ui.script_chars = f.paragraphs.iter().map(|p| p.chars().count()).sum::<usize>()
                + f.paragraphs.len().saturating_sub(1);
        }
        Bench {
            args,
            fixture,
            total,
            created,
            created_wall,
            ui,
            first_frame_at: None,
            measure_start: None,
            last_frame_at: None,
            frames: Vec::new(),
            updates: Vec::new(),
            ready_printed: false,
            finished: false,
            notes: Vec::new(),
            frames_seen: 0,
            last_trace: None,
            shot_taken: false,
            os_probe_input_ms: None,
            exit_reason: None,
            renders: Vec::new(),
            ticks: Vec::new(),
            last_begin: None,
            planned_deadline: None,
            planned_cycle: None,
            skipped_cycles: 0,
            first_render_at: None,
            first_render_source: None,
            last_scene_stats: None,
        }
    }

    pub fn note(&mut self, key: &str, value: impl Into<String>) {
        self.notes.push((key.to_string(), value.into()));
    }

    pub fn elapsed_ms(&self, now: Instant) -> f64 {
        now.duration_since(self.created).as_secs_f64() * 1000.0
    }

    /// Call once at the start of every UI frame, before building the scene.
    pub fn begin(&mut self, now: Instant) -> FrameInfo {
        if self.first_frame_at.is_none() {
            self.first_frame_at = Some(now);
        }
        let first = self.first_frame_at.unwrap();
        if self.measure_start.is_none() {
            let warm = Duration::from_millis(self.args.warmup_ms);
            if now.duration_since(first) >= warm {
                self.measure_start = Some(first + warm);
            }
        }
        let since_first = now.duration_since(first).as_secs_f64() * 1000.0;
        let delta = self
            .last_frame_at
            .map(|p| now.duration_since(p).as_secs_f64() * 1000.0);
        self.last_frame_at = Some(now);
        let (ms, measuring, phase) = match self.measure_start {
            Some(m) if now >= m => {
                let ms = now.duration_since(m).as_secs_f64() * 1000.0;
                if !self.args.manual && ms >= self.args.seconds * 1000.0 {
                    (ms, true, Phase::Finished)
                } else {
                    (ms, true, Phase::Measure)
                }
            }
            _ => (0.0, false, Phase::Warmup),
        };
        let t = trace(&self.args.case, ms.max(0.0) as u64, self.total);
        self.last_trace = Some(clone_trace(&t));
        self.last_scene_stats = None;
        if let Some(m) = self.measure_start {
            if now >= m {
                let hz = cadence_hz(&self.args.case).unwrap_or(1);
                let tick_ms = now.duration_since(m).as_secs_f64() * 1000.0;
                let cycle = ((tick_ms / 1000.0) * hz as f64).floor().max(0.0) as u64;
                let (deadline_ms, late_ms) = match self.planned_deadline {
                    Some(d) => {
                        let rel = d.duration_since(m).as_secs_f64() * 1000.0;
                        let late = if now >= d {
                            now.duration_since(d).as_secs_f64() * 1000.0
                        } else {
                            -d.duration_since(now).as_secs_f64() * 1000.0
                        };
                        (Some(rel), Some(late))
                    }
                    None => (None, None),
                };
                self.last_begin = Some(TickCtx {
                    tick_ms,
                    phase: if phase == Phase::Finished { "finished" } else { "measure" },
                    cycle,
                    deadline_ms,
                    late_ms,
                });
            }
        }
        FrameInfo {
            ms,
            trace: t,
            measuring,
            phase,
            since_first_ms: since_first,
            delta_ms: delta,
        }
    }

    /// Record the shared draw-list counts for the scene being built in this
    /// frame.  Called by every adapter after its `build_*` call.  These are
    /// logical draw-list nodes, not backend tessellated triangles.
    pub fn record_scene(&mut self, stats: scene::SceneStats) {
        self.last_scene_stats = Some(stats);
    }

    /// Record one observed render/render-notification boundary.  Callers must
    /// only use this for an actual render observation: egui's `App::ui`
    /// callback, Slint's `AfterRendering` notifier, or iced's
    /// `RedrawRequested` window event.  None is an OS present timestamp.
    pub fn record_render(&mut self, at: Instant, source: &'static str) {
        if self.first_render_at.is_none() {
            self.first_render_at = Some(at);
            self.first_render_source = Some(source);
        }
        self.renders.push((at, source));
    }

    /// R2 absolute-deadline periodic tick.  The grid is anchored at the first
    /// UI frame (the 2000 ms warmup is an integral number of all R2 periods).
    /// Returns the time to the next grid deadline strictly after `now`; any
    /// deadlines missed while the previous frame was running are skipped.
    pub fn next_tick_in(&mut self, now: Instant) -> Option<Duration> {
        if self.args.manual || self.args.startup {
            return None;
        }
        let hz = cadence_hz(&self.args.case)?;
        // An unsolicited early frame must not move the pending timer earlier
        // or consume the next grid slot.
        if let Some(d) = self.planned_deadline {
            if d > now {
                return Some(d.duration_since(now));
            }
        }
        let anchor = self.first_frame_at?;
        let elapsed_ns = now.duration_since(anchor).as_nanos();
        let cycle = (elapsed_ns * hz as u128 / 1_000_000_000) + 1;
        let target_ns = (cycle * 1_000_000_000 + (hz as u128 / 2)) / hz as u128;
        let target = anchor + Duration::from_nanos(target_ns as u64);
        if let Some(prev) = self.planned_cycle {
            self.skipped_cycles += cycle.saturating_sub(prev as u128 + 1) as u64;
        }
        self.planned_cycle = Some(cycle as u64);
        self.planned_deadline = Some(target);
        Some(target.saturating_duration_since(now))
    }

    /// Compatibility helper for adapters that cannot pass submit timestamps.
    pub fn end(&mut self, now: Instant, ui_ms: f64) {
        self.end_full(now, Some(ui_ms), None, None);
    }

    /// Call once after the frame has been handed to the toolkit's renderer.
    /// `submit_ms` must only be given if the adapter really observed the submit/present
    /// boundary; otherwise leave it `None` (it is written as an empty CSV field).
    pub fn end_full(
        &mut self,
        now: Instant,
        ui_ms: Option<f64>,
        submit_ms: Option<f64>,
        input_to_submit_ms: Option<f64>,
    ) {
        let delta = self
            .last_frame_at
            .map(|p| (now.duration_since(p).as_secs_f64() * 1000.0).max(0.0));
        if self.measure_start.is_some_and(|m| now >= m) && !self.args.manual {
            let m = self.measure_start.unwrap();
            let cb = now.duration_since(m).as_secs_f64() * 1000.0;
            self.frames.push(FrameRow {
                callback_ms: cb,
                submit_ms,
                ui_ms,
                input_to_submit_ms,
            });
            if let Some(t) = &self.last_trace {
                self.updates.push(UpdateRow {
                    ms: cb,
                    play_ms: t.play_ms,
                    frame: t.frame,
                    token_count: t.token_count,
                    scroll: t.scroll,
                    zoom: t.zoom,
                    docks: t.docks,
                });
            }
            if let Some(ctx) = self.last_begin.take() {
                if let Some(t) = &self.last_trace {
                    self.ticks.push(TickRow {
                        tick_ms: ctx.tick_ms,
                        phase: ctx.phase,
                        cycle: ctx.cycle,
                        deadline_ms: ctx.deadline_ms,
                        late_ms: ctx.late_ms,
                        ui_ms,
                        trace_ms: ctx.tick_ms,
                        play_ms: t.play_ms,
                        frame: t.frame,
                        token_count: t.token_count,
                        scroll: t.scroll,
                        zoom: t.zoom,
                        docks: t.docks,
                        stats: self.last_scene_stats.unwrap_or_default(),
                    });
                }
            }
        }
        self.frames_seen += 1;
        if !self.ready_printed {
            self.ready_printed = true;
            let first_frame_unix_ms = self
                .first_frame_at
                .map(|f| self.created_wall.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as i64 + f.saturating_duration_since(self.created).as_millis() as i64)
                .unwrap_or(0);
            self.print_line(&format!(
                "AA_BENCH_READY pid={} label={} case={} stress={} warmup_ms={} seconds={} frames={} delta={} first_frame_unix_ms={}",
                std::process::id(),
                self.args.label,
                self.args.case,
                self.args.stress,
                self.args.warmup_ms,
                self.args.seconds,
                self.frames_seen,
                delta.map(|d| format!("{d:.3}")).unwrap_or_else(|| "na".into()),
                first_frame_unix_ms,
            ));
            if self.args.startup {
                let d = self
                    .first_frame_at
                    .map(|f| f.saturating_duration_since(self.created).as_secs_f64() * 1000.0)
                    .unwrap_or(-1.0);
                self.print_line(&format!("AA_BENCH_STARTUP first_ui_tick_after_run_entry_ms={d:.3}"));
            }
        }
    }

    pub fn print_line(&self, s: &str) {
        println!("{s}");
        let _ = std::io::stdout().flush();
    }

    /// True once the measured phase has reached `--seconds`; in startup mode
    /// only after the first frame was kept on screen for `STARTUP_HOLD_MS`.
    pub fn should_exit(&self, now: Instant) -> bool {
        if self.finished || self.args.manual {
            return false;
        }
        if self.args.startup {
            return self
                .first_frame_at
                .is_some_and(|f| now.duration_since(f) >= Duration::from_millis(STARTUP_HOLD_MS));
        }
        match self.measure_start {
            Some(m) => now.duration_since(m).as_secs_f64() >= self.args.seconds && self.frames_seen > 0,
            None => false,
        }
    }

    pub fn wakeup_in(&self, now: Instant) -> Option<Duration> {
        if self.args.manual {
            return None;
        }
        if self.args.startup {
            let first = self.first_frame_at?;
            let target = first + Duration::from_millis(STARTUP_HOLD_MS);
            return Some(target.saturating_duration_since(now));
        }
        let first = self.first_frame_at?;
        let target = if let Some(m) = self.measure_start {
            m + Duration::from_secs_f64(self.args.seconds.max(0.0))
        } else {
            first + Duration::from_millis(self.args.warmup_ms)
        };
        Some(target.saturating_duration_since(now))
    }

    pub fn last_scroll_for_scene(&self) -> f32 {
        self.last_trace.as_ref().map(|t| t.scroll).unwrap_or(0.0)
    }

    pub fn measuring_elapsed_ms(&mut self, now: Instant) -> Option<f64> {
        self.measure_start
            .map(|m| (now.duration_since(m).as_secs_f64() * 1000.0).max(0.0))
    }

    pub fn finish(&mut self, reason: &str) {
        if self.finished {
            return;
        }
        self.finished = true;
        self.exit_reason = Some(reason.to_string());
        let out = self.args.out.clone();
        let _ = fs::create_dir_all(&out);
        // frames.csv
        if let Ok(f) = File::create(out.join("frames.csv")) {
            let mut w = BufWriter::new(f);
            let _ = writeln!(w, "callback_ms,submit_ms,ui_ms,input_to_submit_ms");
            for r in &self.frames {
                let _ = writeln!(
                    w,
                    "{:.3},{},{},{:.3}",
                    r.callback_ms,
                    r.submit_ms.map(|v| format!("{v:.3}")).unwrap_or_default(),
                    r.ui_ms.map(|v| format!("{v:.3}")).unwrap_or_default(),
                    r.input_to_submit_ms.map(|v| format!("{v:.3}")).unwrap_or_default()
                );
            }
            let _ = w.flush();
        }
        if let Ok(f) = File::create(out.join("updates.csv")) {
            let mut w = BufWriter::new(f);
            let _ = writeln!(w, "ms,play_ms,frame,token_count,scroll,zoom,dock_left,dock_right,dock_bottom");
            for u in &self.updates {
                let _ = writeln!(
                    w,
                    "{:.3},{},{},{},{:.6},{:.6},{:.1},{:.1},{:.1}",
                    u.ms,
                    u.play_ms,
                    u.frame,
                    u.token_count,
                    u.scroll,
                    u.zoom,
                    u.docks[0],
                    u.docks[1],
                    u.docks[2]
                );
            }
            let _ = w.flush();
        }
        // R2 actual render/render-notification observations inside the
        // measured window [measure_start, measure_start + seconds).
        if let Ok(f) = File::create(out.join("renders.csv")) {
            let mut w = BufWriter::new(f);
            let _ = writeln!(w, "render_ms,interval_ms,source");
            let mut prev: Option<Instant> = None;
            if let Some(m) = self.measure_start {
                let limit = Duration::from_secs_f64(self.args.seconds.max(0.0));
                for (at, source) in &self.renders {
                    if *at < m || at.duration_since(m) >= limit {
                        continue;
                    }
                    let rel = at.duration_since(m).as_secs_f64() * 1000.0;
                    let interval = prev
                        .map(|p| at.saturating_duration_since(p).as_secs_f64() * 1000.0)
                        .map(|v| format!("{v:.3}"))
                        .unwrap_or_default();
                    let _ = writeln!(w, "{rel:.3},{interval},{source}");
                    prev = Some(*at);
                }
            }
            let _ = w.flush();
        }
        // R2 UI tick ledger: every measured App::ui callback / Slint tick /
        // iced Tick, including the final boundary row (phase=finished).
        if let Ok(f) = File::create(out.join("ticks.csv")) {
            let mut w = BufWriter::new(f);
            let _ = writeln!(
                w,
                "tick_ms,phase,cycle,deadline_ms,late_ms,ui_ms,trace_ms,play_ms,frame,token_count,scroll,zoom,dock_left,dock_right,dock_bottom,total_nodes,text_nodes,tree_rows_drawn,tree_rows_total,visible_clips,peaks_bars,bubbles_drawn,key_dots,subtitle_boxes"
            );
            for r in &self.ticks {
                let _ = writeln!(
                    w,
                    "{:.3},{},{},{},{},{},{:.3},{},{},{},{:.6},{:.6},{:.1},{:.1},{:.1},{},{},{},{},{},{},{},{},{}",
                    r.tick_ms,
                    r.phase,
                    r.cycle,
                    r.deadline_ms.map(|v| format!("{v:.3}")).unwrap_or_default(),
                    r.late_ms.map(|v| format!("{v:.3}")).unwrap_or_default(),
                    r.ui_ms.map(|v| format!("{v:.3}")).unwrap_or_default(),
                    r.trace_ms,
                    r.play_ms,
                    r.frame,
                    r.token_count,
                    r.scroll,
                    r.zoom,
                    r.docks[0], r.docks[1], r.docks[2],
                    r.stats.total_nodes, r.stats.text_nodes, r.stats.tree_rows_drawn, r.stats.tree_rows_total,
                    r.stats.visible_clips, r.stats.peaks_bars, r.stats.bubbles_drawn, r.stats.key_dots, r.stats.subtitle_boxes
                );
            }
            let _ = w.flush();
        }
        let json_escape = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let mut meta = String::from("{\n");
        let push = |m: &mut String, k: &str, v: String, last: bool| {
            m.push_str(&format!(
                "  \"{}\": {}{}\n",
                k,
                v,
                if last { "" } else { "," }
            ));
        };
        push(&mut meta, "adapter", format!("\"{}\"", json_escape(&self.args.label)), false);
        push(&mut meta, "case", format!("\"{}\"", self.args.case), false);
        push(&mut meta, "stress", self.args.stress.to_string(), false);
        push(&mut meta, "warmup_ms", self.args.warmup_ms.to_string(), false);
        push(&mut meta, "seconds", format!("{}", self.args.seconds), false);
        push(&mut meta, "width_logical", format!("{}", self.args.width), false);
        push(&mut meta, "height_logical", format!("{}", self.args.height), false);
        push(&mut meta, "frames_seen", self.frames_seen.to_string(), false);
        push(&mut meta, "measured_frames", self.frames.len().to_string(), false);
        push(
            &mut meta,
            "first_frame_after_process_start_ms",
            self.first_frame_at
                .map(|t| format!("{:.3}", t.duration_since(self.created).as_secs_f64() * 1000.0))
                .unwrap_or_else(|| "null".into()),
            false,
        );
        push(
            &mut meta,
            "measured_span_ms",
            self.frames
                .last()
                .map(|f| format!("{:.3}", f.callback_ms))
                .unwrap_or_else(|| "null".into()),
            false,
        );
        push(&mut meta, "exit_reason", format!("\"{}\"", json_escape(reason)), false);
        push(&mut meta, "pid", std::process::id().to_string(), false);
        push(&mut meta, "harness_crate_version", format!("\"{}\"", env!("CARGO_PKG_VERSION")), false);
        push(
            &mut meta,
            "first_render_after_run_entry_ms",
            self.first_render_at
                .map(|t| format!("{:.3}", t.duration_since(self.created).as_secs_f64() * 1000.0))
                .unwrap_or_else(|| "null".into()),
            false,
        );
        push(
            &mut meta,
            "first_render_source",
            match self.first_render_source {
                Some(s) => format!("\"{s}\""),
                None => "null".into(),
            },
            false,
        );
        push(
            &mut meta,
            "tick_hz",
            cadence_hz(&self.args.case)
                .map(|v| v.to_string())
                .unwrap_or_else(|| "null".into()),
            false,
        );
        push(&mut meta, "scheduled_skipped_cycles", self.skipped_cycles.to_string(), false);
        push(&mut meta, "startup_hold_ms", STARTUP_HOLD_MS.to_string(), false);
        for (i, (k, v)) in self.notes.iter().enumerate() {
            let last = i + 1 == self.notes.len();
            push(&mut meta, &json_escape(k), format!("\"{}\"", json_escape(v)), last);
        }
        if self.notes.is_empty() {
            // remove trailing comma
            if meta.ends_with(",\n") {
                meta.truncate(meta.len() - 2);
                meta.push('\n');
            }
        }
        meta.push_str("}\n");
        let _ = fs::write(out.join("meta.json"), meta);
        if self.args.startup {
            let _ = fs::write(
                out.join("startup.json"),
                format!(
                    "{{\"first_ui_tick_after_run_entry_ms\": {:.3}, \"first_render_after_run_entry_ms\": {}, \"first_render_source\": {}, \"frames_seen\": {}, \"startup_hold_ms\": {}}}\n",
                    self.first_frame_at
                        .map(|t| t.duration_since(self.created).as_secs_f64() * 1000.0)
                        .unwrap_or(-1.0),
                    self.first_render_at
                        .map(|t| format!("{:.3}", t.duration_since(self.created).as_secs_f64() * 1000.0))
                        .unwrap_or_else(|| "null".into()),
                    match self.first_render_source {
                        Some(s) => format!("\"{s}\""),
                        None => "null".into(),
                    },
                    self.frames_seen,
                    STARTUP_HOLD_MS
                ),
            );
        }
        self.print_line(&format!(
            "AA_BENCH_DONE label={} case={} stress={} frames={} reason={}",
            self.args.label, self.args.case, self.args.stress, self.frames_seen, reason
        ));
    }
}

fn clone_trace(t: &Trace) -> Trace {
    Trace {
        cursor: t.cursor,
        docks: t.docks,
        scroll: t.scroll,
        play_ms: t.play_ms,
        zoom: t.zoom,
        token_count: t.token_count,
        frame: t.frame,
    }
}

/// Approximate display width of a char at a given font size (logical px).
pub fn char_width(c: char, size: f32) -> f32 {
    if c.is_ascii() {
        size * 0.56
    } else if matches!(c, '─' | '│' | '·' | '…' | '“' | '”' | '（' | '）' | '【' | '】') {
        size
    } else {
        size
    }
}

pub fn text_width(s: &str, size: f32) -> f32 {
    s.chars().map(|c| char_width(c, size)).sum()
}

/// Truncate to max pixel width, appending an ellipsis when it does not fit.
pub fn fit_text(s: &str, max_w: f32, size: f32) -> String {
    if text_width(s, size) <= max_w {
        return s.to_string();
    }
    let mut out = String::new();
    let mut w = 0.0;
    for c in s.chars() {
        let cw = char_width(c, size);
        if w + cw > max_w - size {
            break;
        }
        out.push(c);
        w += cw;
    }
    out.push('…');
    out
}

/// Greedy character-based wrapping using the same metric for all toolkits.
pub fn wrap_text(s: &str, max_w: f32, size: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for raw in s.split('\n') {
        let mut cur = String::new();
        let mut w = 0.0;
        for c in raw.chars() {
            let cw = char_width(c, size);
            if w + cw > max_w && !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
                w = 0.0;
            }
            cur.push(c);
            w += cw;
        }
        lines.push(cur);
    }
    lines
}

pub fn fmt_time(ms: u32) -> String {
    let total_s = ms / 1000;
    let m = total_s / 60;
    let s = total_s % 60;
    format!("{m:02}:{s:02}.{:03}", ms % 1000)
}

/// Read a CSV file written by this harness into rows of strings.
pub fn read_csv(path: &Path) -> Vec<Vec<String>> {
    let text = fs::read_to_string(path).unwrap_or_default();
    let mut out = Vec::new();
    for line in text.lines().skip(1) {
        out.push(line.split(',').map(|s| s.to_string()).collect());
    }
    out
}

pub fn write_csv(path: &Path, header: &[&str], rows: &[Vec<String>]) {
    if let Some(p) = path.parent() {
        let _ = fs::create_dir_all(p);
    }
    if let Ok(f) = File::create(path) {
        let mut w = BufWriter::new(f);
        let _ = writeln!(w, "{}", header.join(","));
        for r in rows {
            let _ = writeln!(w, "{}", r.join(","));
        }
    }
}
