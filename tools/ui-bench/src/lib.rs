//! Frozen AnimationAgent workloads, independent of any GUI, project or DLL.
pub mod theme;
pub const MASCOT: &[u8] = include_bytes!("../mascot.png");
pub const SCRIPT: &[u8] = include_bytes!("../script.png");
pub const MENUS: [&str; 9] = [
    "文件", "编辑", "视图", "插入", "修改", "控制", "窗口", "AI", "帮助",
];
pub const LANES: [(&str, u32, u32); 5] = [
    ("台词", 20, 45),
    ("动作", 51, 66),
    ("音频", 78, 96),
    ("口型", 106, 123),
    ("字幕", 130, 147),
];
pub const GUTTER: f32 = 65.;
pub const CASES: [&str; 10] = [
    "blank", "idle", "hover", "resize", "tree", "scrub", "play", "upload", "chat", "script",
];
pub const WIDTH: usize = 1920;
pub const HEIGHT: usize = 1080;
pub struct Clip {
    pub start: u32,
    pub end: u32,
    pub line: String,
    pub peaks: [u8; 64],
    pub keys: [u32; 4],
}
pub struct Fixture {
    pub tree: Vec<String>,
    pub clips: Vec<Clip>,
    pub messages: Vec<String>,
    pub paragraphs: Vec<String>,
}
fn rows(n: usize, labels: &[&str]) -> Vec<String> {
    (0..n)
        .map(|i| format!("{:05}  {}", i + 1, labels[i % labels.len()]))
        .collect()
}
impl Fixture {
    pub fn new(stress: bool) -> Self {
        let s = if stress { 10 } else { 1 };
        let mut state = 42u32;
        let mut random = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            state
        };
        let mut start = 0;
        let clips = rows(
            s * 500,
            &[
                "你……真的决定要走了吗？",
                "Scene 02 ｜ 清晨，城门外。",
                "等等，等等！",
                "风把灯笼吹得一晃一晃的。",
            ],
        )
        .into_iter()
        .map(|line| {
            let dur = 800 + random() % 3201;
            let end = start + dur;
            let peaks = std::array::from_fn(|j| {
                if (24..33).contains(&j) {
                    0
                } else {
                    (random() >> 24) as u8
                }
            });
            let keys = [0, 1, 2, 3].map(|i| start + dur * (2 * i + 1) / 8);
            let clip = Clip {
                start,
                end,
                line,
                peaks,
                keys,
            };
            start = end;
            clip
        })
        .collect();
        Self {
            clips,
            tree: rows(
                1000 * s,
                &[
                    "人物组 / 主角 · 第二阶段",
                    "    眼睛 / 左眼",
                    "    嘴型 / 微笑",
                    "道具 · 红色灯笼",
                    "背景 / 长路径测试 / 古代城镇 / 场景资源 / 夜间城门外的街道与远景灯光.png",
                ],
            ),
            messages: rows(
                200 * s,
                &[
                    "把刚才这段对白改得更自然些。",
                    "可以。保留停顿，把第二句提前 0.3 秒，再让主角回头。\n涉及 2 段字幕与 4 个动作关键帧。",
                    "素材：C:/Demo/Project/VeryLongNameWithoutSpaces012345678901234567890123456789/城门.png",
                ],
            ),
            paragraphs: rows(
                1000 * s,
                &[
                    "【外景 · 黄昏】远处灯火亮起，城门缓慢关闭。",
                    "阿宁（回头）：你说，明天我们还会在这里见面吗？",
                    "旁白：那时他们还不知道，下一次见面已经是三年以后。",
                ],
            ),
        }
    }
    pub fn duration(&self) -> u32 {
        self.clips.last().unwrap().end
    }
    pub fn visible(&self, start: u32, end: u32) -> &[Clip] {
        let a = self.clips.partition_point(|c| c.end <= start);
        let b = self.clips.partition_point(|c| c.start < end);
        &self.clips[a..a.max(b)]
    }
}
#[derive(Debug, PartialEq)]
pub struct Trace {
    pub cursor: [f32; 2],
    pub docks: [f32; 3],
    pub scroll: f32,
    pub play_ms: u32,
    pub zoom: f32,
    pub token_count: usize,
    pub frame: usize,
}
/// All animated inputs derive from elapsed wall time, never the draw count.
pub fn trace(case: &str, ms: u64, total: u32) -> Trace {
    assert!(CASES.contains(&case) && total > 0);
    let wave = |period: u64| 1. - ((ms % period) as f32 * 2. / period as f32 - 1.).abs();
    let mut t = Trace {
        cursor: [0.5, 0.5],
        docks: [
            theme::DEFAULT_LEFT_DOCK_SIZE,
            theme::DEFAULT_RIGHT_DOCK_SIZE,
            theme::DEFAULT_BOTTOM_DOCK_SIZE,
        ],
        scroll: 0.,
        play_ms: 0,
        zoom: 1.,
        token_count: 0,
        frame: 0,
    };
    match case {
        "hover" => t.cursor = [wave(2700), wave(1700)],
        "resize" => {
            t.docks = [
                180. + 120. * wave(2600),
                240. + 140. * wave(3400),
                150. + 130. * wave(2100),
            ]
        }
        "tree" | "script" => t.scroll = wave(8000),
        "scrub" => {
            t.play_ms = (wave(6000) * (total - 1) as f32) as u32;
            t.zoom = 1. + 15. * wave(5000);
        }
        "play" | "upload" => {
            t.play_ms = ((ms / 40 * 40) % total as u64) as u32;
            t.frame = (ms / 40 % 4) as usize;
        }
        "chat" => t.token_count = (ms / 50) as usize,
        _ => {}
    }
    t
}
/// Four prebuilt RGBA8 frames. Generate outside timed loops, upload only on frame change.
pub fn frame(index: usize) -> Vec<u8> {
    let mut v = Vec::with_capacity(WIDTH * HEIGHT * 4);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let lit = (x / 80 + y / 80) % 2 == 0;
            v.extend_from_slice(
                if (x as i32 - 420 - 320 * (index % 4) as i32).pow(2) + (y as i32 - 540).pow(2)
                    < 180 * 180
                {
                    &[132, 194, 255, 255]
                } else if lit {
                    &[44, 50, 60, 255]
                } else {
                    &[37, 40, 46, 255]
                },
            );
        }
    }
    v
}
#[test]
fn ranges() {
    for heavy in [false, true] {
        let f = Fixture::new(heavy);
        assert_eq!(f.visible(0, f.duration()).len(), f.clips.len());
        for c in &f.clips {
            assert_eq!(f.visible(c.start, c.end).len(), 1);
            assert!(c.keys.iter().all(|&t| t >= c.start && t < c.end));
        }
        for name in CASES {
            for ms in (0..60000).step_by(17) {
                let t = trace(name, ms, f.duration());
                assert!(t.play_ms < f.duration() && t.frame < 4);
            }
        }
    }
}
#[test]
fn buffers() {
    assert_eq!(frame(0).len(), WIDTH * HEIGHT * 4);
    assert_ne!(frame(0), frame(1));
    assert_eq!(trace("idle", 0, 100), trace("idle", 42000, 100));
}
