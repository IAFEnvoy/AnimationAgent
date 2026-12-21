//! Toolkit-independent draw list + deterministic builders for the two benchmark windows.
//!
//! Adapters translate `Node` into their own native drawing primitives and translate their
//! native pointer/keyboard events back into `UiState` mutations.  The geometry, data and
//! visible-item counts are therefore identical for every toolkit.
use aa_ui_bench::{Fixture, Trace, theme, GUTTER, LANES, MENUS};
use crate::{fit_text, fmt_time, text_width, wrap_text};

pub type R = [f32; 4];

#[inline]
pub fn rr(x: f32, y: f32, w: f32, h: f32) -> R {
    [x, y, w.max(0.0), h.max(0.0)]
}

#[inline]
pub fn contains(r: &R, x: f32, y: f32) -> bool {
    x >= r[0] && y >= r[1] && x <= r[0] + r[2] && y <= r[1] + r[3]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Col(pub u8, pub u8, pub u8);

pub const fn rgb(r: u8, g: u8, b: u8) -> Col {
    Col(r, g, b)
}
const fn th(c: [u8; 3]) -> Col {
    Col(c[0], c[1], c[2])
}

pub const BG: Col = rgb(25, 27, 32);
pub const CHROME: Col = th(theme::CHROME);
pub const SURFACE: Col = th(theme::SURFACE);
pub const LINE: Col = th(theme::LINE);
pub const MUTED: Col = th(theme::MUTED);
pub const ACCENT: Col = th(theme::ACCENT);
pub const TEXT: Col = rgb(216, 219, 225);
pub const FAINT: Col = rgb(140, 148, 160);
pub const INPUT_BG: Col = rgb(27, 30, 35);
pub const HOVER_BG: Col = rgb(57, 62, 71);
pub const SELECT_BG: Col = rgb(47, 78, 107);
pub const BLUE: Col = rgb(46, 111, 184);
pub const AMBER: Col = rgb(184, 134, 79);
pub const GREEN: Col = rgb(95, 148, 130);
pub const SUBTITLE_BG: Col = rgb(58, 63, 74);
pub const BUBBLE_USER: Col = rgb(46, 79, 109);
pub const BUBBLE_AGENT: Col = rgb(43, 48, 56);
pub const BORDER: Col = rgb(70, 77, 90);
pub const STREAM_CARET: Col = rgb(140, 220, 160);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImgId {
    Mascot,
    Script,
    Stage,
}

#[derive(Clone, Debug)]
pub enum Node {
    Rect {
        r: R,
        fill: Col,
        radius: f32,
        stroke: Option<(Col, f32)>,
    },
    Text {
        r: R,
        text: String,
        size: f32,
        color: Col,
        bold: bool,
        align: Align,
        clip: Option<R>,
    },
    Line {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        color: Col,
        width: f32,
    },
    Image {
        r: R,
        id: ImgId,
    },
    Peaks {
        x0: f32,
        x1: f32,
        base_y: f32,
        max_h: f32,
        peaks: [u8; 64],
        color: Col,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitId {
    Menu(usize),
    MenuItem(usize),
    DocTab(usize),
    Tool(usize),
    TreeNode(usize),
    PlayPause,
    StepBack,
    StepFwd,
    Timeline,
    TimelineTab(usize),
    PropTab(usize),
    PropRow(usize),
    Send,
    StopGen,
    DialogOk,
    SplitLeft,
    SplitRight,
    SplitBottom,
    SplitScript,
    Mascot,
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub id: HitId,
    pub r: R,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SceneStats {
    pub visible_clips: usize,
    pub peaks_bars: usize,
    pub key_dots: usize,
    pub subtitle_boxes: usize,
    pub timeline_text_labels: usize,
    pub tree_rows_drawn: usize,
    pub tree_rows_total: usize,
    pub bubbles_drawn: usize,
    pub text_nodes: usize,
    pub total_nodes: usize,
    pub hit_regions: usize,
}

pub struct Scene {
    pub width: f32,
    pub height: f32,
    pub nodes: Vec<Node>,
    pub hits: Vec<Hit>,
    pub stats: SceneStats,
    // Geometry useful for event routing; filled by the builders.
    pub tree_rect: Option<R>,
    pub timeline_rect: Option<R>,
    pub timeline_start_ms: f32,
    pub timeline_span_ms: f32,
    pub editor_rect: Option<R>,
    pub chat_input_rect: Option<R>,
    pub script_rect: Option<R>,
}

/// State mutated by real pointer/keyboard input (manual UX mode).  Trace-driven
/// benchmark cases read their animated variables from `Trace` instead.
#[derive(Clone, Debug)]
pub struct UiState {
    pub label: String,
    pub renderer_label: String,
    /// Real OS pointer position, only set by adapters in manual/OS-probe mode.
    pub pointer: Option<[f32; 2]>,
    pub drag: Option<HitId>,
    pub menu_open: Option<usize>,
    pub dialog: Option<String>,
    pub status: String,
    pub tree_frac: f32,
    pub tree_selected: usize,
    pub dock: [f32; 3],
    pub play_ms: u32,
    pub zoom: f32,
    pub doc_tab: usize,
    pub tool: usize,
    pub prop_tab: usize,
    pub timeline_tab: usize,
    pub script_ratio: f32,
    pub script_frac: f32,
    pub script_chars: usize,
    pub input_text: String,
    pub chat_scroll_frac: f32,
    pub script_cursor: usize,
    pub hovered_tree_row: Option<usize>,
    pub file_menu_open_manual: bool,
}

impl Default for UiState {
    fn default() -> UiState {
        UiState {
            label: String::new(),
            renderer_label: "egui".into(),
            pointer: None,
            drag: None,
            menu_open: None,
            dialog: None,
            status: String::new(),
            tree_frac: 0.0,
            tree_selected: 4,
            dock: [
                theme::DEFAULT_LEFT_DOCK_SIZE,
                theme::DEFAULT_RIGHT_DOCK_SIZE,
                theme::DEFAULT_BOTTOM_DOCK_SIZE,
            ],
            play_ms: 0,
            zoom: 1.0,
            doc_tab: 0,
            tool: 0,
            prop_tab: 0,
            timeline_tab: 0,
            script_ratio: 0.52,
            script_frac: 0.0,
            script_chars: 0,
            input_text: String::new(),
            chat_scroll_frac: 0.0,
            script_cursor: 0,
            hovered_tree_row: None,
            file_menu_open_manual: false,
        }
    }
}

impl Scene {
    pub fn new(width: f32, height: f32) -> Scene {
        Scene {
            width,
            height,
            nodes: Vec::with_capacity(256),
            hits: Vec::new(),
            stats: SceneStats::default(),
            tree_rect: None,
            timeline_rect: None,
            timeline_start_ms: 0.0,
            timeline_span_ms: 1.0,
            editor_rect: None,
            chat_input_rect: None,
            script_rect: None,
        }
    }

    #[inline]
    pub fn fill(&mut self, r: R, c: Col) {
        self.nodes.push(Node::Rect {
            r,
            fill: c,
            radius: 0.0,
            stroke: None,
        });
    }

    #[inline]
    pub fn round(&mut self, r: R, c: Col, radius: f32) {
        self.nodes.push(Node::Rect {
            r,
            fill: c,
            radius,
            stroke: None,
        });
    }

    #[inline]
    pub fn frame(&mut self, r: R, fill: Col, radius: f32, stroke: Col, sw: f32) {
        self.nodes.push(Node::Rect {
            r,
            fill,
            radius,
            stroke: Some((stroke, sw)),
        });
    }

    #[inline]
    pub fn outline(&mut self, r: R, c: Col, sw: f32) {
        self.nodes.push(Node::Rect {
            r,
            fill: Col(0, 0, 0),
            radius: 0.0,
            stroke: Some((c, sw)),
        });
    }

    #[inline]
    pub fn line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, c: Col, width: f32) {
        self.nodes.push(Node::Line {
            x1,
            y1,
            x2,
            y2,
            color: c,
            width,
        });
    }

    #[inline]
    pub fn image(&mut self, r: R, id: ImgId) {
        self.nodes.push(Node::Image { r, id });
    }

    /// Body text (13 logical px, left aligned, vertically centred in `r`).
    pub fn text(&mut self, x: f32, y: f32, w: f32, h: f32, text: impl Into<String>, color: Col) {
        self.text_styled(x, y, w, h, text, 13.0, color, false, Align::Left, None);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn text_styled(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        text: impl Into<String>,
        size: f32,
        color: Col,
        bold: bool,
        align: Align,
        clip: Option<R>,
    ) {
        let s: String = text.into();
        if s.is_empty() {
            return;
        }
        self.stats.text_nodes += 1;
        self.nodes.push(Node::Text {
            r: rr(x, y, w, h),
            text: s,
            size,
            color,
            bold,
            align,
            clip,
        });
    }

    pub fn hit(&mut self, id: HitId, r: R) {
        self.hits.push(Hit { id, r });
    }

    pub fn hit_test(&self, x: f32, y: f32) -> Option<HitId> {
        for h in self.hits.iter().rev() {
            if contains(&h.r, x, y) {
                return Some(h.id);
            }
        }
        None
    }

    pub fn finish_stats(&mut self) {
        self.stats.total_nodes = self.nodes.len();
        self.stats.hit_regions = self.hits.len();
    }
}

// ---------------------------------------------------------------------------
// Interaction (manual UX mode)
// ---------------------------------------------------------------------------

impl UiState {
    pub fn pointer_down(&mut self, x: f32, y: f32, scene: &Scene) -> Option<HitId> {
        let hit = scene.hit_test(x, y)?;
        self.pointer = Some([x, y]);
        match hit {
            HitId::SplitLeft | HitId::SplitRight | HitId::SplitBottom | HitId::SplitScript => {
                self.drag = Some(hit);
            }
            HitId::Menu(i) => {
                self.menu_open = if self.menu_open == Some(i) { None } else { Some(i) };
            }
            HitId::MenuItem(i) => {
                let label = menu_item_label(self.menu_open.unwrap_or(0), i);
                self.menu_open = None;
                self.dialog = Some(format!("菜单动作：{label}"));
                self.status = format!("已触发菜单：{label}");
            }
            HitId::DocTab(i) => {
                self.doc_tab = i;
                self.status = format!("已切换文档标签 {i}");
            }
            HitId::Tool(i) => {
                self.tool = i;
                self.status = format!("已选择工具 {i}");
            }
            HitId::TreeNode(i) => {
                self.tree_selected = i;
                self.status = format!("已选中对象 {i}");
            }
            HitId::PlayPause => {
                self.dialog = None;
                self.status = "播放/暂停".into();
            }
            HitId::StepBack => {
                self.play_ms = self.play_ms.saturating_sub(1000);
            }
            HitId::StepFwd => {
                self.play_ms = self.play_ms.saturating_add(1000);
            }
            HitId::Timeline => {
                if let Some(tr) = scene.timeline_rect {
                    let x0 = tr[0] + GUTTER;
                    let frac = ((x - x0) / (tr[2] - GUTTER).max(1.0)).clamp(0.0, 1.0);
                    self.play_ms = (scene.timeline_start_ms
                        + frac * scene.timeline_span_ms)
                        .clamp(0.0, scene.timeline_start_ms + scene.timeline_span_ms)
                        as u32;
                    self.zoom = 1.0;
                    self.status = format!("定位到 {}", fmt_time(self.play_ms));
                }
            }
            HitId::TimelineTab(i) => self.timeline_tab = i,
            HitId::PropTab(i) => self.prop_tab = i,
            HitId::PropRow(_) => {}
            HitId::Send => {
                let t = self.input_text.trim().to_string();
                if !t.is_empty() {
                    self.status = format!("已发送给 Agent：{}", fit_text(&t, 120.0, 13.0));
                    self.input_text.clear();
                }
            }
            HitId::StopGen => self.status = "已停止生成".into(),
            HitId::DialogOk => {
                self.dialog = None;
                self.menu_open = None;
            }
            HitId::Mascot => self.status = "AnimationAgent".into(),
        }
        Some(hit)
    }

    pub fn pointer_move(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.pointer = Some([x, y]);
        if let Some(d) = self.drag {
            match d {
                HitId::SplitLeft => {
                    self.dock[0] = (x - theme::TOOL_COLUMN_WIDTH).clamp(
                        theme::MIN_DOCK_SIZE,
                        (w * 0.45).max(theme::MIN_DOCK_SIZE),
                    );
                }
                HitId::SplitRight => {
                    self.dock[1] = (w - x).clamp(theme::MIN_DOCK_SIZE, (w * 0.45).max(theme::MIN_DOCK_SIZE));
                }
                HitId::SplitBottom => {
                    let status = theme::STATUS_BAR_HEIGHT;
                    self.dock[2] = (h - status - y).clamp(
                        theme::MIN_DOCK_SIZE,
                        (h * 0.55).max(theme::MIN_DOCK_SIZE),
                    );
                }
                HitId::SplitScript => {
                    self.script_ratio = (x / w.max(1.0)).clamp(0.28, 0.80);
                }
                _ => {}
            }
        }
    }

    pub fn pointer_up(&mut self) {
        self.drag = None;
    }

    pub fn scroll(&mut self, x: f32, y: f32, dy: f32, scene: &Scene) {
        if let Some(tr) = scene.tree_rect {
            if contains(&tr, x, y) {
                let step = -dy * 0.0012;
                self.tree_frac = (self.tree_frac + step).clamp(0.0, 1.0);
            }
        }
        if let Some(er) = scene.editor_rect {
            if contains(&er, x, y) {
                let step = -dy * 0.0008;
                self.script_frac = (self.script_frac + step).clamp(0.0, 1.0);
            }
        }
    }
}

fn menu_item_label(menu: usize, item: usize) -> &'static str {
    const COMMON: [&str; 6] = ["新建", "打开…", "保存", "另存为…", "导出…", "关闭"];
    const AI: [&str; 3] = ["打开 Agent 面板", "新建对话", "清除上下文"];
    let _ = menu;
    if menu == 7 {
        AI.get(item).copied().unwrap_or("菜单项")
    } else {
        COMMON.get(item).copied().unwrap_or("菜单项")
    }
}

fn menu_items(menu: usize) -> &'static [&'static str] {
    if menu == 7 {
        &["打开 Agent 面板", "新建对话", "清除上下文"]
    } else {
        &["新建", "打开…", "保存", "另存为…", "导出…", "关闭"]
    }
}

// ---------------------------------------------------------------------------
// Editor window
// ---------------------------------------------------------------------------

fn panel(s: &mut Scene, r: R, c: Col) {
    s.fill(r, c);
}

fn top_bar(s: &mut Scene, ui: &UiState, w: f32, h: f32, title: &str, menu_w: &mut Vec<R>, hover: Option<[f32; 2]>, open: Option<usize>, draw_menus: &[&str]) {
    let hh = theme::TOP_BAR_HEIGHT;
    s.fill(rr(0.0, 0.0, w, hh), CHROME);
    s.line(0.0, hh - 0.5, w, hh - 0.5, LINE, 1.0);
    let mut x = 12.0;
    let title_w = text_width(title, 13.0) + 24.0;
    s.text_styled(x, 0.0, title_w, hh, title, 13.0, ACCENT, true, Align::Left, None);
    x += title_w + 8.0;
    for (i, label) in draw_menus.iter().enumerate() {
        let mw = text_width(label, 13.0) + 18.0;
        let r = rr(x, 4.0, mw, hh - 8.0);
        if open == Some(i) || hover.is_some_and(|p| contains(&r, p[0], p[1])) {
            s.round(r, HOVER_BG, 4.0);
        }
        s.text_styled(x, 0.0, mw, hh, *label, 13.0, TEXT, false, Align::Center, None);
        s.hit(HitId::Menu(i), r);
        menu_w.push(r);
        x += mw + 2.0;
    }
    // right side renderer label
    let label = format!("● {}", if ui.renderer_label.is_empty() { "native" } else { &ui.renderer_label });
    let lw = text_width(&label, 13.0) + 16.0;
    s.text_styled(w - lw - 8.0, 0.0, lw, hh, label, 13.0, MUTED, false, Align::Right, None);
}

fn draw_menus_popup(s: &mut Scene, w: f32, h: f32, menu_rects: &[R], open: usize, hover: Option<[f32; 2]>) {
    if open >= menu_rects.len() {
        return;
    }
    let items = menu_items(open);
    let mw = 190.0_f32.max(items.iter().map(|t| text_width(t, 13.0) + 28.0).fold(0.0, f32::max));
    let ih = 30.0;
    let x = menu_rects[open][0].clamp(4.0, w - mw - 4.0);
    let y = theme::TOP_BAR_HEIGHT + 2.0;
    let hh = items.len() as f32 * ih + 8.0;
    s.round(rr(x + 2.0, y + 3.0, mw, hh), rgb(12, 13, 16), 6.0);
    s.frame(rr(x, y, mw, hh), rgb(42, 46, 54), 6.0, BORDER, 1.0);
    for (i, it) in items.iter().enumerate() {
        let rr_ = rr(x + 4.0, y + 4.0 + i as f32 * ih, mw - 8.0, ih);
        if hover.is_some_and(|p| contains(&rr_, p[0], p[1])) {
            s.round(rr_, HOVER_BG, 4.0);
        }
        s.text(rr_[0] + 10.0, rr_[1], rr_[2] - 16.0, ih, *it, TEXT);
        s.hit(HitId::MenuItem(i), rr_);
    }
    let _ = h;
}

fn draw_dialog(s: &mut Scene, w: f32, h: f32, msg: &str, hover: Option<[f32; 2]>) {
    // dim overlay
    s.fill(rr(0.0, 0.0, w, h), rgb(12, 13, 16));
    let dw = 420.0_f32.min(w - 40.0);
    let dh = 170.0;
    let x = (w - dw) / 2.0;
    let y = (h - dh) / 2.0;
    s.frame(rr(x, y, dw, dh), rgb(40, 44, 52), 8.0, BORDER, 1.0);
    s.text_styled(x + 20.0, y + 14.0, dw - 40.0, 26.0, "AnimationAgent", 13.0, ACCENT, true, Align::Left, None);
    let lines = wrap_text(msg, dw - 48.0, 13.0);
    for (i, l) in lines.iter().take(3).enumerate() {
        s.text(x + 20.0, y + 46.0 + i as f32 * 20.0, dw - 40.0, 20.0, l, TEXT);
    }
    let br = rr(x + dw - 100.0, y + dh - 48.0, 80.0, 30.0);
    let hot = hover.is_some_and(|p| contains(&br, p[0], p[1]));
    s.round(br, if hot { rgb(53, 115, 188) } else { BLUE }, 5.0);
    s.text_styled(br[0], br[1], br[2], br[3], "确定", 13.0, rgb(240, 244, 250), false, Align::Center, None);
    s.hit(HitId::DialogOk, br);
}

fn draw_tooltip(s: &mut Scene, w: f32, h: f32, pointer: [f32; 2], full: &str) {
    let tw = (text_width(full, 13.0) + 20.0).min(w - 20.0).max(120.0);
    let lines = wrap_text(full, tw - 28.0, 13.0);
    let th = lines.len() as f32 * 19.0 + 12.0;
    let mut x = pointer[0] + 14.0;
    if x + tw > w - 4.0 {
        x = w - tw - 4.0;
    }
    let mut y = pointer[1] + 20.0;
    if y + th > h - 4.0 {
        y = pointer[1] - th - 6.0;
    }
    y = y.max(4.0);
    s.frame(rr(x, y, tw, th), rgb(30, 34, 40), 5.0, BORDER, 1.0);
    for (i, l) in lines.iter().enumerate() {
        s.text(x + 10.0, y + 6.0 + i as f32 * 19.0, tw - 20.0, 19.0, l, TEXT);
    }
}

pub fn build_editor(fx: &Fixture, t: &Trace, case: &str, ui: &UiState, w: f32, h: f32) -> Scene {
    let mut s = Scene::new(w, h);
    let hover = if case == "hover" {
        Some([t.cursor[0] * w, t.cursor[1] * h])
    } else {
        ui.pointer
    };
    let (left_w, right_w, bottom_h) = if case == "resize" {
        (
            t.docks[0].clamp(80.0, 600.0),
            t.docks[1].clamp(80.0, 600.0),
            t.docks[2].clamp(80.0, 700.0),
        )
    } else {
        (
            ui.dock[0].clamp(80.0, 600.0),
            ui.dock[1].clamp(80.0, 600.0),
            ui.dock[2].clamp(80.0, 700.0),
        )
    };
    let tree_frac = if case == "tree" { t.scroll } else { ui.tree_frac };
    let play_ms = match case {
        "scrub" | "play" | "upload" => t.play_ms,
        _ => ui.play_ms,
    };
    let zoom = if case == "scrub" { t.zoom } else { ui.zoom };

    let top_h = theme::TOP_BAR_HEIGHT;
    let main_top = top_h + theme::DOCUMENT_BAR_HEIGHT;
    let status_h = theme::STATUS_BAR_HEIGHT;
    let status_y = h - status_h;
    let main_h = (status_y - main_top).max(120.0);
    let tool_w = theme::TOOL_COLUMN_WIDTH;
    let mut lw = left_w.min((w - tool_w - 260.0).max(160.0) * 0.55);
    let mut rw = right_w.min((w - tool_w - lw - 260.0).max(160.0) * 0.8);
    if lw + rw > (w - tool_w - 260.0).max(160.0) {
        let avail = (w - tool_w - 260.0).max(160.0);
        let f = avail / (lw + rw);
        lw *= f;
        rw *= f;
    }
    let bh = bottom_h.min((main_h - 180.0).max(80.0));
    let center_x = tool_w + lw;
    let center_w = (w - rw - center_x).max(100.0);
    let center_h = (main_h - bh).max(100.0);
    let bottom_y = status_y - bh;

    // window background + chrome
    s.fill(rr(0.0, 0.0, w, h), BG);
    let mut menu_rects = Vec::new();
    let draw_menus: Vec<&str> = MENUS.to_vec();
    top_bar(&mut s, ui, w, h, "AnimationAgent", &mut menu_rects, hover, ui.menu_open, &draw_menus);

    // document tabs
    s.fill(rr(0.0, top_h, w, theme::DOCUMENT_BAR_HEIGHT), rgb(31, 34, 39));
    s.line(0.0, main_top - 0.5, w, main_top - 0.5, LINE, 1.0);
    let tabs = ["主动画 *", "场景 02", "角色设定", "+"];
    let mut tx = 8.0;
    for (i, tab) in tabs.iter().enumerate() {
        let tw = if *tab == "+" { 30.0 } else { text_width(tab, 13.0) + 30.0 };
        let tr = rr(tx, top_h + 3.0, tw, theme::DOCUMENT_BAR_HEIGHT - 3.0);
        let active = i == ui.doc_tab;
        if active {
            s.round(tr, SURFACE, 4.0);
            s.fill(rr(tx + 6.0, top_h + 3.0, tw - 12.0, 2.0), ACCENT);
        } else if hover.is_some_and(|p| contains(&tr, p[0], p[1])) {
            s.round(tr, rgb(42, 46, 54), 4.0);
        }
        s.text_styled(tx, tr[1], tw, tr[3], *tab, 13.0, if active { TEXT } else { MUTED }, false, Align::Center, None);
        s.hit(HitId::DocTab(i), tr);
        tx += tw + 2.0;
    }

    // tool column
    s.fill(rr(0.0, main_top, tool_w, main_h), CHROME);
    s.line(tool_w - 0.5, main_top, tool_w - 0.5, status_y, LINE, 1.0);
    let tools = ["选", "移", "转", "缩", "裁", "笔", "形", "字", "音", "播"];
    for (i, lab) in tools.iter().enumerate() {
        let tr = rr(4.0, main_top + 8.0 + i as f32 * 34.0, tool_w - 8.0, 30.0);
        if i == ui.tool {
            s.round(tr, SELECT_BG, 5.0);
            s.fill(rr(tr[0], tr[1] + 4.0, 2.0, tr[3] - 8.0), ACCENT);
        } else if hover.is_some_and(|p| contains(&tr, p[0], p[1])) {
            s.round(tr, HOVER_BG, 5.0);
        }
        s.text_styled(tr[0], tr[1], tr[2], tr[3], *lab, 13.0, if i == ui.tool { TEXT } else { MUTED }, false, Align::Center, None);
        s.hit(HitId::Tool(i), tr);
    }
    s.image(rr(8.0, status_y - 44.0, 26.0, 26.0), ImgId::Mascot);
    s.hit(HitId::Mascot, rr(8.0, status_y - 44.0, 26.0, 26.0));

    // ---------------- left object tree ----------------
    s.fill(rr(tool_w, main_top, lw, main_h), SURFACE);
    s.line(tool_w + lw - 0.5, main_top, tool_w + lw - 0.5, status_y, LINE, 1.0);
    s.text_styled(tool_w + 10.0, main_top + 2.0, lw - 60.0, 24.0, "对象树", 13.0, TEXT, true, Align::Left, None);
    s.text_styled(tool_w + lw - 70.0, main_top + 2.0, 60.0, 24.0, format!("{}", fx.tree.len()), 13.0, FAINT, false, Align::Right, None);
    let search = rr(tool_w + 8.0, main_top + 28.0, lw - 16.0, 26.0);
    s.frame(search, INPUT_BG, 4.0, LINE, 1.0);
    s.text(search[0] + 8.0, search[1], search[2] - 12.0, search[3], "搜索对象…", FAINT);
    let list_y = main_top + 60.0;
    let list_h = (status_y - list_y - 4.0).max(24.0);
    let tree_rect = rr(tool_w + 1.0, list_y, lw - 2.0, list_h);
    s.tree_rect = Some(tree_rect);
    let row_h = 24.0;
    let total_h = fx.tree.len() as f32 * row_h;
    let max_scroll = (total_h - list_h).max(0.0);
    let offset = tree_frac.clamp(0.0, 1.0) * max_scroll;
    let first = (offset / row_h).floor() as usize;
    let frac = offset - first as f32 * row_h;
    let visible_rows = (list_h / row_h).ceil() as usize + 1;
    let mid_sel = if case == "tree" {
        (first + (list_h / row_h * 0.5) as usize).min(fx.tree.len().saturating_sub(1))
    } else {
        ui.tree_selected.min(fx.tree.len().saturating_sub(1))
    };
    let mut hovered_trunc: Option<(usize, String)> = None;
    for j in 0..visible_rows {
        let i = first + j;
        if i >= fx.tree.len() {
            break;
        }
        let ry = list_y + j as f32 * row_h - frac;
        if ry + row_h < list_y || ry > list_y + list_h {
            continue;
        }
        let r = rr(tool_w + 2.0, ry, lw - 10.0, row_h);
        let is_sel = i == mid_sel;
        let is_hot = hover.is_some_and(|p| contains(&r, p[0], p[1]));
        if is_sel {
            s.round(r, SELECT_BG, 3.0);
        } else if is_hot {
            s.round(r, HOVER_BG, 3.0);
        } else if i % 2 == 1 {
            s.round(r, rgb(34, 37, 43), 0.0);
        }
        let raw = &fx.tree[i];
        let fits = text_width(raw, 13.0) <= r[2] - 16.0;
        let line = fit_text(raw, r[2] - 16.0, 13.0);
        // vertical alignment inside the list (clip when partially scrolled)
        let clip = if ry < list_y || ry + row_h > list_y + list_h {
            Some(rr(tool_w + 2.0, list_y, lw - 10.0, list_h))
        } else {
            None
        };
        s.text_styled(tool_w + 10.0, ry, lw - 22.0, row_h, line.clone(), 13.0, if is_sel { rgb(236, 244, 255) } else { TEXT }, is_sel, Align::Left, clip);
        if is_hot {
            s.hit(HitId::TreeNode(i), r);
            if !fits {
                hovered_trunc = Some((i, raw.clone()));
            }
        }
        s.stats.tree_rows_drawn += 1;
    }
    s.stats.tree_rows_total = fx.tree.len();
    // scrollbar
    if max_scroll > 0.0 {
        let sb = rr(tool_w + lw - 7.0, list_y + 2.0, 3.0, list_h - 4.0);
        s.round(sb, rgb(43, 47, 55), 1.5);
        let thumb_h = (list_h * list_h / total_h).clamp(24.0, list_h);
        let ty = list_y + 2.0 + tree_frac.clamp(0.0, 1.0) * (list_h - 4.0 - thumb_h);
        s.round(rr(sb[0], ty, 3.0, thumb_h), rgb(98, 107, 122), 1.5);
    }

    // ---------------- right panel ----------------
    let rx = w - rw;
    s.fill(rr(rx, main_top, rw, main_h), SURFACE);
    s.line(rx - 0.5, main_top, rx - 0.5, status_y, LINE, 1.0);
    // tabs
    let ptab0 = rr(rx + 8.0, main_top + 5.0, 74.0, 26.0);
    let ptab1 = rr(rx + 86.0, main_top + 5.0, 60.0, 26.0);
    s.hit(HitId::PropTab(0), ptab0);
    s.hit(HitId::PropTab(1), ptab1);
    for (i, (lab, tr)) in [("属性", ptab0), ("Agent", ptab1)].iter().enumerate() {
        let active = ui.prop_tab == i;
        if active {
            s.round(*tr, rgb(54, 60, 71), 4.0);
        }
        s.text_styled(tr[0], tr[1], tr[2], tr[3], *lab, 13.0, if active { TEXT } else { MUTED }, active, Align::Center, None);
    }
    let mut y = main_top + 40.0;
    let row_h = 24.0;
    let props: [(&str, String); 8] = [
        ("名称", "主角 · 阿宁".into()),
        ("类型", "人物 / 骨骼动画".into()),
        ("位置", "X 320.0   Y 540.0".into()),
        ("旋转", "-12.5°".into()),
        ("缩放", "100% × 100%".into()),
        ("不透明度", "100%".into()),
        ("混合模式", "正常".into()),
        ("填充", "#84C2FF".into()),
    ];
    if ui.prop_tab == 0 {
        s.text_styled(rx + 12.0, y, rw - 24.0, 22.0, "变换", 13.0, ACCENT, true, Align::Left, None);
        y += 24.0;
        for (i, (k, v)) in props.iter().enumerate() {
            let r = rr(rx + 8.0, y, rw - 16.0, row_h);
            if i % 2 == 0 {
                s.round(r, rgb(33, 36, 42), 3.0);
            }
            s.hit(HitId::PropRow(i), r);
            s.text(rx + 16.0, y, 74.0, row_h, *k, MUTED);
            s.text(rx + 92.0, y, rw - 104.0, row_h, fit_text(v, rw - 104.0, 13.0), TEXT);
            y += row_h;
        }
        y += 6.0;
        s.line(rx + 8.0, y, rx + rw - 8.0, y, LINE, 1.0);
        y += 8.0;
        s.text_styled(rx + 12.0, y, rw - 24.0, 22.0, "动画属性", 13.0, ACCENT, true, Align::Left, None);
        y += 24.0;
        for (k, v) in [("起始帧", "0"), ("结束帧", "72"), ("补间", "缓入缓出"), ("循环", "否")] {
            s.text(rx + 16.0, y, 74.0, row_h, k, MUTED);
            s.text(rx + 92.0, y, rw - 104.0, row_h, v, TEXT);
            y += row_h;
        }
        y += 6.0;
        s.line(rx + 8.0, y, rx + rw - 8.0, y, LINE, 1.0);
        y += 8.0;
        // compact Agent preview inside the property tab
        let ag_h = (status_y - y - 48.0).max(80.0);
        s.text_styled(rx + 12.0, y, rw - 24.0, 22.0, "Agent", 13.0, ACCENT, true, Align::Left, None);
        y += 24.0;
        draw_chat_tail(&mut s, fx, rx + 8.0, y, rw - 16.0, ag_h, 2, None, f32::NAN);
        y += ag_h + 4.0;
        draw_chat_input(&mut s, ui, rx + 8.0, status_y - 42.0, rw - 16.0, 34.0, hover);
    } else {
        // full Agent tab
        let bubbles_h = (status_y - y - 52.0).max(80.0);
        draw_chat_tail(&mut s, fx, rx + 8.0, y, rw - 16.0, bubbles_h, 6, None, f32::NAN);
        draw_chat_input(&mut s, ui, rx + 8.0, status_y - 42.0, rw - 16.0, 34.0, hover);
    }

    // ---------------- center / preview ----------------
    s.fill(rr(center_x, main_top, center_w, center_h), BG);
    // preview header
    s.fill(rr(center_x, main_top, center_w, 26.0), rgb(31, 34, 39));
    s.text(center_x + 10.0, main_top, 120.0, 26.0, "预览", TEXT);
    s.text_styled(center_x + center_w - 210.0, main_top, 200.0, 26.0, "16:9 · 1920×1080", 13.0, FAINT, false, Align::Right, None);
    let play_h = 36.0;
    let avail_w = (center_w - 16.0).max(40.0);
    let avail_h = (center_h - 26.0 - play_h - 16.0).max(40.0);
    let pw = avail_w.min(avail_h * 16.0 / 9.0);
    let ph = pw * 9.0 / 16.0;
    let px = center_x + (center_w - pw) / 2.0;
    let py = main_top + 26.0 + 6.0 + ((avail_h - ph) / 2.0).max(0.0);
    s.fill(rr(px - 1.0, py - 1.0, pw + 2.0, ph + 2.0), LINE);
    s.image(rr(px, py, pw, ph), ImgId::Stage);
    // frame badge
    let badge = match case {
        "play" | "upload" => format!("帧 {} · 动态纹理", t.frame),
        _ => "帧 0 · 缓存 frame(0)".to_string(),
    };
    let bw = text_width(&badge, 13.0) + 18.0;
    s.round(rr(px + 8.0, py + 8.0, bw, 24.0), rgb(20, 23, 28), 4.0);
    s.text(px + 16.0, py + 8.0, bw - 16.0, 24.0, badge, TEXT);
    // playback bar
    let by = main_top + center_h - play_h;
    s.fill(rr(center_x, by, center_w, play_h), rgb(31, 34, 39));
    s.line(center_x, by + 0.5, center_x + center_w, by + 0.5, LINE, 1.0);
    let mut bx = center_x + 10.0;
    let mk = |lab: &str| text_width(lab, 13.0) + 18.0;
    let back = rr(bx, by + 5.0, mk("后退") + 8.0, 26.0);
    s.round(back, rgb(46, 51, 60), 4.0);
    s.text_styled(back[0], back[1], back[2], back[3], "后退", 13.0, TEXT, false, Align::Center, None);
    s.hit(HitId::StepBack, back);
    bx += back[2] + 6.0;
    let playing = case == "play" || case == "upload";
    let pp = rr(bx, by + 5.0, 54.0, 26.0);
    s.round(pp, BLUE, 4.0);
    s.text_styled(pp[0], pp[1], pp[2], pp[3], if playing { "暂停" } else { "播放" }, 13.0, rgb(240, 244, 250), false, Align::Center, None);
    s.hit(HitId::PlayPause, pp);
    bx += pp[2] + 6.0;
    let fw = rr(bx, by + 5.0, mk("前进") + 8.0, 26.0);
    s.round(fw, rgb(46, 51, 60), 4.0);
    s.text_styled(fw[0], fw[1], fw[2], fw[3], "前进", 13.0, TEXT, false, Align::Center, None);
    s.hit(HitId::StepFwd, fw);
    bx += fw[2] + 12.0;
    let time = format!("{} / {}", fmt_time(play_ms), fmt_time(fx.duration()));
    s.text(bx, by, 240.0, play_h, time, TEXT);
    bx += 246.0;
    if bx + 150.0 < center_x + center_w {
        s.text(bx, by, 150.0, play_h, "25 FPS", MUTED);
        bx += 76.0;
        s.text(bx, by, 160.0, play_h, format!("缩放 {:.2}×", zoom), MUTED);
    }

    // ---------------- bottom timeline ----------------
    s.fill(rr(center_x, bottom_y, center_w, bh), SURFACE);
    s.line(center_x, bottom_y + 0.5, center_x + center_w, bottom_y + 0.5, LINE, 1.0);
    let th = 26.0;
    let tabs = ["时间轴", "曲线编辑器", "音频波形"];
    let mut tx = center_x + 8.0;
    for (i, lab) in tabs.iter().enumerate() {
        let tw = text_width(lab, 13.0) + 22.0;
        let tr = rr(tx, bottom_y + 2.0, tw, th - 2.0);
        if i == ui.timeline_tab {
            s.round(tr, rgb(54, 60, 71), 4.0);
            s.fill(rr(tx + 6.0, bottom_y + 2.0, tw - 12.0, 2.0), ACCENT);
        }
        s.text_styled(tx, bottom_y + 2.0, tw, th - 2.0, *lab, 13.0, if i == ui.timeline_tab { TEXT } else { MUTED }, i == ui.timeline_tab, Align::Center, None);
        s.hit(HitId::TimelineTab(i), tr);
        tx += tw + 2.0;
    }
    s.text_styled(center_x + center_w - 250.0, bottom_y + 2.0, 242.0, th - 2.0, format!("缩放 {:.2}× · 可见 {}", zoom, fmt_time((fx.duration() as f32 / zoom) as u32)), 13.0, FAINT, false, Align::Right, None);
    let ruler_y = bottom_y + th;
    let ruler_h = 20.0;
    let gutter = GUTTER.min(center_w * 0.25);
    let tx0 = center_x + gutter;
    let tw0 = (center_w - gutter - 8.0).max(20.0);
    let content_y = ruler_y + ruler_h;
    let content_h = (bottom_y + bh - content_y - 4.0).max(40.0);
    let lane_h = content_h / 5.0;
    s.fill(rr(center_x, ruler_y, center_w, ruler_h), rgb(30, 33, 39));
    s.fill(rr(center_x, content_y, center_w, content_h), rgb(33, 36, 42));
    let total_ms = fx.duration() as f32;
    let span = (total_ms / zoom.max(0.01)).max(16.0).min(total_ms);
    let start_ms = (play_ms as f32 - span / 2.0).clamp(0.0, (total_ms - span).max(0.0));
    let end_ms = start_ms + span;
    s.timeline_rect = Some(rr(center_x, ruler_y, center_w, bottom_y + bh - ruler_y));
    s.timeline_start_ms = start_ms;
    s.timeline_span_ms = span;
    let map = |ms: f32| -> f32 { tx0 + (ms - start_ms) / span * tw0 };
    // ruler ticks
    let approx = span / (tw0 / 110.0).max(1.0);
    let mut step = 1000u32;
    for cand in [100u32, 200, 500, 1000, 2000, 5000, 10000, 15000, 30000, 60000, 120000, 300000, 600000, 1800000, 3600000] {
        if cand as f32 >= approx * 0.75 {
            step = cand;
            break;
        }
    }
    let mut ms = (start_ms / step as f32).ceil() * step as f32;
    let mut tick_count = 0;
    while ms < end_ms && tick_count < 60 {
        let x = map(ms);
        s.line(x, ruler_y + 11.0, x, ruler_y + ruler_h, rgb(78, 85, 98), 1.0);
        s.text_styled(x + 3.0, ruler_y, 90.0, ruler_h - 2.0, fmt_time(ms as u32), 13.0, FAINT, false, Align::Left, None);
        ms += step as f32;
        tick_count += 1;
    }
    // gutter + lanes
    s.fill(rr(center_x, ruler_y, gutter, ruler_y + ruler_h + content_h - ruler_y), rgb(36, 39, 46));
    s.line(center_x + gutter - 0.5, ruler_y, center_x + gutter - 0.5, content_y + content_h, LINE, 1.0);
    for (i, (name, _, _)) in LANES.iter().enumerate() {
        let ly = content_y + i as f32 * lane_h;
        if i % 2 == 1 {
            s.fill(rr(center_x + gutter, ly, tw0 + 8.0, lane_h), rgb(36, 39, 46));
        }
        s.line(center_x, ly, center_x + center_w, ly, rgb(48, 53, 62), 1.0);
        s.text(center_x + 8.0, ly, gutter - 12.0, lane_h, *name, MUTED);
    }
    s.line(center_x, content_y + content_h, center_x + center_w, content_y + content_h, LINE, 1.0);

    // visible clips
    let vis = fx.visible(start_ms.max(0.0) as u32, end_ms.min(total_ms) as u32);
    s.stats.visible_clips = vis.len();
    let (lx, lx1) = (tx0, tx0 + tw0);
    for c in vis {
        let x0 = map(c.start as f32).clamp(lx, lx1);
        let x1 = map(c.end as f32).clamp(lx, lx1);
        if x1 <= lx || x0 >= lx1 || x1 <= x0 {
            continue;
        }
        let bw = x1 - x0;
        // lane 0: dialogue block
        let y0 = content_y + 3.0;
        let hh = (lane_h - 6.0).max(4.0);
        s.round(rr(x0 + 0.5, y0, (bw - 1.0).max(1.0), hh), rgb(46, 79, 109), 3.0);
        if bw >= 34.0 {
            s.text_styled(x0 + 4.0, y0, bw - 8.0, hh, fit_text(&c.line, bw - 8.0, 13.0), 13.0, rgb(225, 235, 248), false, Align::Left, Some(rr(x0 + 1.0, y0, bw - 2.0, hh)));
            s.stats.timeline_text_labels += 1;
        }
        // lane 1: action bar
        let ya = content_y + lane_h + 5.0;
        let ha = (lane_h - 10.0).max(4.0);
        let ax0 = map((c.start + (c.end - c.start) / 10) as f32).clamp(lx, lx1);
        let ax1 = map((c.start + (c.end - c.start) * 3 / 10) as f32).clamp(lx, lx1);
        if ax1 > ax0 {
            s.round(rr(ax0, ya, (ax1 - ax0).max(1.0), ha), AMBER, 3.0);
        }
        // lane 2: audio waveform, all 64 peaks
        let yw = content_y + 2.0 * lane_h + 2.0;
        let hw = (lane_h - 4.0).max(4.0);
        s.nodes.push(Node::Peaks {
            x0,
            x1,
            base_y: yw + hw,
            max_h: hw,
            peaks: c.peaks,
            color: GREEN,
        });
        s.stats.peaks_bars += 64;
        // lane 3: four lip-sync key points
        let yk = content_y + 3.0 * lane_h + lane_h / 2.0;
        for k in c.keys {
            let kx = map(k as f32);
            if kx >= lx && kx <= lx1 {
                s.fill(rr(kx - 2.0, yk - 2.0, 4.0, 4.0), ACCENT);
                s.stats.key_dots += 1;
            }
        }
        // lane 4: subtitle
        let ys = content_y + 4.0 * lane_h + 4.0;
        let hs = (lane_h - 8.0).max(4.0);
        s.round(rr(x0 + 0.5, ys, (bw - 1.0).max(1.0), hs), SUBTITLE_BG, 3.0);
        if bw >= 34.0 {
            s.text_styled(x0 + 4.0, ys, bw - 8.0, hs, fit_text(&c.line, bw - 8.0, 13.0), 13.0, rgb(212, 216, 224), false, Align::Left, Some(rr(x0 + 1.0, ys, bw - 2.0, hs)));
            s.stats.timeline_text_labels += 1;
        }
        s.stats.subtitle_boxes += 1;
    }
    // playhead
    let phx = map(play_ms as f32).clamp(lx, lx1);
    s.line(phx, ruler_y, phx, content_y + content_h, ACCENT, 1.5);
    s.fill(rr(phx - 4.0, ruler_y, 8.0, 8.0), ACCENT);
    s.hit(HitId::Timeline, rr(center_x, ruler_y, center_w, bottom_y + bh - ruler_y));

    // ---------------- status bar ----------------
    s.fill(rr(0.0, status_y, w, status_h), CHROME);
    s.line(0.0, status_y + 0.5, w, status_y + 0.5, LINE, 1.0);
    let left = if ui.status.is_empty() {
        format!(
            "就绪 · 对象 {} · 片段 {} · 播放 {} · 缩放 {:.2}× · 可见条目 片段{} 峰值{} 关键点{}",
            fx.tree.len(), fx.clips.len(), fmt_time(play_ms), zoom,
            s.stats.visible_clips, s.stats.peaks_bars, s.stats.key_dots
        )
    } else {
        ui.status.clone()
    };
    s.text_styled(8.0, status_y, w * 0.66, status_h, fit_text(&left, w * 0.66 - 10.0, 13.0), 13.0, MUTED, false, Align::Left, None);
    s.text_styled(w * 0.66, status_y, w * 0.34 - 8.0, status_h, format!("Rust 2024 · {}", ui.renderer_label), 13.0, FAINT, false, Align::Right, None);

    // popups on top
    if let Some(open) = ui.menu_open {
        draw_menus_popup(&mut s, w, h, &menu_rects, open, hover);
    }
    if let Some(msg) = &ui.dialog {
        draw_dialog(&mut s, w, h, msg, hover);
    }
    if let (Some((_, full)), Some(p)) = (hovered_trunc, hover) {
        draw_tooltip(&mut s, w, h, p, &full);
    }
    s.finish_stats();
    s
}

fn draw_chat_input(s: &mut Scene, ui: &UiState, x: f32, y: f32, w: f32, h: f32, hover: Option<[f32; 2]>) {
    let send_w = 50.0;
    let input = rr(x, y, w - send_w - 6.0, h);
    s.frame(input, INPUT_BG, 4.0, LINE, 1.0);
    let txt = if ui.input_text.is_empty() {
        "向 Agent 描述修改…".to_string()
    } else {
        ui.input_text.clone()
    };
    s.text_styled(input[0] + 8.0, input[1], input[2] - 12.0, input[3], fit_text(&txt, input[2] - 14.0, 13.0), 13.0, if ui.input_text.is_empty() { FAINT } else { TEXT }, false, Align::Left, Some(input));
    s.chat_input_rect = Some(input);
    let sr = rr(x + w - send_w, y, send_w, h);
    let hot = hover.is_some_and(|p| contains(&sr, p[0], p[1]));
    s.round(sr, if hot { rgb(53, 115, 188) } else { BLUE }, 4.0);
    s.text_styled(sr[0], sr[1], sr[2], sr[3], "发送", 13.0, rgb(240, 244, 250), false, Align::Center, None);
    s.hit(HitId::Send, sr);
}

/// Draw the tail of the Agent history plus an optional streaming bubble.
/// `token_count` = NaN means no streaming bubble.  Returns number of bubbles drawn.
#[allow(clippy::too_many_arguments)]
fn draw_chat_tail(
    s: &mut Scene,
    fx: &Fixture,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    max_history: usize,
    _unused: Option<&str>,
    token_count: f32,
) -> usize {
    let stream = if token_count.is_nan() {
        None
    } else {
        Some(crate::chat_prefix(token_count.max(0.0) as usize))
    };
    let max_w = (w - 4.0).max(60.0);
    let fs = 13.0;
    let lh = 21.0;
    let pad_x = 9.0;
    let pad_y = 6.0;
    let mut items: Vec<(String, bool)> = Vec::new();
    let n = fx.messages.len();
    let take = max_history.min(n);
    for i in (n - take)..n {
        items.push((fx.messages[i].clone(), i % 2 == 0));
    }
    if let Some(st) = stream {
        items.push((format!("{}{}", st, "▍"), false));
    }
    // compute bubble geometry from bottom up
    struct Bubble {
        lines: Vec<String>,
        is_user: bool,
        w: f32,
        h: f32,
    }
    let mut bubbles: Vec<Bubble> = Vec::new();
    let mut total = 0.0;
    for (text, is_user) in items.iter().rev() {
        let lines = wrap_text(text, max_w - pad_x * 2.0 - 8.0, fs);
        let bw = lines
            .iter()
            .map(|l| text_width(l, fs) + pad_x * 2.0)
            .fold(50.0_f32, f32::max)
            .min(max_w);
        let bh = pad_y * 2.0 + lines.len() as f32 * lh;
        if total + bh + 6.0 > h && !bubbles.is_empty() {
            break;
        }
        total += bh + 6.0;
        bubbles.push(Bubble {
            lines,
            is_user: *is_user,
            w: bw,
            h: bh,
        });
    }
    let mut by = y + h - 2.0;
    let mut drawn = 0usize;
    for b in &bubbles {
        by -= b.h;
        let bx = if b.is_user { x + w - b.w - 2.0 } else { x + 2.0 };
        if by >= y - 0.5 {
            s.round(rr(bx, by, b.w, b.h), if b.is_user { BUBBLE_USER } else { BUBBLE_AGENT }, 6.0);
            for (i, l) in b.lines.iter().enumerate() {
                s.text_styled(bx + pad_x, by + pad_y + i as f32 * lh, b.w - pad_x * 2.0, lh, l.clone(), fs, TEXT, false, Align::Left, Some(rr(bx + 2.0, by + 1.0, b.w - 4.0, b.h - 2.0)));
            }
            drawn += 1;
        }
        by -= 6.0;
    }
    s.stats.bubbles_drawn += drawn;
    drawn
}

// ---------------------------------------------------------------------------
// Screenplay (workbench) window
// ---------------------------------------------------------------------------

pub fn build_script(fx: &Fixture, t: &Trace, case: &str, ui: &UiState, w: f32, h: f32) -> Scene {
    let mut s = Scene::new(w, h);
    let hover = if case == "hover" {
        Some([t.cursor[0] * w, t.cursor[1] * h])
    } else {
        ui.pointer
    };
    let top_h = theme::TOP_BAR_HEIGHT;
    let status_h = theme::STATUS_BAR_HEIGHT;
    let status_y = h - status_h;
    let main_y = top_h;
    let main_h = (status_y - main_y).max(100.0);
    let ratio = ui.script_ratio.clamp(0.28, 0.80);
    let left_w = (w * ratio).clamp(220.0, (w - 220.0).max(220.0));
    let split_x = left_w;

    s.fill(rr(0.0, 0.0, w, h), BG);
    let mut menu_rects = Vec::new();
    top_bar(&mut s, ui, w, h, "AnimationAgent · 剧本工作台", &mut menu_rects, hover, ui.menu_open, &["文件", "编辑", "视图", "AI", "帮助"]);

    // left: script editor
    s.fill(rr(0.0, main_y, left_w, main_h), SURFACE);
    let header_h = 30.0;
    s.fill(rr(0.0, main_y, left_w, header_h), rgb(31, 34, 39));
    s.text_styled(12.0, main_y, left_w - 140.0, header_h, "剧本 · 第 1 集 · 场景 01", 13.0, TEXT, true, Align::Left, None);
    s.text_styled(left_w - 140.0, main_y, 128.0, header_h, format!("{} 字", ui.script_chars), 13.0, FAINT, false, Align::Right, None);
    let sy = main_y + header_h + 8.0;
    let editor_top = sy + 2.0;
    let footer_h = 22.0;
    let editor_h = (status_y - editor_top - footer_h - 6.0).max(60.0);
    let editor = rr(12.0, editor_top, left_w - 24.0, editor_h);
    s.editor_rect = Some(editor);
    s.script_rect = Some(editor);
    s.frame(editor, rgb(29, 32, 38), 4.0, LINE, 1.0);
    // footer
    s.text(left_w - 360.0, status_y - footer_h, 348.0, footer_h, "UTF-8 · LF · 自动保存 · Ctrl+S", FAINT);
    // divider/splitter
    let sp = rr(split_x - 3.0, main_y, 6.0, main_h);
    s.fill(rr(split_x - 0.5, main_y, 1.0, main_h), LINE);
    if hover.is_some_and(|p| contains(&sp, p[0], p[1])) || ui.drag == Some(HitId::SplitScript) {
        s.fill(rr(split_x - 1.5, main_y, 3.0, main_h), ACCENT);
    }
    s.hit(HitId::SplitScript, sp);

    // right: Agent panel
    let rx = split_x + 6.0;
    let rw = (w - rx).max(120.0);
    s.fill(rr(rx, main_y, rw, main_h), BG);
    s.fill(rr(rx, main_y, rw, header_h), rgb(31, 34, 39));
    s.text_styled(rx + 12.0, main_y, 120.0, header_h, "Agent", 13.0, TEXT, true, Align::Left, None);
    s.text(rx + 72.0, main_y, 80.0, header_h, "● 在线", rgb(140, 210, 160));
    let stop_r = rr(rx + rw - 84.0, main_y + 4.0, 72.0, 22.0);
    s.round(stop_r, rgb(60, 48, 48), 4.0);
    s.text_styled(stop_r[0], stop_r[1], stop_r[2], stop_r[3], "停止生成", 13.0, rgb(240, 200, 200), false, Align::Center, None);
    s.hit(HitId::StopGen, stop_r);

    let token_count = if case == "chat" { t.token_count as f32 } else { f32::NAN };
    let input_h = 38.0;
    let bubbles_top = main_y + header_h + 8.0;
    let bubbles_h = (status_y - input_h - 18.0 - bubbles_top).max(60.0);
    draw_chat_tail(&mut s, fx, rx + 8.0, bubbles_top, rw - 16.0, bubbles_h, 300, None, token_count);

    // input row: SCRIPT badge, native input field, send, stop
    let iy = status_y - input_h - 10.0;
    let badge_w = 58.0;
    let badge = rr(rx + 8.0, iy, badge_w, input_h);
    s.frame(badge, rgb(30, 36, 47), 4.0, rgb(70, 90, 120), 1.0);
    s.text_styled(badge[0], badge[1], badge[2], badge[3], "SCRIPT", 13.0, ACCENT, true, Align::Center, None);
    let send_w = 54.0;
    let stop_w = 46.0;
    let ix = rx + 8.0 + badge_w + 6.0;
    let iw = (rw - 16.0 - badge_w - 6.0 - send_w - stop_w - 12.0).max(60.0);
    let input = rr(ix, iy, iw, input_h);
    s.frame(input, INPUT_BG, 5.0, LINE, 1.0);
    let txt = if ui.input_text.is_empty() { "输入指令，或直接说出想修改的台词…" } else { &ui.input_text };
    s.text_styled(input[0] + 9.0, input[1], input[2] - 16.0, input[3], fit_text(txt, input[2] - 18.0, 13.0), 13.0, if ui.input_text.is_empty() { FAINT } else { TEXT }, false, Align::Left, Some(input));
    s.chat_input_rect = Some(input);
    let sr = rr(ix + iw + 6.0, iy, send_w, input_h);
    let hot = hover.is_some_and(|p| contains(&sr, p[0], p[1]));
    s.round(sr, if hot { rgb(53, 115, 188) } else { BLUE }, 4.0);
    s.text_styled(sr[0], sr[1], sr[2], sr[3], "发送", 13.0, rgb(240, 244, 250), false, Align::Center, None);
    s.hit(HitId::Send, sr);
    let st = rr(ix + iw + 6.0 + send_w + 6.0, iy, stop_w, input_h);
    s.round(st, rgb(59, 63, 72), 4.0);
    s.text_styled(st[0], st[1], st[2], st[3], "停止", 13.0, TEXT, false, Align::Center, None);
    s.hit(HitId::StopGen, st);

    // status bar
    s.fill(rr(0.0, status_y, w, status_h), CHROME);
    s.line(0.0, status_y + 0.5, w, status_y + 0.5, LINE, 1.0);
    let chars = ui.script_chars;
    let left = if ui.status.is_empty() {
        format!("第 1 集 · 场景 01 · 行 1 · 列 1 · 字数 {} · UTF-8 · LF", chars)
    } else {
        ui.status.clone()
    };
    s.text_styled(8.0, status_y, w * 0.66, status_h, fit_text(&left, w * 0.66 - 10.0, 13.0), 13.0, MUTED, false, Align::Left, None);
    s.text_styled(w * 0.66, status_y, w * 0.34 - 8.0, status_h, format!("Rust 2024 · {}", ui.renderer_label), 13.0, FAINT, false, Align::Right, None);

    if let Some(open) = ui.menu_open {
        draw_menus_popup(&mut s, w, h, &menu_rects, open, hover);
    }
    if let Some(msg) = &ui.dialog {
        draw_dialog(&mut s, w, h, msg, hover);
    }
    s.finish_stats();
    s
}

pub fn build_blank(w: f32, h: f32) -> Scene {
    let mut s = Scene::new(w, h);
    s.fill(rr(0.0, 0.0, w, h), BG);
    s.finish_stats();
    s
}

/// Rectangles returned to adapters that overlay native text widgets.
pub fn script_editor_geometry(w: f32, h: f32, ratio: f32) -> R {
    let top_h = theme::TOP_BAR_HEIGHT;
    let status_y = h - theme::STATUS_BAR_HEIGHT;
    let left_w = (w * ratio.clamp(0.28, 0.80)).clamp(220.0, (w - 220.0).max(220.0));
    let editor_top = top_h + 30.0 + 8.0 + 2.0;
    let editor_h = (status_y - editor_top - 22.0 - 6.0).max(60.0);
    rr(12.0, editor_top, left_w - 24.0, editor_h)
}

pub fn script_input_geometry(w: f32, h: f32, ratio: f32) -> R {
    let status_y = h - theme::STATUS_BAR_HEIGHT;
    let left_w = (w * ratio.clamp(0.28, 0.80)).clamp(220.0, (w - 220.0).max(220.0));
    let rx = left_w + 6.0;
    let rw = (w - rx).max(120.0);
    let badge_w = 58.0;
    let input_h = 38.0;
    let iy = status_y - input_h - 10.0;
    let send_w = 54.0;
    let stop_w = 46.0;
    let ix = rx + 8.0 + badge_w + 6.0;
    let iw = (rw - 16.0 - badge_w - 6.0 - send_w - stop_w - 12.0).max(60.0);
    rr(ix, iy, iw, input_h)
}

pub fn editor_chat_input_geometry(w: f32, h: f32, dock: [f32; 3]) -> R {
    let top = theme::TOP_BAR_HEIGHT + theme::DOCUMENT_BAR_HEIGHT;
    let status_y = h - theme::STATUS_BAR_HEIGHT;
    let mut lw = dock[0].clamp(80.0, 600.0);
    let mut rw = dock[1].clamp(80.0, 600.0);
    let tool_w = theme::TOOL_COLUMN_WIDTH;
    lw = lw.min((w - tool_w - 260.0).max(160.0) * 0.55);
    rw = rw.min((w - tool_w - lw - 260.0).max(160.0) * 0.8);
    if lw + rw > (w - tool_w - 260.0).max(160.0) {
        let avail = (w - tool_w - 260.0).max(160.0);
        let f = avail / (lw + rw);
        lw *= f;
        rw *= f;
    }
    let _ = top;
    let rx = w - rw;
    rr(rx + 8.0, status_y - 42.0, rw - 16.0 - 56.0, 34.0)
}
